//! Study queue: daily limits over the deck tree, sibling dedupe, interleaving and the choice of
//! the next card (plan Phase 9 steps 9–13, ADR-15). Pure: the application loads candidates and
//! today's committed counts, this module decides.
//!
//! Rules:
//! - A deck's daily limit caps the cards of the deck and its subdecks. A card is admitted when
//!   every deck from the card's deck up to the studied deck still has room; admitting it uses
//!   room in all of them. With "all decks" the path ends at the top-level deck.
//! - "Done today" is computed from committed, valid review logs: introduced new cards count
//!   against the new limit, reviews of review cards against the review limit. Learning steps are
//!   never limited.
//! - A deck's optional total limit caps new and review cards together, over the same path.
//! - Decks share the room of the deck above them by weight (1–10): candidates are merged branch
//!   by branch in proportion to the weights before the limits admit them, so a session over a
//!   parent deck takes e.g. twice as many cards from a subdeck of weight 6 as from one of 3.
//!   Cards of the parent deck itself count as a branch of the default weight.
//! - Each card appears once (it has one deck), so "all decks" needs no further dedupe.
//! - With sibling burying on, at most one card of a note is gathered per day.
//! - Order: intraday learning cards due now; then reviews (by due) mixed evenly with new cards (by
//!   position, or a per-day shuffle); then learning cards due within the learn-ahead window.
//! - New cards are taken in turn from each card direction (template ordinal), starting with the
//!   direction that had fewer new cards introduced today, so a session of a reversed note type
//!   introduces as many reverse cards as forward ones, each from another note.
//! - Suspended, buried, archived and deleted cards are never candidates.
//! - Cards of "first" decks (content `studyFirst`, e.g. an alphabet) open the session: their due
//!   learning cards, reviews and new cards come before any other card. Such a deck also joins a
//!   session over another deck of its language pair as a guest: a root of its own in the limit
//!   tree, outside the studied deck's limits.

use std::collections::{HashMap, HashSet};

use crate::{CardId, DeckId, NoteId, TimestampMs};

/// Learning cards due this soon are shown when nothing else is left (Anki's learn-ahead).
pub const LEARN_AHEAD_MS: i64 = 20 * 60_000;

/// What the queue needs to know about a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Candidate {
    pub card_id: CardId,
    pub note_id: NoteId,
    pub deck_id: DeckId,
    pub due_at: Option<TimestampMs>,
    /// Card template ordinal: 0 forward, 1 reverse.
    pub template_ordinal: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DailyLimits {
    pub new: u32,
    pub review: u32,
}

/// One deck of the tree with its limits for today (preset limits plus any extension).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeckNode {
    pub id: DeckId,
    pub parent: Option<DeckId>,
    pub limits: DailyLimits,
    /// The deck's preset buries siblings.
    pub bury_siblings: bool,
    /// Most new and review cards together today (the deck's own limit), `None` = no cap.
    pub total: Option<u32>,
    /// Share among the sibling decks (1–10).
    pub weight: u8,
}

/// Weight of the cards a parent deck holds itself, next to its subdecks.
const OWN_CARDS_WEIGHT: u8 = crate::validation::DEFAULT_DECK_WEIGHT;

/// Committed ratings today of cards in one deck (not its subdecks).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DoneToday {
    pub new: u32,
    pub review: u32,
}

/// Remaining room per deck for today.
#[derive(Debug, Clone)]
pub struct LimitTree {
    parent: HashMap<DeckId, Option<DeckId>>,
    remaining: HashMap<DeckId, DailyLimits>,
    /// Remaining total (new + review) room; absent = no total limit.
    total: HashMap<DeckId, u32>,
    weight: HashMap<DeckId, u8>,
    bury: HashMap<DeckId, bool>,
    scope: Option<DeckId>,
    /// Decks outside the scope that join it as roots of their own (first decks of the same
    /// language pair).
    guests: HashSet<DeckId>,
}

/// A card with the deck path from the scope down to its own deck.
type PathedCard = (Vec<DeckId>, Candidate);

