//! The generation queue screen (contract 1.16): what the outbox holds, in the order the runner
//! takes it, and what the learner can do with it (pause, cancel, retry, generate again, reorder).
//!
//! The runner itself lives in [`super::LlmService`]: one row at a time, lowest
//! `queue_position` first. This module has the read model and the pure helpers.

use langualinker_domain::{CardId, NoteId, TimestampMs};

use crate::AppError;
use crate::AppResult;
use crate::repositories::{LlmQueueRow, LlmRequestStatus, Repositories};

use super::{PromptKind, error_from_code};

/// `settings` key of the pause switch (`true` / `false`, JSON).
pub const PAUSE_KEY: &str = "aiQueuePaused";
/// Finished rows (done, cancelled) the screen shows besides the open ones.
pub const FINISHED_SHOWN: u32 = 100;
/// Longest note text an item carries.
const FRONT_CHARS: usize = 120;

/// What a queue item shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueItemStatus {
    /// The provider (or the on-device model) is working on it now.
    Running,
    /// Waiting for its turn.
    Waiting,
    /// Could not leave the device; tried again later.
    OfflineQueued,
    Failed,
    Blocked,
    Done,
    /// Cancelled by the learner, or the note changed or went away.
    Cancelled,
}

impl QueueItemStatus {
    fn group(self) -> u8 {
        match self {
            Self::Running => 0,
            Self::Waiting | Self::OfflineQueued => 1,
            Self::Failed | Self::Blocked => 2,
            Self::Done | Self::Cancelled => 3,
        }
    }
}

/// One outbox row on the queue screen.
#[derive(Debug, Clone, PartialEq)]
pub struct QueueItem {
    pub request_id: i64,
    pub note_id: NoteId,
    pub front: String,
    pub deck_name: String,
    /// The note's first card (none when the note or its cards are gone).
    pub card_id: Option<CardId>,
    /// The answer becomes the extended text of an association.
    pub extended: bool,
    pub status: QueueItemStatus,
    pub error: Option<AppError>,
    pub attempts: u32,
    pub model: String,
    pub created_at: TimestampMs,
    pub updated_at: TimestampMs,
}

/// The whole queue screen.
#[derive(Debug, Clone, PartialEq)]
pub struct GenerationQueue {
    pub paused: bool,
    /// A row is being generated right now.
    pub running: bool,
    /// Open items first (running, then waiting in run order), then failed, then finished.
    pub items: Vec<QueueItem>,
    pub calls_today: u32,
    pub daily_limit: u32,
}

/// What the learner asks the queue to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueAction {
    /// Stops after interrupting the running request (it goes back to the queue).
    Pause,
    Resume,
    /// Removes a waiting, running, failed or blocked request.
    Cancel(i64),
    /// Queues a failed, blocked or cancelled request again, at the end.
    Retry(i64),
    /// Queues a new request like a finished one (a new association or a new extended text).
    Regenerate(i64),
    MoveUp(i64),
    MoveDown(i64),
    MoveTop(i64),
    MoveBottom(i64),
    /// Hides finished requests from the screen.
    ClearFinished,
}

impl QueueAction {
    /// The request the action is about.
    pub fn request(self) -> Option<i64> {
        match self {
            Self::Pause | Self::Resume | Self::ClearFinished => None,
            Self::Cancel(id)
            | Self::Retry(id)
            | Self::Regenerate(id)
            | Self::MoveUp(id)
            | Self::MoveDown(id)
            | Self::MoveTop(id)
            | Self::MoveBottom(id) => Some(id),
        }
    }
}

pub fn is_paused(tx: &mut dyn Repositories) -> AppResult<bool> {
    Ok(tx.setting(PAUSE_KEY)?.is_some_and(|value| value == "true"))
}

pub fn set_paused(tx: &mut dyn Repositories, paused: bool, at: TimestampMs) -> AppResult<()> {
    tx.put_setting(PAUSE_KEY, if paused { "true" } else { "false" }, at)
}

fn status_of(row: &LlmQueueRow) -> (QueueItemStatus, Option<AppError>) {
    let code = row.row.error_code.as_deref();
    match row.row.status {
        LlmRequestStatus::Sending => (QueueItemStatus::Running, None),
        LlmRequestStatus::Queued if code == Some("NETWORK_UNAVAILABLE") => {
            (QueueItemStatus::OfflineQueued, None)
        }
        LlmRequestStatus::Queued => (QueueItemStatus::Waiting, None),
        LlmRequestStatus::Failed => (
            QueueItemStatus::Failed,
            Some(error_from_code(code.unwrap_or("PROVIDER_ERROR"))),
        ),
        LlmRequestStatus::Blocked => (
            QueueItemStatus::Blocked,
            Some(error_from_code(code.unwrap_or("MODERATION_BLOCKED"))),
        ),
        LlmRequestStatus::Done => (QueueItemStatus::Done, None),
        LlmRequestStatus::Dismissed => (QueueItemStatus::Cancelled, None),
    }
}