impl LimitTree {
    /// `scope` is the studied deck (`None` = all decks). Decks missing from `decks` are ignored.
    pub fn new(
        decks: &[DeckNode],
        done: &HashMap<DeckId, DoneToday>,
        scope: Option<DeckId>,
    ) -> Self {
        let parent: HashMap<DeckId, Option<DeckId>> =
            decks.iter().map(|deck| (deck.id, deck.parent)).collect();
        let mut subtree_done: HashMap<DeckId, DoneToday> = HashMap::new();
        for (deck, counts) in done {
            let mut cursor = Some(*deck);
            let mut guard = 0;
            while let Some(id) = cursor {
                if !parent.contains_key(&id) || guard > decks.len() {
                    break;
                }
                let entry = subtree_done.entry(id).or_default();
                entry.new += counts.new;
                entry.review += counts.review;
                cursor = parent[&id];
                guard += 1;
            }
        }
        let remaining = decks
            .iter()
            .map(|deck| {
                let done = subtree_done.get(&deck.id).copied().unwrap_or_default();
                (
                    deck.id,
                    DailyLimits {
                        new: deck.limits.new.saturating_sub(done.new),
                        review: deck.limits.review.saturating_sub(done.review),
                    },
                )
            })
            .collect();
        let total = decks
            .iter()
            .filter_map(|deck| {
                let done = subtree_done.get(&deck.id).copied().unwrap_or_default();
                deck.total
                    .map(|limit| (deck.id, limit.saturating_sub(done.new + done.review)))
            })
            .collect();
        Self {
            parent,
            remaining,
            total,
            weight: decks.iter().map(|deck| (deck.id, deck.weight)).collect(),
            bury: decks
                .iter()
                .map(|deck| (deck.id, deck.bury_siblings))
                .collect(),
            scope,
            guests: HashSet::new(),
        }
    }

    /// Adds decks outside the scope to it, each a root with its own limits.
    pub fn with_guests(mut self, guests: impl IntoIterator<Item = DeckId>) -> Self {
        self.guests.extend(
            guests
                .into_iter()
                .filter(|deck| self.parent.contains_key(deck)),
        );
        self
    }

    /// Decks whose cards belong to the scope (the studied deck and its subdecks, or all).
    pub fn scope_decks(&self) -> Vec<DeckId> {
        let mut decks: Vec<DeckId> = self
            .parent
            .keys()
            .copied()
            .filter(|deck| self.path(*deck).is_some())
            .collect();
        decks.sort();
        decks
    }

    /// Decks from `deck` up to the scope root; `None` when `deck` is outside the scope.
    fn path(&self, deck: DeckId) -> Option<Vec<DeckId>> {
        let mut path = Vec::new();
        let mut cursor = Some(deck);
        while let Some(id) = cursor {
            if !self.parent.contains_key(&id) || path.len() > self.parent.len() {
                return None;
            }
            path.push(id);
            if Some(id) == self.scope || self.guests.contains(&id) {
                return Some(path);
            }
            cursor = self.parent[&id];
        }
        self.scope.is_none().then_some(path)
    }

    /// Room left for `deck`'s cards: the smallest remaining limit on its path.
    pub fn room(&self, deck: DeckId) -> DailyLimits {
        let Some(path) = self.path(deck) else {
            return DailyLimits::default();
        };
        path.iter().map(|id| self.limits_of(*id)).fold(
            DailyLimits {
                new: u32::MAX,
                review: u32::MAX,
            },
            |room, limits| DailyLimits {
                new: room.new.min(limits.new),
                review: room.review.min(limits.review),
            },
        )
    }

    /// A deck's remaining room, the total limit included.
    fn limits_of(&self, deck: DeckId) -> DailyLimits {
        let limits = self.remaining[&deck];
        match self.total.get(&deck) {
            Some(total) => DailyLimits {
                new: limits.new.min(*total),
                review: limits.review.min(*total),
            },
            None => limits,
        }
    }

    /// Orders `cards` so that each level of the tree below the scope shares them by weight,
    /// keeping the order of the cards within each deck.
    pub fn weighted_order(&self, cards: &[Candidate]) -> Vec<Candidate> {
        let items: Vec<PathedCard> = cards
            .iter()
            .filter_map(|card| {
                let mut path = self.path(card.deck_id)?;
                path.reverse();
                Some((path, *card))
            })
            .collect();
        // With a studied deck, level 0 is that deck; with all decks, level 0 are the roots.
        let level = usize::from(self.scope.is_some());
        self.merge(items, level)
    }