fn short_text(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= FRONT_CHARS {
        return flat;
    }
    let mut cut: String = flat.chars().take(FRONT_CHARS - 1).collect();
    cut.push('…');
    cut
}

/// The queue screen as stored; `running` comes from the runner.
pub fn read(
    tx: &mut dyn Repositories,
    running: bool,
    now: TimestampMs,
) -> AppResult<GenerationQueue> {
    let mut items: Vec<(i64, QueueItem)> = tx
        .llm_queue(FINISHED_SHOWN)?
        .into_iter()
        .map(|row| {
            let (status, error) = status_of(&row);
            let item = QueueItem {
                request_id: row.row.id,
                note_id: row.row.note_id,
                front: short_text(&row.front),
                deck_name: row.deck_name.clone(),
                card_id: row.card_id,
                extended: row.row.prompt_kind == PromptKind::Extended.as_str(),
                status,
                error,
                attempts: row.row.attempts,
                model: row.row.model.clone(),
                created_at: row.row.created_at,
                updated_at: row.row.updated_at,
            };
            (row.row.queue_position, item)
        })
        .collect();
    // Open rows in run order; failed and finished ones newest first.
    items.sort_by(|(a_position, a), (b_position, b)| {
        a.status.group().cmp(&b.status.group()).then_with(|| {
            if a.status.group() <= 1 {
                a_position
                    .cmp(b_position)
                    .then(a.request_id.cmp(&b.request_id))
            } else {
                b.updated_at
                    .0
                    .cmp(&a.updated_at.0)
                    .then(b.request_id.cmp(&a.request_id))
            }
        })
    });
    let quota = super::quota(tx, now)?;
    Ok(GenerationQueue {
        paused: is_paused(tx)?,
        running,
        items: items.into_iter().map(|(_, item)| item).collect(),
        calls_today: quota.used,
        daily_limit: quota.limit,
    })
}

/// New order of the queued rows after a move; `None` when the row is not waiting.
pub fn reorder(ids: &[i64], action: QueueAction) -> Option<Vec<i64>> {
    let id = action.request()?;
    let index = ids.iter().position(|other| *other == id)?;
    let last = ids.len() - 1;
    let target = match action {
        QueueAction::MoveUp(_) => index.saturating_sub(1),
        QueueAction::MoveDown(_) => (index + 1).min(last),
        QueueAction::MoveTop(_) => 0,
        QueueAction::MoveBottom(_) => last,
        _ => return None,
    };
    let mut order = ids.to_vec();
    let moved = order.remove(index);
    order.insert(target, moved);
    Some(order)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_keep_every_row_once() {
        let ids = [1, 2, 3, 4];
        assert_eq!(
            reorder(&ids, QueueAction::MoveUp(3)),
            Some(vec![1, 3, 2, 4])
        );
        assert_eq!(
            reorder(&ids, QueueAction::MoveUp(1)),
            Some(vec![1, 2, 3, 4])
        );
        assert_eq!(
            reorder(&ids, QueueAction::MoveDown(2)),
            Some(vec![1, 3, 2, 4])
        );
        assert_eq!(
            reorder(&ids, QueueAction::MoveDown(4)),
            Some(vec![1, 2, 3, 4])
        );
        assert_eq!(
            reorder(&ids, QueueAction::MoveTop(4)),
            Some(vec![4, 1, 2, 3])
        );
        assert_eq!(
            reorder(&ids, QueueAction::MoveBottom(1)),
            Some(vec![2, 3, 4, 1])
        );
        assert_eq!(reorder(&ids, QueueAction::MoveTop(9)), None);
        assert_eq!(reorder(&ids, QueueAction::Retry(1)), None);
    }

    #[test]
    fn long_note_texts_are_cut_on_one_line() {
        assert_eq!(short_text(" der  Hund\n"), "der Hund");
        let long = "a ".repeat(200);
        let cut = short_text(&long);
        assert_eq!(cut.chars().count(), FRONT_CHARS);
        assert!(cut.ends_with('…'));
    }
}