    fn merge(&self, items: Vec<PathedCard>, level: usize) -> Vec<Candidate> {
        // Branch per deck at `level`; `None` = cards of the deck one level up itself.
        let mut groups: Vec<(Option<DeckId>, Vec<PathedCard>)> = Vec::new();
        for item in items {
            let key = item.0.get(level).copied();
            match groups.iter_mut().find(|(known, _)| *known == key) {
                Some((_, group)) => group.push(item),
                None => groups.push((key, vec![item])),
            }
        }
        let mut streams: Vec<(u8, std::collections::VecDeque<Candidate>)> = groups
            .into_iter()
            .map(|(key, group)| {
                let weight = key.map_or(OWN_CARDS_WEIGHT, |deck| {
                    self.weight.get(&deck).copied().unwrap_or(OWN_CARDS_WEIGHT)
                });
                let cards = match key {
                    Some(_) if level < crate::validation::MAX_DECK_DEPTH * 4 => {
                        self.merge(group, level + 1)
                    }
                    _ => group.into_iter().map(|(_, card)| card).collect(),
                };
                (weight.max(1), cards.into())
            })
            .collect();
        if streams.len() == 1 {
            return streams
                .pop()
                .map(|(_, cards)| cards.into())
                .unwrap_or_default();
        }
        // Smooth weighted round robin: the stream furthest behind its share goes next.
        let mut taken = vec![0u64; streams.len()];
        let mut out = Vec::new();
        loop {
            let next = streams
                .iter()
                .enumerate()
                .filter(|(_, (_, cards))| !cards.is_empty())
                .min_by(|(a, (wa, _)), (b, (wb, _))| {
                    // (taken + 1) / weight, compared without division.
                    ((taken[*a] + 1) * u64::from(*wb)).cmp(&((taken[*b] + 1) * u64::from(*wa)))
                })
                .map(|(index, _)| index);
            let Some(index) = next else { break };
            taken[index] += 1;
            if let Some(card) = streams[index].1.pop_front() {
                out.push(card);
            }
        }
        out
    }

    fn take(&mut self, deck: DeckId, new: bool) -> bool {
        let room = self.room(deck);
        if (new && room.new == 0) || (!new && room.review == 0) {
            return false;
        }
        for id in self.path(deck).unwrap_or_default() {
            let limits = self.remaining.get_mut(&id).expect("deck on path");
            if new {
                limits.new -= 1;
            } else {
                limits.review -= 1;
            }
            if let Some(total) = self.total.get_mut(&id) {
                *total = total.saturating_sub(1);
            }
        }
        true
    }

    pub fn buries_siblings(&self, deck: DeckId) -> bool {
        self.bury.get(&deck).copied().unwrap_or(false)
    }

    /// Whether any deck on the path of the scope has hit a limit (for "nothing due" hints).
    pub fn scope_room(&self) -> DailyLimits {
        match self.scope {
            Some(scope) => self.room(scope),
            None => self
                .parent
                .iter()
                .filter(|(_, parent)| parent.is_none())
                .map(|(id, _)| self.limits_of(*id))
                .fold(DailyLimits::default(), |sum, limits| DailyLimits {
                    new: sum.new.saturating_add(limits.new),
                    review: sum.review.saturating_add(limits.review),
                }),
        }
    }
}

/// Which list a chosen card came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueKind {
    Learning,
    Review,
    New,
}

/// Counts shown during study.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct QueueCounts {
    pub new: u32,
    /// Intraday learning cards due today.
    pub learning: u32,
    /// Admitted review and day-learning cards.
    pub review: u32,
    /// Admitted reviews that were due before today.
    pub overdue: u32,
}

/// Candidates of the scope, each list in its natural order.
#[derive(Debug, Clone, Default)]
pub struct Candidates {
    /// Intraday learning cards due before the end of today, by due time.
    pub learning: Vec<Candidate>,
    /// Review and day-learning cards due before the end of today, by due time.
    pub reviews: Vec<Candidate>,
    /// New cards in introduction order.
    pub news: Vec<Candidate>,
    /// New cards introduced today in the scope, per template ordinal: `(ordinal, count)`. The
    /// direction with fewer goes first, so the balance holds across queue rebuilds.
    pub introduced_new: Vec<(u32, u32)>,
    /// Decks whose cards open the session.
    pub first: HashSet<DeckId>,
}

/// Today's queue after limits and sibling rules.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct QueuePlan {
    pub learning: Vec<Candidate>,
    pub reviews: Vec<Candidate>,
    pub news: Vec<Candidate>,
    pub day_start: TimestampMs,
    /// Decks whose cards open the session (their cards lead `reviews` and `news`).
    pub first: HashSet<DeckId>,
}

impl QueuePlan {
    /// Applies the limits of `tree` to the candidates. `seen_notes` are notes that already had a
    /// card answered today (their siblings were buried or are being learned).
    pub fn build(
        candidates: Candidates,
        mut tree: LimitTree,
        seen_notes: &HashSet<NoteId>,
        day_start: TimestampMs,
    ) -> Self {
        let mut gathered: HashSet<NoteId> = HashSet::new();
        let learning_notes: HashSet<NoteId> = candidates
            .learning
            .iter()
            .map(|card| card.note_id)
            .collect();
        let mut admit = |card: &Candidate, new: bool, tree: &mut LimitTree| {
            let bury = tree.buries_siblings(card.deck_id);
            if bury
                && (gathered.contains(&card.note_id)
                    || learning_notes.contains(&card.note_id)
                    || seen_notes.contains(&card.note_id))
            {
                return false;
            }
            if !tree.take(card.deck_id, new) {
                return false;
            }
            gathered.insert(card.note_id);
            true
        };
        let reviews = tree
            .weighted_order(&candidates.reviews)
            .iter()
            .filter(|card| admit(card, false, &mut tree))
            .copied()
            .collect();
        // New cards: one direction after the other, each stream keeping its own order. A card
        // refused (sibling or limit) passes the turn to the next card of the same stream.
        let mut streams: Vec<(u32, std::collections::VecDeque<Candidate>)> = Vec::new();
        for card in &tree.weighted_order(&candidates.news) {
            match streams
                .iter_mut()
                .find(|(ordinal, _)| *ordinal == card.template_ordinal)
            {
                Some((_, stream)) => stream.push_back(*card),
                None => streams.push((card.template_ordinal, [*card].into())),
            }
        }
        let introduced = |ordinal: u32| {
            candidates
                .introduced_new
                .iter()
                .find(|(known, _)| *known == ordinal)
                .map_or(0, |(_, count)| *count)
        };
        streams.sort_by_key(|(ordinal, _)| (introduced(*ordinal), *ordinal));
        let mut news = Vec::new();
        while streams.iter().any(|(_, stream)| !stream.is_empty()) {
            for (_, stream) in &mut streams {
                while let Some(card) = stream.pop_front() {
                    if admit(&card, true, &mut tree) {
                        news.push(card);
                        break;
                    }
                }
            }
        }
        let first = candidates.first;
        let lead = |cards: Vec<Candidate>| -> Vec<Candidate> {
            let (mut leading, rest): (Vec<Candidate>, Vec<Candidate>) = cards
                .into_iter()
                .partition(|card| first.contains(&card.deck_id));
            leading.extend(rest);
            leading
        };
        let reviews = lead(reviews);
        let news = lead(news);
        Self {
            learning: candidates.learning,
            reviews,
            news,
            day_start,
            first,
        }
    }

    /// A queue over a fixed list of cards (studying chosen cards again): no limits.
    pub fn fixed(learning: Vec<Candidate>, cards: Vec<Candidate>, day_start: TimestampMs) -> Self {
        let learning_ids: HashSet<CardId> = learning.iter().map(|card| card.card_id).collect();
        Self {
            learning,
            reviews: cards
                .into_iter()
                .filter(|card| !learning_ids.contains(&card.card_id))
                .collect(),
            news: Vec::new(),
            day_start,
            first: HashSet::new(),
        }
    }

    pub fn counts(&self) -> QueueCounts {
        QueueCounts {
            new: self.news.len() as u32,
            learning: self.learning.len() as u32,
            review: self.reviews.len() as u32,
            overdue: self
                .reviews
                .iter()
                .filter(|card| card.due_at.is_some_and(|due| due < self.day_start))
                .count() as u32,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.learning.is_empty() && self.reviews.is_empty() && self.news.is_empty()
    }

    /// The card to show at `now`. `answered` is the number of cards answered in the session so
    /// far; it spreads new cards evenly among the reviews.
    pub fn next(&self, now: TimestampMs, answered: u32) -> Option<(Candidate, QueueKind)> {
        let due_now = |card: &&Candidate| card.due_at.is_some_and(|due| due <= now);
        let first = |card: &&Candidate| self.first.contains(&card.deck_id);
        // Cards of first decks open the session, in the usual order among themselves.
        if let Some(card) = self.learning.iter().filter(first).find(due_now) {
            return Some((*card, QueueKind::Learning));
        }
        if let Some(card) = self.reviews.first().filter(first) {
            return Some((*card, QueueKind::Review));
        }
        if let Some(card) = self.news.first().filter(first) {
            return Some((*card, QueueKind::New));
        }
        if let Some(card) = self.learning.iter().find(due_now) {
            return Some((*card, QueueKind::Learning));
        }
        let review = self.reviews.first();
        let new = self.news.first();
        match (review, new) {
            (Some(review), Some(new)) => {
                let reviews = self.reviews.len() as u32;
                let news = self.news.len() as u32;
                // Show a new card after every `ratio - 1` reviews.
                let ratio = (reviews + news) / news;
                if (answered + 1).is_multiple_of(ratio.max(1)) {
                    Some((*new, QueueKind::New))
                } else {
                    Some((*review, QueueKind::Review))
                }
            }
            (Some(review), None) => Some((*review, QueueKind::Review)),
            (None, Some(new)) => Some((*new, QueueKind::New)),
            (None, None) => {
                let ahead = TimestampMs(now.0 + LEARN_AHEAD_MS);
                self.learning
                    .iter()
                    .filter(|card| card.due_at.is_some_and(|due| due <= ahead))
                    .min_by_key(|card| card.due_at)
                    .map(|card| (*card, QueueKind::Learning))
            }
        }
    }

    /// Earliest due time among learning cards not yet due at `now` (to tell the user when to
    /// come back).
    pub fn next_learning_due(&self, now: TimestampMs) -> Option<TimestampMs> {
        self.learning
            .iter()
            .filter_map(|card| card.due_at)
            .filter(|due| *due > now)
            .min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: TimestampMs = TimestampMs(1_000_000);

    fn node(id: i64, parent: Option<i64>, new: u32, review: u32) -> DeckNode {
        DeckNode {
            id: DeckId(id),
            parent: parent.map(DeckId),
            limits: DailyLimits { new, review },
            bury_siblings: false,
            total: None,
            weight: 5,
        }
    }

    fn card(id: i64, deck: i64, due: Option<i64>) -> Candidate {
        Candidate {
            card_id: CardId(id),
            note_id: NoteId(id),
            deck_id: DeckId(deck),
            due_at: due.map(TimestampMs),
            template_ordinal: 0,
        }
    }

    fn plan(
        decks: &[DeckNode],
        done: &[(i64, u32, u32)],
        scope: Option<i64>,
        c: Candidates,
    ) -> QueuePlan {
        let done = done
            .iter()
            .map(|(deck, new, review)| {
                (
                    DeckId(*deck),
                    DoneToday {
                        new: *new,
                        review: *review,
                    },
                )
            })
            .collect();
        let tree = LimitTree::new(decks, &done, scope.map(DeckId));
        QueuePlan::build(c, tree, &HashSet::new(), TimestampMs(500_000))
    }

    #[test]
    fn a_total_limit_caps_new_and_review_cards_together() {
        let mut parent = node(1, None, 10, 10);
        parent.total = Some(5);
        let decks = [parent, node(2, Some(1), 10, 10)];
        let candidates = Candidates {
            reviews: (1..=4).map(|id| card(id, 2, Some(100))).collect(),
            news: (11..=14).map(|id| card(id, 2, None)).collect(),
            ..Candidates::default()
        };
        // Two cards of the deck were already answered today.
        let queue = plan(&decks, &[(2, 1, 1)], Some(1), candidates);
        assert_eq!(queue.reviews.len() + queue.news.len(), 3);
        assert_eq!(queue.reviews.len(), 3);
    }

    #[test]
    fn subdecks_share_the_parent_room_by_weight() {
        let mut heavy = node(2, Some(1), 100, 100);
        heavy.weight = 6;
        let mut light = node(3, Some(1), 100, 100);
        light.weight = 3;
        let decks = [node(1, None, 9, 100), heavy, light];
        let mut news: Vec<Candidate> = (1..=20).map(|id| card(id, 3, None)).collect();
        news.extend((21..=40).map(|id| card(id, 2, None)));
        let candidates = Candidates {
            news,
            ..Candidates::default()
        };
        let queue = plan(&decks, &[], Some(1), candidates);
        let from = |deck: i64| {
            queue
                .news
                .iter()
                .filter(|c| c.deck_id == DeckId(deck))
                .count()
        };
        assert_eq!((from(2), from(3)), (6, 3));
        // Each deck keeps its own order.
        let light_ids: Vec<i64> = queue
            .news
            .iter()
            .filter(|c| c.deck_id == DeckId(3))
            .map(|c| c.card_id.0)
            .collect();
        assert_eq!(light_ids, vec![1, 2, 3]);
    }

    #[test]
    fn weights_apply_on_every_level() {
        // 1 → {2 (w 5) → {4 (w 9), 5 (w 1)}, 3 (w 5)}
        let mut four = node(4, Some(2), 100, 100);
        four.weight = 9;
        let mut five = node(5, Some(2), 100, 100);
        five.weight = 1;
        let decks = [
            node(1, None, 20, 100),
            node(2, Some(1), 100, 100),
            node(3, Some(1), 100, 100),
            four,
            five,
        ];
        let mut news: Vec<Candidate> = (1..=30).map(|id| card(id, 5, None)).collect();
        news.extend((31..=60).map(|id| card(id, 4, None)));
        news.extend((61..=90).map(|id| card(id, 3, None)));
        let queue = plan(
            &decks,
            &[],
            Some(1),
            Candidates {
                news,
                ..Candidates::default()
            },
        );
        let from = |deck: i64| {
            queue
                .news
                .iter()
                .filter(|c| c.deck_id == DeckId(deck))
                .count()
        };
        assert_eq!(from(3), 10);
        assert_eq!((from(4), from(5)), (9, 1));
    }

    #[test]
    fn a_parent_limit_caps_its_children() {
        // Parent 1 allows 3 reviews; children allow 5 each.
        let decks = [
            node(1, None, 10, 3),
            node(2, Some(1), 10, 5),
            node(3, Some(1), 10, 5),
        ];
        let reviews = (1..=8)
            .map(|i| card(i, if i % 2 == 0 { 2 } else { 3 }, Some(0)))
            .collect();
        let result = plan(
            &decks,
            &[],
            Some(1),
            Candidates {
                reviews,
                ..Default::default()
            },
        );
        assert_eq!(result.counts().review, 3);
    }

    #[test]
    fn a_child_limit_holds_when_studying_the_parent() {
        let decks = [node(1, None, 10, 100), node(2, Some(1), 10, 1)];
        let reviews = vec![
            card(1, 2, Some(0)),
            card(2, 2, Some(1)),
            card(3, 1, Some(2)),
        ];
        let result = plan(
            &decks,
            &[],
            Some(1),
            Candidates {
                reviews,
                ..Default::default()
            },
        );
        let ids: Vec<i64> = result.reviews.iter().map(|c| c.card_id.0).collect();
        assert_eq!(ids, [1, 3]);
    }

    #[test]
    fn studying_a_child_ignores_the_parent_limit_but_counts_done_cards_upwards() {
        let decks = [node(1, None, 2, 1), node(2, Some(1), 5, 5)];
        let news = (1..=6).map(|i| card(i, 2, None)).collect();
        // Child studied alone: only its own limit (5) applies.
        let child = plan(
            &decks,
            &[],
            Some(2),
            Candidates {
                news,
                ..Default::default()
            },
        );
        assert_eq!(child.counts().new, 5);
        // Two new cards already introduced in the child exhaust the parent's limit of 2.
        let news = (1..=6).map(|i| card(i, 2, None)).collect();
        let parent = plan(
            &decks,
            &[(2, 2, 0)],
            Some(1),
            Candidates {
                news,
                ..Default::default()
            },
        );
        assert_eq!(parent.counts().new, 0);
    }

    #[test]
    fn all_decks_scope_covers_every_tree() {
        let decks = [
            node(1, None, 1, 10),
            node(2, None, 1, 10),
            node(3, Some(2), 1, 10),
        ];
        let news = vec![
            card(1, 1, None),
            card(2, 1, None),
            card(3, 3, None),
            card(4, 2, None),
        ];
        let result = plan(
            &decks,
            &[],
            None,
            Candidates {
                news,
                ..Default::default()
            },
        );
        let ids: Vec<i64> = result.news.iter().map(|c| c.card_id.0).collect();
        assert_eq!(
            ids,
            [1, 3],
            "deck 2's single slot goes to its subdeck card first"
        );
        assert_eq!(
            LimitTree::new(&decks, &HashMap::new(), None)
                .scope_decks()
                .len(),
            3
        );
        assert_eq!(
            LimitTree::new(&decks, &HashMap::new(), Some(DeckId(2))).scope_decks(),
            [DeckId(2), DeckId(3)]
        );
    }

    #[test]
    fn cards_outside_the_scope_are_never_admitted() {
        let decks = [node(1, None, 10, 10), node(2, None, 10, 10)];
        let reviews = vec![card(1, 2, Some(0))];
        let result = plan(
            &decks,
            &[],
            Some(1),
            Candidates {
                reviews,
                ..Default::default()
            },
        );
        assert!(result.is_empty());
    }

    #[test]
    fn siblings_are_gathered_once_when_burying() {
        let mut decks = [node(1, None, 10, 10)];
        decks[0].bury_siblings = true;
        let mut sibling = card(2, 1, None);
        sibling.note_id = NoteId(1);
        let candidates = Candidates {
            reviews: vec![card(1, 1, Some(0))],
            news: vec![sibling, card(3, 1, None)],
            ..Default::default()
        };
        let result = plan(&decks, &[], Some(1), candidates.clone());
        assert_eq!(
            result.news.iter().map(|c| c.card_id.0).collect::<Vec<_>>(),
            [3]
        );
        decks[0].bury_siblings = false;
        let result = plan(&decks, &[], Some(1), candidates);
        assert_eq!(result.news.len(), 2);
    }

    #[test]
    fn new_cards_alternate_directions_and_each_comes_from_another_note() {
        let mut decks = [node(1, None, 6, 10)];
        decks[0].bury_siblings = true;
        // Fresh install: forward and reverse card of each note next to each other.
        let fresh: Vec<Candidate> = (1..=8)
            .flat_map(|note| {
                [0, 1].map(|ordinal| Candidate {
                    card_id: CardId(note * 10 + ordinal),
                    note_id: NoteId(note),
                    deck_id: DeckId(1),
                    due_at: None,
                    template_ordinal: ordinal as u32,
                })
            })
            .collect();
        let candidates = Candidates {
            news: fresh,
            ..Default::default()
        };
        let result = plan(&decks, &[], Some(1), candidates);
        let picked: Vec<(i64, u32)> = result
            .news
            .iter()
            .map(|c| (c.note_id.0, c.template_ordinal))
            .collect();
        assert_eq!(picked, [(1, 0), (2, 1), (3, 0), (4, 1), (5, 0), (6, 1)]);

        // Update to a reversed type: reverse cards were appended after every forward card.
        let mut news: Vec<Candidate> = (20..=25).map(|note| card(note, 1, None)).collect();
        news.extend((1..=6).map(|note| {
            let mut reverse = card(100 + note, 1, None);
            reverse.note_id = NoteId(note);
            reverse.template_ordinal = 1;
            reverse
        }));
        let result = plan(
            &decks,
            &[],
            Some(1),
            Candidates {
                news,
                ..Default::default()
            },
        );
        let ordinals: Vec<u32> = result.news.iter().map(|c| c.template_ordinal).collect();
        assert_eq!(ordinals, [0, 1, 0, 1, 0, 1]);

        // The queue is rebuilt after every rating: once a forward card was introduced today,
        // the reverse direction goes first.
        let mut news: Vec<Candidate> = (20..=25).map(|note| card(note, 1, None)).collect();
        let mut reverse = card(101, 1, None);
        reverse.note_id = NoteId(1);
        reverse.template_ordinal = 1;
        news.push(reverse);
        let rebuilt = plan(
            &decks,
            &[],
            Some(1),
            Candidates {
                news,
                introduced_new: vec![(0, 1)],
                ..Default::default()
            },
        );
        assert_eq!(rebuilt.news[0].template_ordinal, 1);
        let balanced = plan(
            &decks,
            &[],
            Some(1),
            Candidates {
                news: rebuilt.news.clone(),
                introduced_new: vec![(0, 1), (1, 1)],
                ..Default::default()
            },
        );
        assert_eq!(balanced.news[0].template_ordinal, 0);
    }

    #[test]
    fn learning_due_now_comes_first_then_reviews_mix_with_new_cards() {
        let decks = [node(1, None, 10, 10)];
        let candidates = Candidates {
            learning: vec![
                card(10, 1, Some(NOW.0 - 1)),
                card(11, 1, Some(NOW.0 + 60_000)),
            ],
            reviews: (1..=4).map(|i| card(i, 1, Some(0))).collect(),
            news: vec![card(20, 1, None), card(21, 1, None)],
            introduced_new: Vec::new(),
            first: HashSet::new(),
        };
        let result = plan(&decks, &[], Some(1), candidates);
        assert_eq!(
            result.next(NOW, 0),
            Some((card(10, 1, Some(NOW.0 - 1)), QueueKind::Learning))
        );
        let mut without_learning = result.clone();
        without_learning.learning.clear();
        // 4 reviews + 2 new: a new card every third card.
        let kinds: Vec<QueueKind> = (0..3)
            .map(|i| without_learning.next(NOW, i).unwrap().1)
            .collect();
        assert_eq!(
            kinds,
            [QueueKind::Review, QueueKind::Review, QueueKind::New]
        );
    }

    #[test]
    fn cards_of_first_decks_open_the_session() {
        // Deck 2 is an alphabet (first deck) under the same root as deck 1.
        let decks = [
            node(1, None, 10, 10),
            node(2, Some(1), 10, 10),
            node(3, Some(1), 10, 10),
        ];
        let candidates = Candidates {
            learning: vec![card(10, 3, Some(NOW.0 - 1)), card(11, 2, Some(NOW.0 - 1))],
            reviews: vec![
                card(1, 3, Some(0)),
                card(2, 2, Some(50)),
                card(3, 3, Some(60)),
            ],
            news: vec![card(20, 3, None), card(21, 2, None), card(22, 2, None)],
            introduced_new: Vec::new(),
            first: [DeckId(2)].into(),
        };
        let mut queue = plan(&decks, &[], Some(1), candidates);
        let ids = |cards: &[Candidate]| cards.iter().map(|card| card.card_id.0).collect::<Vec<_>>();
        assert_eq!(ids(&queue.reviews), [2, 1, 3]);
        assert_eq!(ids(&queue.news), [21, 22, 20]);
        // Learning of the first deck, then its review, then its new cards, then the rest.
        let mut shown = Vec::new();
        for answered in 0..9 {
            let Some((card, _)) = queue.next(NOW, answered) else {
                break;
            };
            shown.push(card.card_id.0);
            queue.learning.retain(|c| c.card_id != card.card_id);
            queue.reviews.retain(|c| c.card_id != card.card_id);
            queue.news.retain(|c| c.card_id != card.card_id);
        }
        assert_eq!(&shown[..5], [11, 2, 21, 22, 10]);
        assert_eq!(shown.len(), 8);
    }

    #[test]
    fn a_guest_deck_joins_the_scope_with_its_own_limits() {
        // Studying deck 1; deck 5 is a first deck elsewhere in the tree (a root of its own).
        let decks = [node(1, None, 1, 10), node(5, None, 2, 10)];
        let candidates = Candidates {
            news: vec![
                card(20, 1, None),
                card(21, 1, None),
                card(50, 5, None),
                card(51, 5, None),
                card(52, 5, None),
            ],
            first: [DeckId(5)].into(),
            ..Default::default()
        };
        let done = HashMap::new();
        let tree = LimitTree::new(&decks, &done, Some(DeckId(1)));
        assert_eq!(tree.room(DeckId(5)), DailyLimits::default());
        let tree = tree.with_guests([DeckId(5)]);
        assert_eq!(tree.room(DeckId(5)), DailyLimits { new: 2, review: 10 });
        let queue = QueuePlan::build(candidates, tree, &HashSet::new(), TimestampMs(0));
        let ids: Vec<i64> = queue.news.iter().map(|card| card.card_id.0).collect();
        // The guest's own limit (2) and the studied deck's (1) both hold.
        assert_eq!(ids, [50, 51, 20]);
    }

    #[test]
    fn learning_cards_are_shown_early_only_when_nothing_else_is_left() {
        let soon = card(11, 1, Some(NOW.0 + LEARN_AHEAD_MS - 1));
        let later = card(12, 1, Some(NOW.0 + LEARN_AHEAD_MS + 1));
        let queue = QueuePlan {
            learning: vec![later, soon],
            ..Default::default()
        };
        assert_eq!(queue.next(NOW, 0), Some((soon, QueueKind::Learning)));
        let queue = QueuePlan {
            learning: vec![later],
            ..Default::default()
        };
        assert_eq!(queue.next(NOW, 0), None);
        assert_eq!(queue.next_learning_due(NOW), later.due_at);
    }

    #[test]
    fn overdue_counts_reviews_due_before_today() {
        let decks = [node(1, None, 10, 10)];
        let reviews = vec![card(1, 1, Some(100)), card(2, 1, Some(600_000))];
        let result = plan(
            &decks,
            &[],
            Some(1),
            Candidates {
                reviews,
                ..Default::default()
            },
        );
        assert_eq!(
            result.counts(),
            QueueCounts {
                new: 0,
                learning: 0,
                review: 2,
                overdue: 1
            }
        );
    }

    #[test]
    fn fixed_queues_ignore_limits_and_keep_learning_separate() {
        let learning = vec![card(1, 1, Some(NOW.0))];
        let cards = vec![card(1, 1, Some(NOW.0)), card(2, 1, None)];
        let queue = QueuePlan::fixed(learning, cards, TimestampMs(0));
        assert_eq!(queue.counts().review, 1);
        assert_eq!(queue.counts().learning, 1);
    }
}
