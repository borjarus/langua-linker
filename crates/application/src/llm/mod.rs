//! Mnemonic associations from an AI provider (plan Phase 13, ADR-18).
//!
//! Flow: `generate` checks consent, provider and key, then writes one outbox row per requested
//! variant (`llm_requests`, status `queued`) and starts a durable `llm` job. The rows show on the
//! card at once as placeholders; studying never waits for them. The job takes each row through:
//!
//! 1. *Prepare* (one write transaction): consent still granted, note still there with the same
//!    text, input moderation, then the cache — a hit attaches the stored answer with zero network
//!    calls. Otherwise the local daily call limit is checked, the row becomes `sending` and its
//!    attempt counter goes up *before* the call (a kill while sending counts as an attempt: the
//!    provider may already have charged it).
//! 2. *Call* outside any transaction, cancellable, bounded by the adapter's timeouts.
//! 3. *Finish* (one write transaction): the call is logged without content; a valid, moderated
//!    answer goes to the cache and — only if the row is still `sending` and the note text is
//!    unchanged — becomes a `generated` association. Failures follow an explicit policy:
//!    - not sent (offline): back to `queued` with a growing retry time, attempt not counted;
//!      the outbox is resumed on start, on return to the foreground and by a periodic check
//!      while the app runs — never after the app was killed (no native background work);
//!    - timeout, rate limit/overload/5xx, invalid output, moderation or a refusal: retried in the
//!      same job up to [`MAX_ATTEMPTS`] provider calls in total, then `failed` (or `blocked`);
//!    - rejected key, provider quota or another 4xx: `failed` at once.
//!
//!    There is no exactly-once promise: a provider without idempotency keys may charge a call
//!    whose answer never arrived, and the attempt limit bounds that cost.
//!
//! Queue (contract 1.16, [`queue`]): rows run one at a time, in `queue_position` order, on one
//! runner thread per process ([`LlmService::kick`]). A `generate` call (and a resume) starts a
//! durable `llm` job that only *tracks* its rows: it reports progress and finishes once every row
//! is settled (done, failed, blocked, dismissed, or waiting for the network), so the job contract
//! stays as it was. The learner can pause the queue (the running request is interrupted and goes
//! back to the queue), cancel, retry or regenerate a request and move waiting ones.
//!
//! Extended versions (contract 1.15, [`GenerationMode`]): a row of prompt kind `extended` writes
//! the long Markdown text of an association instead of adding one. Its rows carry the operation
//! id with [`EXTENDED_OPERATION_SUFFIX`] (the outbox keeps one row per operation and variant).
//! In `extended` mode the row names its association from the start (the favorite, else the
//! first); in `both` mode it waits for the short row of the same variant and extends the
//! association that row attached.

pub mod dataset;
pub mod local;
pub mod moderation;
pub mod prompt;
pub mod queue;

use std::collections::HashSet;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use langualinker_domain::content::{AssociationProvenance, ModerationStatus, NewAssociation};
use langualinker_domain::deck::Deck;
use langualinker_domain::note::{Note, NoteTypeKind};
use langualinker_domain::{AssociationId, NoteId, TimestampMs, ValidationError};

use crate::jobs::{JobContext, JobKind, JobRecord, JobService, NewJob};
use crate::learning;
use crate::ports::{
    ApiKey, Clock, CollectionScope, EventSink, LlmClient, LlmFailure, LlmProtocol, LlmRequest,
    NoTelemetry, Rng, SecretStore, Telemetry,
};
use crate::repositories::{
    CachedAssociation, LlmCall, LlmRequestRow, LlmRequestStatus, NewLlmRequest, Repositories,
    UnitOfWork,
};
use crate::settings::{self, AI_KEY_SECRET, AI_PROVIDERS, Consent};
use crate::telemetry::MetricEvent;
use crate::{AppError, AppResult};
use queue::{GenerationQueue, QueueAction};

use prompt::{AnswerError, CacheInput, Params, PromptKind};

/// Provider calls per outbox row, shared by timeout, overload, parse and moderation retries.
pub const MAX_ATTEMPTS: u32 = 3;
/// Variants one request may ask for.
pub const MAX_VARIANTS: u32 = 3;
/// Local cost guard: provider calls per UTC day.
pub const DAILY_CALL_LIMIT: u32 = 100;
/// Offline rows give up after this many attempts to leave the device.
pub const MAX_OFFLINE_RETRIES: u32 = 200;
const OFFLINE_BACKOFF_MS: i64 = 30_000;
const OFFLINE_BACKOFF_MAX_MS: i64 = 15 * 60_000;
const DAY_MS: i64 = 86_400_000;
/// Rows a resumed outbox job takes at once.
const RESUME_BATCH: u32 = 20;
/// How long the runner waits for a row that is not due yet (an extended row waiting for its
/// short row) before it stops; the periodic resume starts it again.
const RUNNER_IDLE: Duration = Duration::from_secs(60);
/// A tracking job looks at its rows at least this often.
const TRACK_POLL: Duration = Duration::from_millis(250);

/// Why the running request is being interrupted.
const STOP_NONE: u8 = 0;
/// Cancelled: the row is dismissed.
const STOP_CANCEL: u8 = 1;
/// Paused: the row goes back to the queue.
const STOP_PAUSE: u8 = 2;

/// Suffix of the operation id of extended rows (see the module docs).
pub const EXTENDED_OPERATION_SUFFIX: &str = "#extended";
/// An extended row whose short row is still running looks again after this pause.
const EXTENDED_WAIT_MS: i64 = 5_000;

/// What a generation request asks for (contract `AssociationMode`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GenerationMode {
    /// A new short association per variant.
    #[default]
    Basic,
    /// The extended text of the note's favorite (else first) association.
    Extended,
    /// A new short association per variant, each followed by its extended text.
    Both,
}

/// Prefix of the id a placeholder carries in `AssociationDto.id` (`llm-<request id>`), so it can
/// never be mistaken for a stored association.
pub const PLACEHOLDER_PREFIX: &str = "llm-";

/// Stored error codes that are not contract codes.
const CODE_CONSENT: &str = "CONSENT_WITHDRAWN";
const CODE_STALE: &str = "STALE";
const CODE_DISMISSED: &str = "DISMISSED";

// ---------------------------------------------------------------- read model

/// What a placeholder shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GenerationState {
    Pending,
    OfflineQueued,
    Error,
    Blocked,
}

/// An outbox row as a card shows it, next to the stored associations.
#[derive(Debug, Clone, PartialEq)]
pub struct Generation {
    pub request_id: i64,
    pub note_id: NoteId,
    pub state: GenerationState,
    pub model: String,
    pub error: Option<AppError>,
    /// The answer becomes the extended text of an association.
    pub extended: bool,
}

impl Generation {
    pub fn placeholder_id(&self) -> String {
        format!("{PLACEHOLDER_PREFIX}{}", self.request_id)
    }
}

/// Parses `llm-<id>`; `None` for any other id.
pub fn parse_placeholder_id(value: &str) -> Option<i64> {
    value
        .strip_prefix(PLACEHOLDER_PREFIX)
        .filter(|digits| !digits.is_empty() && digits.len() <= 19)
        .and_then(|digits| digits.parse::<i64>().ok())
        .filter(|id| *id > 0)
}

fn stored_code(error: &AppError) -> String {
    match error {
        AppError::PermissionDenied { reason } => format!("PERMISSION_DENIED:{reason}"),
        other => other.code().to_owned(),
    }
}

/// The error a stored code stands for (details that are not stored are dropped).
fn error_from_code(code: &str) -> AppError {
    let (code, reason) = code.split_once(':').unwrap_or((code, ""));
    match code {
        "NETWORK_UNAVAILABLE" => AppError::NetworkUnavailable,
        "PROVIDER_TIMEOUT" => AppError::ProviderTimeout,
        "INVALID_PROVIDER_OUTPUT" => AppError::InvalidProviderOutput,
        "MODERATION_BLOCKED" => AppError::ModerationBlocked,
        "QUOTA_EXCEEDED" => AppError::QuotaExceeded { resets_at: 0 },
        "CANCELLED" => AppError::Cancelled,
        CODE_CONSENT => AppError::PermissionDenied {
            reason: "aiConsent",
        },
        "PERMISSION_DENIED" => AppError::PermissionDenied {
            reason: match reason {
                "aiConsent" => "aiConsent",
                "apiKey" => "apiKey",
                "apiKeyRejected" => "apiKeyRejected",
                "aiProvider" => "aiProvider",
                "aiModel" => "aiModel",
                "aiEndpoint" => "aiEndpoint",
                _ => "ai",
            },
        },
        _ => AppError::ProviderError { status: 0 },
    }
}

/// Placeholders of a note: requests still in flight, waiting offline, failed or blocked.
pub fn generations(tx: &mut dyn Repositories, note: NoteId) -> AppResult<Vec<Generation>> {
    Ok(tx
        .visible_llm_requests(note)?
        .into_iter()
        .map(|row| {
            let code = row.error_code.as_deref();
            let (state, error) = match row.status {
                LlmRequestStatus::Queued if code == Some("NETWORK_UNAVAILABLE") => {
                    (GenerationState::OfflineQueued, None)
                }
                LlmRequestStatus::Blocked if code == Some("MODERATION_BLOCKED") => {
                    (GenerationState::Blocked, Some(AppError::ModerationBlocked))
                }
                LlmRequestStatus::Blocked | LlmRequestStatus::Failed => (
                    GenerationState::Error,
                    Some(error_from_code(code.unwrap_or("PROVIDER_ERROR"))),
                ),
                _ => (GenerationState::Pending, None),
            };
            Generation {
                request_id: row.id,
                note_id: row.note_id,
                state,
                extended: row.prompt_kind == PromptKind::Extended.as_str(),
                model: row.model,
                error,
            }
        })
        .collect())
}

/// Removes a placeholder (the delete button on the card). An in-flight call is not aborted, but
/// its answer is no longer attached; it still goes to the cache.
pub fn dismiss(
    tx: &mut dyn Repositories,
    note: NoteId,
    request_id: i64,
    now: TimestampMs,
) -> AppResult<()> {
    let mut row = tx
        .llm_request(request_id)?
        .filter(|row| row.note_id == note)
        .filter(|row| {
            !matches!(
                row.status,
                LlmRequestStatus::Done | LlmRequestStatus::Dismissed
            )
        })
        .ok_or(AppError::NotFound {
            entity: "association",
        })?;
    row.status = LlmRequestStatus::Dismissed;
    row.error_code = Some(CODE_DISMISSED.into());
    row.next_attempt_at = None;
    tx.update_llm_request(&row, now)
}

// ---------------------------------------------------------------- provider and quota

/// The provider configuration a request uses.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderConfig {
    pub provider: String,
    pub protocol: LlmProtocol,
    pub model: String,
    pub endpoint: Option<String>,
    pub requires_key: bool,
}

/// Consent and provider settings, or the reason generation is not possible.
pub fn provider_config(tx: &mut dyn Repositories) -> AppResult<ProviderConfig> {
    let current = settings::read(tx)?;
    if current.ai_consent != Consent::Granted {
        return Err(AppError::PermissionDenied {
            reason: "aiConsent",
        });
    }
    let ai = current.doc.ai;
    let provider = ai
        .provider
        .as_deref()
        .and_then(|id| AI_PROVIDERS.iter().find(|provider| provider.id == id))
        .ok_or(AppError::PermissionDenied {
            reason: "aiProvider",
        })?;
    let model = ai
        .model
        .ok_or(AppError::PermissionDenied { reason: "aiModel" })?;
    let protocol = match provider.id {
        _ if provider.on_device => LlmProtocol::OnDevice,
        "anthropic" => LlmProtocol::Anthropic,
        "gemini" => LlmProtocol::Gemini,
        _ => LlmProtocol::OpenAiCompatible,
    };
    if provider.on_device && local::find(&model).is_none() {
        return Err(AppError::PermissionDenied { reason: "aiModel" });
    }
    if provider.custom_endpoint && ai.endpoint.is_none() {
        return Err(AppError::PermissionDenied {
            reason: "aiEndpoint",
        });
    }
    Ok(ProviderConfig {
        provider: provider.id.to_owned(),
        protocol,
        model,
        endpoint: ai.endpoint.filter(|_| provider.custom_endpoint),
        requires_key: provider.requires_key,
    })
}

/// Local daily call limit (UTC day).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quota {
    pub used: u32,
    pub limit: u32,
    pub resets_at: TimestampMs,
}

pub fn quota(tx: &mut dyn Repositories, now: TimestampMs) -> AppResult<Quota> {
    let day_start = now.0 - now.0.rem_euclid(DAY_MS);
    Ok(Quota {
        used: tx.llm_calls_since(TimestampMs(day_start))?,
        limit: DAILY_CALL_LIMIT,
        resets_at: TimestampMs(day_start + DAY_MS),
    })
}

/// 90th percentile of successful call durations since `since` (plan step 18); `None` without
/// calls. Only times are measured, never content.
pub fn latency_p90(tx: &mut dyn Repositories, since: TimestampMs) -> AppResult<Option<i64>> {
    let mut durations = tx.llm_call_durations(since)?;
    if durations.is_empty() {
        return Ok(None);
    }
    durations.sort_unstable();
    let rank = (durations.len() * 9).div_ceil(10).max(1) - 1;
    Ok(Some(durations[rank]))
}

// ---------------------------------------------------------------- note context

struct NoteContext {
    note: Note,
    deck: Deck,
    kind: NoteTypeKind,
}

fn note_context(tx: &mut dyn Repositories, note_id: NoteId) -> AppResult<NoteContext> {
    let note = learning::live_note(tx, note_id)?;
    let card = tx
        .cards_of_note(note.id)?
        .into_iter()
        .next()
        .ok_or(AppError::NotFound { entity: "card" })?;
    let deck = learning::live_deck(tx, card.deck_id)?;
    let kind = tx
        .note_type_by_id(note.note_type_id)?
        .ok_or(AppError::NotFound { entity: "noteType" })?
        .kind;
    Ok(NoteContext { note, deck, kind })
}

impl NoteContext {
    /// The short method of this note.
    fn prompt_kind(&self) -> PromptKind {
        PromptKind::for_note(self.kind, &self.note.fields.front)
    }

    fn is_word(&self) -> bool {
        matches!(
            self.kind,
            NoteTypeKind::Basic | NoteTypeKind::BasicAndReversed
        )
    }

    /// The prompt of a row: extended rows keep theirs, short rows follow the note.
    fn kind_of(&self, row: &LlmRequestRow) -> PromptKind {
        if row.prompt_kind == PromptKind::Extended.as_str() {
            PromptKind::Extended
        } else {
            self.prompt_kind()
        }
    }

    fn source_hash(&self) -> String {
        prompt::source_hash(
            &self.note.fields.front,
            &self.note.fields.back,
            self.deck.native_language,
            self.deck.target_language,
        )
    }

    fn cache_input<'a>(&'a self, config: &'a ProviderConfig, kind: PromptKind) -> CacheInput<'a> {
        CacheInput {
            kind,
            provider: &config.provider,
            model: &config.model,
            params: Params::for_request(config.protocol, kind),
            native: self.deck.native_language,
            target: self.deck.target_language,
            front: &self.note.fields.front,
            back: &self.note.fields.back,
        }
    }

    fn request(&self, config: &ProviderConfig, kind: PromptKind, variant: u8) -> LlmRequest {
        let params = Params::for_request(config.protocol, kind);
        LlmRequest {
            protocol: config.protocol,
            endpoint: config.endpoint.clone(),
            model: config.model.clone(),
            prompt_version: kind.version().to_owned(),
            system: prompt::system_prompt_for(
                kind,
                self.deck.native_language,
                self.deck.target_language,
                self.is_word(),
            ),
            user: prompt::user_prompt(&self.note.fields.front, &self.note.fields.back, variant),
            schema: prompt::answer_schema(),
            max_tokens: params.max_tokens,
            temperature: params.temperature,
        }
    }
}

/// The first `count` cache slots this note has not used yet: a new request asks for a new
/// association, while the same text in another note (or after the note was deleted and
/// re-created) reuses the cache.
fn free_slots(used: &HashSet<String>, input: &CacheInput<'_>, count: usize) -> Vec<String> {
    (0u32..)
        .map(|slot| input.key(slot))
        .filter(|key| !used.contains(key))
        .take(count)
        .collect()
}

/// The association an `extended` request writes to: the favorite, else the first.
fn extended_target(tx: &mut dyn Repositories, note: NoteId) -> AppResult<Option<AssociationId>> {
    let associations = tx.associations(note)?;
    Ok(associations
        .iter()
        .find(|association| association.is_favorite)
        .or_else(|| associations.first())
        .map(|association| association.id))
}

// ---------------------------------------------------------------- service

/// Generation use cases and the outbox runner.
pub struct LlmService<U: UnitOfWork> {
    db: Arc<U>,
    jobs: JobService<U>,
    events: Arc<dyn EventSink>,
    clock: Arc<dyn Clock>,
    rng: Arc<dyn Rng>,
    client: Arc<dyn LlmClient>,
    secrets: Option<Arc<dyn SecretStore>>,
    /// Opt-in metrics: provider latency, failures and retries (Phase 16).
    telemetry: Arc<dyn Telemetry>,
    /// Rows a job of this process tracks; a resume never tracks them twice.
    tracked: Arc<Mutex<HashSet<i64>>>,
    /// The one queue runner of this process.
    runner: Arc<Runner>,
    /// Told when the runner starts a row (`true`, rows still waiting) and when it stops.
    observer: Option<QueueObserver>,
    /// Pause before retrying a timeout or an overload (multiplied by the attempt number).
    retry_delay: Duration,
}

/// Receives the queue activity: `(generating, waiting rows)`. The app shows it as a background
/// work indicator (an Android foreground-service notification).
pub type QueueObserver = Arc<dyn Fn(bool, u32) + Send + Sync>;

#[derive(Default)]
struct Runner {
    state: Mutex<RunnerState>,
    /// Signalled when a row settles, the queue changes or the runner stops.
    changed: Condvar,
}

#[derive(Default)]
struct RunnerState {
    active: bool,
    /// Something changed since the runner last looked at the queue.
    dirty: bool,
    /// The row being generated and its stop switch.
    current: Option<(i64, Arc<AtomicU8>)>,
}

/// What the runner does next.
enum Next {
    Run(i64),
    /// Nothing due; the earliest row waits until then.
    Later(TimestampMs),
    Stop,
}

/// A row no longer needs the runner (for now): finished, or waiting for the network.
fn settled(row: &LlmRequestRow, now: TimestampMs) -> bool {
    match row.status {
        LlmRequestStatus::Queued => {
            row.error_code.as_deref() == Some("NETWORK_UNAVAILABLE")
                && row.next_attempt_at.is_some_and(|at| at > now)
        }
        LlmRequestStatus::Sending => false,
        _ => true,
    }
}

impl<U: UnitOfWork> Clone for LlmService<U> {
    fn clone(&self) -> Self {
        Self {
            db: self.db.clone(),
            jobs: self.jobs.clone(),
            events: self.events.clone(),
            clock: self.clock.clone(),
            rng: self.rng.clone(),
            client: self.client.clone(),
            secrets: self.secrets.clone(),
            telemetry: self.telemetry.clone(),
            tracked: self.tracked.clone(),
            runner: self.runner.clone(),
            observer: self.observer.clone(),
            retry_delay: self.retry_delay,
        }
    }
}

/// What preparing a row decided.
enum Prepared {
    /// Nothing to do (already handled, or another job has it).
    Skip,
    /// Finished without a network call (cache hit, stale note, blocked input, limits).
    Finished(AppResult<bool>),
    Send {
        request: LlmRequest,
        kind: PromptKind,
        provider: String,
        model: String,
        requires_key: bool,
    },
}

/// What finishing a call decided.
enum Finished {
    Done,
    Retry(Duration),
    Stop(AppResult<bool>),
}

/// Outcome of one provider call after parsing and moderation.
enum CallOutcome {
    Answer { text: String, model: String },
    Failure(LlmFailure),
    Invalid,
    Blocked,
}

impl CallOutcome {
    fn label(&self) -> &'static str {
        match self {
            Self::Answer { .. } => "ok",
            Self::Invalid => "invalidOutput",
            Self::Blocked => "moderationBlocked",
            Self::Failure(failure) => match failure {
                LlmFailure::NotSent => "notSent",
                LlmFailure::Timeout => "timeout",
                LlmFailure::Unauthorized => "unauthorized",
                LlmFailure::Quota => "quota",
                LlmFailure::Unavailable { .. } => "unavailable",
                LlmFailure::Rejected { .. } => "rejected",
                LlmFailure::Refused => "refused",
                LlmFailure::Malformed => "malformed",
                LlmFailure::Cancelled => "cancelled",
            },
        }
    }
}

impl<U: UnitOfWork + 'static> LlmService<U> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        db: Arc<U>,
        jobs: JobService<U>,
        events: Arc<dyn EventSink>,
        clock: Arc<dyn Clock>,
        rng: Arc<dyn Rng>,
        client: Arc<dyn LlmClient>,
        secrets: Option<Arc<dyn SecretStore>>,
    ) -> Self {
        Self {
            db,
            jobs,
            events,
            clock,
            rng,
            client,
            secrets,
            telemetry: Arc::new(NoTelemetry),
            tracked: Arc::default(),
            runner: Arc::default(),
            observer: None,
            retry_delay: Duration::from_millis(1_500),
        }
    }

    /// Records provider calls in the opt-in metrics.
    pub fn with_telemetry(mut self, telemetry: Arc<dyn Telemetry>) -> Self {
        self.telemetry = telemetry;
        self
    }

    /// Reports the queue activity (see [`QueueObserver`]).
    pub fn with_queue_observer(mut self, observer: QueueObserver) -> Self {
        self.observer = Some(observer);
        self
    }

    /// Pause before timeout/overload retries (tests use zero).
    pub fn with_retry_delay(mut self, delay: Duration) -> Self {
        self.retry_delay = delay;
        self
    }

    fn has_key(&self) -> bool {
        self.secrets
            .as_ref()
            .is_some_and(|store| store.has(AI_KEY_SECRET).unwrap_or(false))
    }

    fn key(&self) -> AppResult<Option<ApiKey>> {
        match &self.secrets {
            Some(store) => Ok(store.read(AI_KEY_SECRET)?.map(ApiKey)),
            None => Ok(None),
        }
    }

    /// GenerateAssociation: queues `variants` new associations of a note and starts a job.
    /// A repeated `operation_id` returns the same job and queues nothing again.
    pub fn generate(
        &self,
        operation_id: &str,
        note_id: NoteId,
        variants: u32,
    ) -> AppResult<JobRecord> {
        self.generate_with(operation_id, note_id, variants, GenerationMode::Basic)
    }

    /// [`Self::generate`] with a [`GenerationMode`]: `extended` queues one extended text of the
    /// note's favorite (else first) association and refuses a note without one
    /// (`VALIDATION_FAILED mode/noAssociation`); `both` queues a short association and its
    /// extended text per variant.
    pub fn generate_with(
        &self,
        operation_id: &str,
        note_id: NoteId,
        variants: u32,
        mode: GenerationMode,
    ) -> AppResult<JobRecord> {
        self.enqueue(operation_id, note_id, variants, mode, None)
    }

    /// Consent, provider, key and on-device model: what a new request needs.
    fn ready_config(&self) -> AppResult<ProviderConfig> {
        let config = self.db.read(provider_config)?;
        if config.requires_key && !self.has_key() {
            return Err(AppError::PermissionDenied { reason: "apiKey" });
        }
        // The on-device model must be downloaded and verified first (ADR-23).
        if config.protocol == LlmProtocol::OnDevice && !self.client.local_model_ready(&config.model)
        {
            return Err(AppError::PermissionDenied {
                reason: "localModel",
            });
        }
        Ok(config)
    }

    /// [`Self::generate_with`]; `target` names the association an extended request writes to
    /// (generating a finished extended request again), else the favorite is used.
    fn enqueue(
        &self,
        operation_id: &str,
        note_id: NoteId,
        variants: u32,
        mode: GenerationMode,
        target: Option<AssociationId>,
    ) -> AppResult<JobRecord> {
        if !(1..=MAX_VARIANTS).contains(&variants) {
            return Err(ValidationError::new("variants", "range").into());
        }
        let config = self.ready_config()?;
        let now = self.clock.now();
        let operation = operation_id.to_owned();
        let extended_operation = format!("{operation_id}{EXTENDED_OPERATION_SUFFIX}");
        let total = self.db.write(move |tx| {
            if tx.recorded_operation(&operation)?.is_some() {
                let rows = tx.llm_requests_of_operation(&operation)?.len()
                    + tx.llm_requests_of_operation(&extended_operation)?.len();
                return Ok(rows as u64);
            }
            let context = note_context(tx, note_id)?;
            if !context.deck.deck_type.capabilities().associations {
                return Err(ValidationError::new("noteId", "associationsHidden").into());
            }
            let (short, extended, target) = match mode {
                GenerationMode::Basic => (variants, 0, None),
                GenerationMode::Both => (variants, variants, None),
                GenerationMode::Extended => {
                    let live = tx.associations(note_id)?;
                    let named = target.filter(|id| live.iter().any(|item| item.id == *id));
                    let target = match named {
                        Some(id) => id,
                        None => extended_target(tx, note_id)?
                            .ok_or(ValidationError::new("mode", "noAssociation"))?,
                    };
                    (0, 1, Some(target))
                }
            };
            let quota = quota(tx, now)?;
            if quota.used + short + extended > quota.limit {
                return Err(AppError::QuotaExceeded {
                    resets_at: quota.resets_at.0,
                });
            }
            let used: HashSet<String> = tx.used_cache_keys(note_id)?.into_iter().collect();
            let source_hash = context.source_hash();
            for (kind, operation, count) in [
                (context.prompt_kind(), &operation, short),
                (PromptKind::Extended, &extended_operation, extended),
            ] {
                let input = context.cache_input(&config, kind);
                let keys = free_slots(&used, &input, count as usize);
                for (variant, cache_key) in keys.into_iter().enumerate() {
                    tx.insert_llm_request(
                        &NewLlmRequest {
                            note_id,
                            operation_id: operation.clone(),
                            variant: u8::try_from(variant).unwrap_or(0),
                            prompt_kind: kind.as_str().to_owned(),
                            prompt_version: kind.version().to_owned(),
                            provider: config.provider.clone(),
                            model: config.model.clone(),
                            cache_key,
                            source_hash: source_hash.clone(),
                            association_id: target,
                        },
                        now,
                    )?;
                }
            }
            Ok(u64::from(short + extended))
        })?;
        self.events
            .collection_changed(&[CollectionScope::Notes], self.clock.now());

        let service = self.clone();
        let operation = operation_id.to_owned();
        let job = self.jobs.start(
            NewJob {
                kind: JobKind::Llm,
                operation_id: Some(operation_id.to_owned()),
                total: Some(total),
            },
            Box::new(move |context| {
                // Short rows first: a `both` extended row needs its short row's association.
                let rows = service.db.read(move |tx| {
                    let mut rows = tx.llm_requests_of_operation(&operation)?;
                    rows.extend(tx.llm_requests_of_operation(&format!(
                        "{operation}{EXTENDED_OPERATION_SUFFIX}"
                    ))?);
                    Ok(rows)
                })?;
                let job_id = context.id().0.parse::<i64>().ok();
                let ids: Vec<i64> = rows.iter().map(|row| row.id).collect();
                let at = service.clock.now();
                let tagged = ids.clone();
                // Read again inside the write: the runner may have moved a row on meanwhile.
                service.db.write(move |tx| {
                    for id in tagged {
                        if let Some(mut row) = tx.llm_request(id)? {
                            row.job_id = job_id;
                            tx.update_llm_request(&row, at)?;
                        }
                    }
                    Ok(())
                })?;
                service.track(context, ids)
            }),
        )?;
        self.kick();
        Ok(job)
    }

    /// Requests left `sending` by a killed process go back to the queue; one that already used
    /// its attempts fails as a timeout (its answer is lost and may have been charged).
    pub fn recover_interrupted(&self) -> AppResult<usize> {
        let now = self.clock.now();
        self.db.write(move |tx| {
            let rows = tx.llm_requests_with_status(LlmRequestStatus::Sending)?;
            for mut row in rows.iter().cloned() {
                if row.attempts >= MAX_ATTEMPTS {
                    row.status = LlmRequestStatus::Failed;
                    row.error_code = Some("PROVIDER_TIMEOUT".into());
                    row.next_attempt_at = None;
                } else {
                    row.status = LlmRequestStatus::Queued;
                    row.error_code = Some("PROVIDER_TIMEOUT".into());
                    row.next_attempt_at = Some(now);
                }
                tx.update_llm_request(&row, now)?;
            }
            Ok(rows.len())
        })
    }

    /// Runs queued rows whose retry time has come (start, foreground, periodic check). Returns
    /// the job that tracks them, or `None` when nothing is due that no job tracks yet.
    pub fn resume(&self) -> AppResult<Option<JobRecord>> {
        self.kick();
        let now = self.clock.now();
        let due = self
            .db
            .read(move |tx| tx.due_llm_requests(now, RESUME_BATCH))?;
        let ids: Vec<i64> = {
            let tracked = self.tracked.lock().expect("llm registry");
            due.into_iter().filter(|id| !tracked.contains(id)).collect()
        };
        if ids.is_empty() {
            return Ok(None);
        }
        let service = self.clone();
        let total = ids.len() as u64;
        self.jobs
            .start(
                NewJob {
                    kind: JobKind::Llm,
                    operation_id: None,
                    total: Some(total),
                },
                Box::new(move |context| service.track(context, ids)),
            )
            .map(Some)
    }

    /// Starts the queue runner unless it runs already or the queue is paused.
    pub fn kick(&self) {
        let paused = self.db.read(queue::is_paused).unwrap_or(false);
        let mut state = self.runner.state.lock().expect("llm runner");
        state.dirty = true;
        self.runner.changed.notify_all();
        if state.active || paused {
            return;
        }
        state.active = true;
        drop(state);
        let service = self.clone();
        let spawned = std::thread::Builder::new()
            .name("llm-queue".into())
            .spawn(move || service.drain());
        if spawned.is_err() {
            tracing::warn!("AI queue runner not started");
            self.runner.state.lock().expect("llm runner").active = false;
        }
    }

    /// The runner: one due row after another, in queue order, until none is left.
    fn drain(&self) {
        let mut idle_since: Option<Instant> = None;
        loop {
            self.runner.state.lock().expect("llm runner").dirty = false;
            let now = self.clock.now();
            let next = self.db.read(move |tx| {
                if queue::is_paused(tx)? {
                    return Ok(Next::Stop);
                }
                if let Some(id) = tx.due_llm_requests(now, 1)?.into_iter().next() {
                    return Ok(Next::Run(id));
                }
                Ok(tx.earliest_llm_retry()?.map_or(Next::Stop, Next::Later))
            });
            match next {
                Ok(Next::Run(id)) => {
                    idle_since = None;
                    self.run_one(id);
                    continue;
                }
                Ok(Next::Later(at)) => {
                    let since = *idle_since.get_or_insert_with(Instant::now);
                    if since.elapsed() < RUNNER_IDLE {
                        let wait = u64::try_from((at.0 - now.0).clamp(50, 1_000)).unwrap_or(1_000);
                        let state = self.runner.state.lock().expect("llm runner");
                        if !state.dirty {
                            let _ = self
                                .runner
                                .changed
                                .wait_timeout(state, Duration::from_millis(wait));
                        }
                        continue;
                    }
                }
                Ok(Next::Stop) => {}
                Err(error) => tracing::warn!(code = error.code(), "AI queue not read"),
            }
            let mut state = self.runner.state.lock().expect("llm runner");
            if state.dirty {
                continue;
            }
            state.active = false;
            self.runner.changed.notify_all();
            break;
        }
        if let Some(observer) = &self.observer {
            observer(false, 0);
        }
    }

    fn run_one(&self, id: i64) {
        let stop = Arc::new(AtomicU8::new(STOP_NONE));
        self.runner.state.lock().expect("llm runner").current = Some((id, stop.clone()));
        // Screens showing the queue see the row start.
        self.changed();
        if let Some(observer) = &self.observer {
            let waiting = self
                .db
                .read(|tx| Ok(tx.queued_llm_requests()?.len()))
                .unwrap_or(0);
            observer(true, u32::try_from(waiting).unwrap_or(u32::MAX));
        }
        let cancel = || match stop.load(Ordering::SeqCst) {
            STOP_NONE => Ok(()),
            _ => Err(AppError::Cancelled),
        };
        match self.process(&cancel, id) {
            Err(AppError::Cancelled) => self.settle_stopped(id, stop.load(Ordering::SeqCst)),
            Err(error) => tracing::info!(code = error.code(), "AI request not generated"),
            Ok(_) => {}
        }
        self.runner.state.lock().expect("llm runner").current = None;
        self.runner.changed.notify_all();
    }

    /// An interrupted row: dismissed when cancelled, back in the queue when paused (the
    /// interrupted call does not count as an attempt).
    fn settle_stopped(&self, id: i64, reason: u8) {
        let at = self.clock.now();
        let written = self.db.write(move |tx| {
            let Some(mut row) = tx.llm_request(id)? else {
                return Ok(());
            };
            let interrupted = row.status == LlmRequestStatus::Sending
                || (row.status == LlmRequestStatus::Dismissed
                    && row.error_code.as_deref() == Some("CANCELLED"));
            if reason == STOP_PAUSE {
                if interrupted || row.status == LlmRequestStatus::Queued {
                    if interrupted {
                        row.attempts = row.attempts.saturating_sub(1);
                    }
                    row.status = LlmRequestStatus::Queued;
                    row.error_code = None;
                    row.next_attempt_at = None;
                    tx.update_llm_request(&row, at)?;
                }
            } else if matches!(
                row.status,
                LlmRequestStatus::Queued | LlmRequestStatus::Sending
            ) {
                mark(
                    tx,
                    row,
                    LlmRequestStatus::Dismissed,
                    Some("CANCELLED".into()),
                    at,
                )?;
            }
            Ok(())
        });
        if written.is_err() {
            tracing::warn!("interrupted AI request not settled");
        }
        self.changed();
    }

    /// Interrupts the running request if it is one of `ids`.
    fn interrupt(&self, ids: &[i64], reason: u8) {
        let state = self.runner.state.lock().expect("llm runner");
        if let Some((id, stop)) = &state.current
            && (ids.is_empty() || ids.contains(id))
        {
            stop.store(reason, Ordering::SeqCst);
        }
    }

    /// A placeholder was removed on the card: a running call for it stops.
    pub fn dismissed(&self, request_id: i64) {
        self.interrupt(&[request_id], STOP_CANCEL);
        self.kick();
    }

    /// Work of an `llm` job: waits until every row is settled, then succeeds when at least one
    /// association was attached (or nothing failed), otherwise fails with the first row's error.
    /// Cancelling the job dismisses its rows that have not run yet and stops a running one.
    fn track(&self, context: &JobContext<U>, ids: Vec<i64>) -> AppResult<Option<String>> {
        let ids: Vec<i64> = {
            let mut tracked = self.tracked.lock().expect("llm registry");
            ids.into_iter().filter(|id| tracked.insert(*id)).collect()
        };
        let outcome = self.track_rows(context, &ids);
        let mut tracked = self.tracked.lock().expect("llm registry");
        for id in &ids {
            tracked.remove(id);
        }
        outcome
    }

    fn track_rows(&self, context: &JobContext<U>, ids: &[i64]) -> AppResult<Option<String>> {
        let total = ids.len() as u64;
        let mut reported = None;
        loop {
            if context.check_cancelled().is_err() {
                self.cancel_rows(ids);
                return Err(AppError::Cancelled);
            }
            let now = self.clock.now();
            let wanted = ids.to_vec();
            let rows = self.db.read(move |tx| {
                let mut rows = Vec::with_capacity(wanted.len());
                for id in wanted {
                    if let Some(row) = tx.llm_request(id)? {
                        rows.push(row);
                    }
                }
                Ok(rows)
            })?;
            let gone = total - rows.len() as u64;
            // An extended row waiting for a short row that waits for the network waits too.
            let offline: HashSet<(String, u8)> = rows
                .iter()
                .filter(|row| row.status == LlmRequestStatus::Queued && settled(row, now))
                .map(|row| (row.operation_id.clone(), row.variant))
                .collect();
            let done = gone
                + rows
                    .iter()
                    .filter(|row| {
                        settled(row, now)
                            || (row.status == LlmRequestStatus::Queued
                                && row
                                    .operation_id
                                    .strip_suffix(EXTENDED_OPERATION_SUFFIX)
                                    .is_some_and(|base| {
                                        offline.contains(&(base.to_owned(), row.variant))
                                    }))
                    })
                    .count() as u64;
            if reported != Some(done) {
                if let Err(error) = context.progress(done, total) {
                    if error == AppError::Cancelled {
                        self.cancel_rows(ids);
                    }
                    return Err(error);
                }
                reported = Some(done);
            }
            if done == total {
                return self.outcome(&rows, now);
            }
            let state = self.runner.state.lock().expect("llm runner");
            let _ = self.runner.changed.wait_timeout(state, TRACK_POLL);
        }
    }

    fn outcome(&self, rows: &[LlmRequestRow], now: TimestampMs) -> AppResult<Option<String>> {
        if rows.iter().any(|row| row.status == LlmRequestStatus::Done) {
            return Ok(None);
        }
        let failed = rows.iter().find_map(|row| match row.status {
            LlmRequestStatus::Failed | LlmRequestStatus::Blocked | LlmRequestStatus::Queued => {
                row.error_code.clone()
            }
            _ => None,
        });
        match failed.as_deref() {
            None => Ok(None),
            Some("QUOTA_EXCEEDED") => {
                let quota = self.db.read(move |tx| quota(tx, now))?;
                Err(AppError::QuotaExceeded {
                    resets_at: quota.resets_at.0,
                })
            }
            Some("PROVIDER_ERROR") => Err(AppError::ProviderError { status: 0 }),
            Some(code) => Err(error_from_code(code)),
        }
    }

    /// Cancel policy of a job: its rows that have not finished are dismissed, never retried.
    fn cancel_rows(&self, ids: &[i64]) {
        self.interrupt(ids, STOP_CANCEL);
        let at = self.clock.now();
        let rest = ids.to_vec();
        let dismissed = self.db.write(move |tx| {
            for id in rest {
                if let Some(row) = tx.llm_request(id)?
                    && row.status == LlmRequestStatus::Queued
                {
                    mark(
                        tx,
                        row,
                        LlmRequestStatus::Dismissed,
                        Some("CANCELLED".into()),
                        at,
                    )?;
                }
            }
            Ok(())
        });
        if dismissed.is_err() {
            tracing::warn!("cancelled AI requests not dismissed");
        }
        self.changed();
    }

    // ------------------------------------------------------------ queue screen

    /// GetGenerationQueue.
    pub fn queue(&self) -> AppResult<GenerationQueue> {
        let running = self
            .runner
            .state
            .lock()
            .expect("llm runner")
            .current
            .is_some();
        let now = self.clock.now();
        self.db.read(move |tx| queue::read(tx, running, now))
    }

    /// UpdateGenerationQueue: applies one action and answers with the queue as it is then.
    /// `operation_id` makes a regenerate idempotent.
    pub fn queue_action(
        &self,
        operation_id: &str,
        action: QueueAction,
    ) -> AppResult<GenerationQueue> {
        let now = self.clock.now();
        let not_found = AppError::NotFound {
            entity: "generation",
        };
        let wrong_status = || AppError::from(ValidationError::new("requestId", "status"));
        match action {
            QueueAction::Pause => {
                self.db.write(move |tx| queue::set_paused(tx, true, now))?;
                self.interrupt(&[], STOP_PAUSE);
            }
            QueueAction::Resume => {
                self.db.write(move |tx| queue::set_paused(tx, false, now))?;
            }
            QueueAction::ClearFinished => {
                self.db.write(|tx| tx.archive_finished_llm_requests())?;
            }
            QueueAction::Cancel(id) => {
                self.interrupt(&[id], STOP_CANCEL);
                self.db.write(move |tx| {
                    let row = tx.llm_request(id)?.ok_or(not_found)?;
                    match row.status {
                        // The runner dismisses it once the call stops.
                        LlmRequestStatus::Sending => Ok(()),
                        LlmRequestStatus::Queued
                        | LlmRequestStatus::Failed
                        | LlmRequestStatus::Blocked => mark(
                            tx,
                            row,
                            LlmRequestStatus::Dismissed,
                            Some("CANCELLED".into()),
                            now,
                        ),
                        _ => Err(wrong_status()),
                    }
                })?;
            }
            QueueAction::Retry(id) => {
                self.ready_config()?;
                self.db.write(move |tx| {
                    let mut row = tx.llm_request(id)?.ok_or(not_found)?;
                    if !matches!(
                        row.status,
                        LlmRequestStatus::Failed
                            | LlmRequestStatus::Blocked
                            | LlmRequestStatus::Dismissed
                    ) {
                        return Err(wrong_status());
                    }
                    let quota = quota(tx, now)?;
                    if quota.used >= quota.limit {
                        return Err(AppError::QuotaExceeded {
                            resets_at: quota.resets_at.0,
                        });
                    }
                    row.status = LlmRequestStatus::Queued;
                    row.attempts = 0;
                    row.offline_retries = 0;
                    row.error_code = None;
                    row.next_attempt_at = None;
                    tx.update_llm_request(&row, now)?;
                    let position = tx.next_llm_queue_position()?;
                    tx.set_llm_queue_position(id, position)
                })?;
            }
            QueueAction::Regenerate(id) => {
                let row = self
                    .db
                    .read(move |tx| tx.llm_request(id))?
                    .ok_or(not_found)?;
                if row.status != LlmRequestStatus::Done {
                    return Err(wrong_status());
                }
                let (mode, target) = if row.prompt_kind == PromptKind::Extended.as_str() {
                    (GenerationMode::Extended, row.association_id)
                } else {
                    (GenerationMode::Basic, None)
                };
                self.enqueue(operation_id, row.note_id, 1, mode, target)?;
            }
            QueueAction::MoveUp(_)
            | QueueAction::MoveDown(_)
            | QueueAction::MoveTop(_)
            | QueueAction::MoveBottom(_) => {
                self.db.write(move |tx| {
                    let queued = tx.queued_llm_requests()?;
                    let ids: Vec<i64> = queued.iter().map(|row| row.id).collect();
                    let order = queue::reorder(&ids, action).ok_or_else(wrong_status)?;
                    let base = queued
                        .iter()
                        .map(|row| row.queue_position)
                        .min()
                        .unwrap_or(1);
                    for (index, id) in order.into_iter().enumerate() {
                        let position = base + index as i64;
                        let current = queued.iter().find(|row| row.id == id);
                        if current.is_some_and(|row| row.queue_position != position) {
                            tx.set_llm_queue_position(id, position)?;
                        }
                    }
                    Ok(())
                })?;
            }
        }
        self.changed();
        self.kick();
        self.queue()
    }

    /// One row: prepare, call, finish — repeated while the policy allows a retry.
    fn process(&self, cancel: &dyn Fn() -> AppResult<()>, id: i64) -> AppResult<bool> {
        loop {
            let now = self.clock.now();
            let rng = self.rng.clone();
            let prepared = self
                .db
                .write(move |tx| prepare(tx, rng.as_ref(), id, now))?;
            let (request, kind, provider, model, requires_key) = match prepared {
                Prepared::Skip => return Ok(false),
                Prepared::Finished(result) => {
                    self.changed();
                    return result;
                }
                Prepared::Send {
                    request,
                    kind,
                    provider,
                    model,
                    requires_key,
                } => (request, kind, provider, model, requires_key),
            };
            let key = self.key()?;
            if requires_key && key.is_none() {
                let at = self.clock.now();
                let error = AppError::PermissionDenied { reason: "apiKey" };
                let stored = stored_code(&error);
                self.db.write(move |tx| {
                    if let Some(mut row) = tx.llm_request(id)? {
                        row.status = LlmRequestStatus::Failed;
                        row.attempts = row.attempts.saturating_sub(1);
                        row.error_code = Some(stored);
                        tx.update_llm_request(&row, at)?;
                    }
                    Ok(())
                })?;
                self.changed();
                return Err(error);
            }

            let started_at = self.clock.now();
            let started = Instant::now();
            let cancelled = || cancel().is_err();
            let outcome = match self.client.generate(&request, key.as_ref(), &cancelled) {
                Ok(response) => match if kind.is_extended() {
                    prompt::parse_extended_answer(&response.text)
                } else {
                    prompt::parse_answer(&response.text)
                } {
                    Ok(text) => {
                        if moderation::check(&[&text]) == moderation::Verdict::Blocked {
                            CallOutcome::Blocked
                        } else {
                            CallOutcome::Answer {
                                text,
                                model: response.model,
                            }
                        }
                    }
                    Err(AnswerError::Declined) => CallOutcome::Blocked,
                    Err(AnswerError::Invalid) => CallOutcome::Invalid,
                },
                Err(LlmFailure::Refused) => CallOutcome::Blocked,
                Err(LlmFailure::Malformed) => CallOutcome::Invalid,
                Err(failure) => CallOutcome::Failure(failure),
            };
            let duration_ms = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
            tracing::info!(
                outcome = outcome.label(),
                duration_ms,
                "AI provider call finished"
            );
            // A cancelled wait is not a provider latency.
            if !matches!(outcome, CallOutcome::Failure(LlmFailure::Cancelled)) {
                self.telemetry.record(MetricEvent::Generated {
                    latency_ms: u32::try_from(duration_ms).unwrap_or(u32::MAX),
                    ok: matches!(outcome, CallOutcome::Answer { .. }),
                });
            }
            let call = LlmCall {
                request_id: Some(id),
                started_at,
                duration_ms,
                provider,
                model,
                outcome: outcome.label().to_owned(),
            };
            let now = self.clock.now();
            let delay = self.retry_delay;
            let rng = self.rng.clone();
            let finished = self
                .db
                .write(move |tx| finish(tx, rng.as_ref(), id, call, outcome, delay, now))?;
            match finished {
                Finished::Done => {
                    self.changed();
                    return Ok(true);
                }
                Finished::Retry(wait) => {
                    self.telemetry.record(MetricEvent::GenerationRetried);
                    self.wait(cancel, wait)?;
                }
                Finished::Stop(result) => {
                    self.changed();
                    return result;
                }
            }
        }
    }

    /// Sleeps in short steps so a cancel is noticed.
    fn wait(&self, cancel: &dyn Fn() -> AppResult<()>, total: Duration) -> AppResult<()> {
        let step = Duration::from_millis(100);
        let deadline = Instant::now() + total;
        while Instant::now() < deadline {
            cancel()?;
            std::thread::sleep(step.min(deadline - Instant::now()));
        }
        cancel()
    }

    fn changed(&self) {
        self.events
            .collection_changed(&[CollectionScope::Notes], self.clock.now());
    }
}

fn mark(
    tx: &mut dyn Repositories,
    mut row: LlmRequestRow,
    status: LlmRequestStatus,
    code: Option<String>,
    now: TimestampMs,
) -> AppResult<()> {
    row.status = status;
    row.error_code = code;
    row.next_attempt_at = None;
    tx.update_llm_request(&row, now)
}

fn attach(
    tx: &mut dyn Repositories,
    rng: &dyn Rng,
    mut row: LlmRequestRow,
    context: &NoteContext,
    text: String,
    model: String,
    now: TimestampMs,
) -> AppResult<()> {
    let association = tx.insert_association(
        &NewAssociation {
            guid: rng.guid(),
            note_id: row.note_id,
            text,
            provenance: AssociationProvenance::Generated,
            native_language: context.deck.native_language.code().to_owned(),
            target_language: context.deck.target_language.code().to_owned(),
            prompt_version: Some(row.prompt_version.clone()),
            model: Some(model),
            moderation: ModerationStatus::Passed,
            cache_key: Some(row.cache_key.clone()),
            extended: None,
        },
        now,
    )?;
    row.association_id = Some(association.id);
    row.status = LlmRequestStatus::Done;
    row.error_code = None;
    row.next_attempt_at = None;
    tx.update_llm_request(&row, now)
}

/// An extended answer becomes the `extended` text of the row's association.
fn attach_extended(
    tx: &mut dyn Repositories,
    mut row: LlmRequestRow,
    target: AssociationId,
    text: &str,
    now: TimestampMs,
) -> AppResult<()> {
    tx.update_association_extended(target, Some(text), now)?;
    row.association_id = Some(target);
    row.status = LlmRequestStatus::Done;
    row.error_code = None;
    row.next_attempt_at = None;
    tx.update_llm_request(&row, now)
}

/// Where an extended row writes to, once its association is known.
enum ExtendedTarget {
    Ready(AssociationId),
    /// The short row of a `both` request is still on its way.
    Waiting,
    /// The association (or the short row that should make it) is gone.
    Gone,
}

fn extended_target_of(tx: &mut dyn Repositories, row: &LlmRequestRow) -> AppResult<ExtendedTarget> {
    let target = match row.association_id {
        Some(id) => id,
        None => {
            let base = row
                .operation_id
                .strip_suffix(EXTENDED_OPERATION_SUFFIX)
                .unwrap_or(&row.operation_id);
            let sibling = tx
                .llm_requests_of_operation(base)?
                .into_iter()
                .find(|other| other.variant == row.variant);
            match sibling {
                Some(other) if other.status == LlmRequestStatus::Done => {
                    match other.association_id {
                        Some(id) => id,
                        None => return Ok(ExtendedTarget::Gone),
                    }
                }
                Some(other)
                    if matches!(
                        other.status,
                        LlmRequestStatus::Queued | LlmRequestStatus::Sending
                    ) =>
                {
                    return Ok(ExtendedTarget::Waiting);
                }
                _ => return Ok(ExtendedTarget::Gone),
            }
        }
    };
    let live = tx
        .associations(row.note_id)?
        .iter()
        .any(|association| association.id == target);
    Ok(if live {
        ExtendedTarget::Ready(target)
    } else {
        ExtendedTarget::Gone
    })
}

/// Step 1 of a row (see the module docs).
fn prepare(
    tx: &mut dyn Repositories,
    rng: &dyn Rng,
    id: i64,
    now: TimestampMs,
) -> AppResult<Prepared> {
    let Some(mut row) = tx.llm_request(id)? else {
        return Ok(Prepared::Skip);
    };
    if row.status != LlmRequestStatus::Queued {
        return Ok(Prepared::Skip);
    }
    let config = match provider_config(tx) {
        Ok(config) => config,
        Err(error) => {
            let status = if matches!(
                error,
                AppError::PermissionDenied {
                    reason: "aiConsent"
                }
            ) {
                LlmRequestStatus::Blocked
            } else {
                LlmRequestStatus::Failed
            };
            mark(tx, row, status, Some(stored_code(&error)), now)?;
            return Ok(Prepared::Finished(Err(error)));
        }
    };
    let context = match note_context(tx, row.note_id) {
        Ok(context) => context,
        Err(AppError::NotFound { .. } | AppError::Deleted { .. }) => {
            mark(
                tx,
                row,
                LlmRequestStatus::Dismissed,
                Some(CODE_STALE.into()),
                now,
            )?;
            return Ok(Prepared::Finished(Ok(false)));
        }
        Err(error) => return Err(error),
    };
    if context.source_hash() != row.source_hash
        || !context.deck.deck_type.capabilities().associations
    {
        // The note text changed while the request waited: the old prompt is not sent.
        mark(
            tx,
            row,
            LlmRequestStatus::Dismissed,
            Some(CODE_STALE.into()),
            now,
        )?;
        return Ok(Prepared::Finished(Ok(false)));
    }
    if moderation::check(&[&context.note.fields.front, &context.note.fields.back])
        == moderation::Verdict::Blocked
    {
        mark(
            tx,
            row,
            LlmRequestStatus::Blocked,
            Some("MODERATION_BLOCKED".into()),
            now,
        )?;
        return Ok(Prepared::Finished(Err(AppError::ModerationBlocked)));
    }
    let kind = context.kind_of(&row);
    let mut target = None;
    if kind.is_extended() {
        match extended_target_of(tx, &row)? {
            ExtendedTarget::Ready(id) => {
                row.association_id = Some(id);
                target = Some(id);
            }
            ExtendedTarget::Waiting => {
                row.next_attempt_at = Some(TimestampMs(now.0 + EXTENDED_WAIT_MS));
                tx.update_llm_request(&row, now)?;
                return Ok(Prepared::Skip);
            }
            ExtendedTarget::Gone => {
                mark(
                    tx,
                    row,
                    LlmRequestStatus::Dismissed,
                    Some(CODE_STALE.into()),
                    now,
                )?;
                return Ok(Prepared::Finished(Ok(false)));
            }
        }
    }
    if row.provider != config.provider || row.model != config.model {
        // The learner switched provider or model while the row waited: use the current one.
        let used: HashSet<String> = tx
            .used_cache_keys(row.note_id)?
            .into_iter()
            .filter(|key| *key != row.cache_key)
            .collect();
        let input = context.cache_input(&config, kind);
        row.cache_key = free_slots(&used, &input, 1)
            .pop()
            .unwrap_or_else(|| input.key(0));
        row.provider = config.provider.clone();
        row.model = config.model.clone();
        row.prompt_kind = kind.as_str().to_owned();
        row.prompt_version = kind.version().to_owned();
    }
    if let Some(cached) = tx.cached_association(&row.cache_key)? {
        match target {
            Some(target) => attach_extended(tx, row, target, &cached.text, now)?,
            None => attach(tx, rng, row, &context, cached.text, cached.model, now)?,
        }
        return Ok(Prepared::Finished(Ok(true)));
    }
    let quota = quota(tx, now)?;
    if quota.used >= quota.limit {
        mark(
            tx,
            row,
            LlmRequestStatus::Failed,
            Some("QUOTA_EXCEEDED".into()),
            now,
        )?;
        return Ok(Prepared::Finished(Err(AppError::QuotaExceeded {
            resets_at: quota.resets_at.0,
        })));
    }
    let request = context.request(&config, kind, row.variant);
    row.status = LlmRequestStatus::Sending;
    row.attempts += 1;
    row.next_attempt_at = None;
    let (provider, model) = (row.provider.clone(), row.model.clone());
    tx.update_llm_request(&row, now)?;
    Ok(Prepared::Send {
        request,
        kind,
        provider,
        model,
        requires_key: config.requires_key,
    })
}

/// Step 3 of a row (see the module docs).
fn finish(
    tx: &mut dyn Repositories,
    rng: &dyn Rng,
    id: i64,
    call: LlmCall,
    outcome: CallOutcome,
    retry_delay: Duration,
    now: TimestampMs,
) -> AppResult<Finished> {
    tx.insert_llm_call(&call)?;
    let Some(mut row) = tx.llm_request(id)? else {
        // The note was deleted (its rows cascade).
        return Ok(Finished::Stop(Ok(false)));
    };
    let sending = row.status == LlmRequestStatus::Sending;
    let retry_left = row.attempts < MAX_ATTEMPTS;
    let retry = |mut row: LlmRequestRow,
                 tx: &mut dyn Repositories,
                 code: &str,
                 wait: Duration|
     -> AppResult<Finished> {
        row.status = LlmRequestStatus::Queued;
        row.error_code = Some(code.to_owned());
        tx.update_llm_request(&row, now)?;
        Ok(Finished::Retry(wait))
    };
    match outcome {
        CallOutcome::Answer { text, model } => {
            // A valid answer is kept for reuse even when it is no longer attached here.
            tx.put_cached_association(
                &row.cache_key,
                &CachedAssociation {
                    text: text.clone(),
                    model: model.clone(),
                    prompt_version: row.prompt_version.clone(),
                },
                now,
            )?;
            if !sending {
                return Ok(Finished::Stop(Ok(false)));
            }
            match note_context(tx, row.note_id) {
                Ok(context)
                    if context.source_hash() == row.source_hash
                        && context.kind_of(&row).is_extended() =>
                {
                    match extended_target_of(tx, &row)? {
                        ExtendedTarget::Ready(target) => {
                            attach_extended(tx, row, target, &text, now)?;
                            Ok(Finished::Done)
                        }
                        ExtendedTarget::Waiting | ExtendedTarget::Gone => {
                            mark(
                                tx,
                                row,
                                LlmRequestStatus::Dismissed,
                                Some(CODE_STALE.into()),
                                now,
                            )?;
                            Ok(Finished::Stop(Ok(false)))
                        }
                    }
                }
                Ok(context) if context.source_hash() == row.source_hash => {
                    attach(tx, rng, row, &context, text, model, now)?;
                    Ok(Finished::Done)
                }
                Ok(_) | Err(AppError::NotFound { .. } | AppError::Deleted { .. }) => {
                    // Changed or deleted note: the answer is for a text that is gone.
                    mark(
                        tx,
                        row,
                        LlmRequestStatus::Dismissed,
                        Some(CODE_STALE.into()),
                        now,
                    )?;
                    Ok(Finished::Stop(Ok(false)))
                }
                Err(error) => Err(error),
            }
        }
        _ if !sending => Ok(Finished::Stop(Ok(false))),
        CallOutcome::Failure(LlmFailure::NotSent) => {
            // Never reached the provider: not an attempt; wait for the connection.
            row.attempts = row.attempts.saturating_sub(1);
            row.offline_retries += 1;
            if row.offline_retries >= MAX_OFFLINE_RETRIES {
                mark(
                    tx,
                    row,
                    LlmRequestStatus::Failed,
                    Some("NETWORK_UNAVAILABLE".into()),
                    now,
                )?;
                return Ok(Finished::Stop(Err(AppError::NetworkUnavailable)));
            }
            let exponent = row.offline_retries.saturating_sub(1).min(10);
            let backoff = (OFFLINE_BACKOFF_MS << exponent).min(OFFLINE_BACKOFF_MAX_MS);
            row.status = LlmRequestStatus::Queued;
            row.error_code = Some("NETWORK_UNAVAILABLE".into());
            row.next_attempt_at = Some(TimestampMs(now.0 + backoff));
            tx.update_llm_request(&row, now)?;
            Ok(Finished::Stop(Err(AppError::NetworkUnavailable)))
        }
        CallOutcome::Failure(LlmFailure::Cancelled) => {
            mark(
                tx,
                row,
                LlmRequestStatus::Dismissed,
                Some("CANCELLED".into()),
                now,
            )?;
            Ok(Finished::Stop(Err(AppError::Cancelled)))
        }
        CallOutcome::Failure(LlmFailure::Timeout) => {
            if retry_left {
                let wait = retry_delay * row.attempts;
                return retry(row, tx, "PROVIDER_TIMEOUT", wait);
            }
            mark(
                tx,
                row,
                LlmRequestStatus::Failed,
                Some("PROVIDER_TIMEOUT".into()),
                now,
            )?;
            Ok(Finished::Stop(Err(AppError::ProviderTimeout)))
        }
        CallOutcome::Failure(LlmFailure::Unavailable { status }) => {
            if retry_left {
                let wait = retry_delay * row.attempts;
                return retry(row, tx, "PROVIDER_ERROR", wait);
            }
            mark(
                tx,
                row,
                LlmRequestStatus::Failed,
                Some("PROVIDER_ERROR".into()),
                now,
            )?;
            Ok(Finished::Stop(Err(AppError::ProviderError {
                status: i64::from(status),
            })))
        }
        CallOutcome::Invalid => {
            if retry_left {
                return retry(row, tx, "INVALID_PROVIDER_OUTPUT", Duration::ZERO);
            }
            mark(
                tx,
                row,
                LlmRequestStatus::Failed,
                Some("INVALID_PROVIDER_OUTPUT".into()),
                now,
            )?;
            Ok(Finished::Stop(Err(AppError::InvalidProviderOutput)))
        }
        CallOutcome::Blocked => {
            if retry_left {
                return retry(row, tx, "MODERATION_BLOCKED", Duration::ZERO);
            }
            mark(
                tx,
                row,
                LlmRequestStatus::Blocked,
                Some("MODERATION_BLOCKED".into()),
                now,
            )?;
            Ok(Finished::Stop(Err(AppError::ModerationBlocked)))
        }
        CallOutcome::Failure(LlmFailure::Unauthorized) => {
            let error = AppError::PermissionDenied {
                reason: "apiKeyRejected",
            };
            mark(
                tx,
                row,
                LlmRequestStatus::Failed,
                Some(stored_code(&error)),
                now,
            )?;
            Ok(Finished::Stop(Err(error)))
        }
        CallOutcome::Failure(LlmFailure::Quota) => {
            mark(
                tx,
                row,
                LlmRequestStatus::Failed,
                Some("QUOTA_EXCEEDED".into()),
                now,
            )?;
            Ok(Finished::Stop(Err(AppError::QuotaExceeded {
                resets_at: 0,
            })))
        }
        CallOutcome::Failure(LlmFailure::Rejected { status }) => {
            mark(
                tx,
                row,
                LlmRequestStatus::Failed,
                Some("PROVIDER_ERROR".into()),
                now,
            )?;
            Ok(Finished::Stop(Err(AppError::ProviderError {
                status: i64::from(status),
            })))
        }
        CallOutcome::Failure(LlmFailure::Refused | LlmFailure::Malformed) => {
            unreachable!("mapped to Blocked and Invalid before finish")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholder_ids_round_trip_and_reject_other_ids() {
        assert_eq!(parse_placeholder_id("llm-42"), Some(42));
        for bad in ["42", "llm-", "llm--1", "llm-0", "llm-x", "LLM-4"] {
            assert_eq!(parse_placeholder_id(bad), None, "{bad}");
        }
        let generation = Generation {
            request_id: 7,
            note_id: NoteId(1),
            state: GenerationState::Pending,
            model: "m".into(),
            error: None,
            extended: false,
        };
        assert_eq!(generation.placeholder_id(), "llm-7");
    }

    #[test]
    fn stored_codes_round_trip_to_errors() {
        for error in [
            AppError::NetworkUnavailable,
            AppError::ProviderTimeout,
            AppError::InvalidProviderOutput,
            AppError::ModerationBlocked,
            AppError::PermissionDenied {
                reason: "apiKeyRejected",
            },
            AppError::PermissionDenied {
                reason: "aiConsent",
            },
        ] {
            assert_eq!(error_from_code(&stored_code(&error)), error);
        }
        assert_eq!(
            error_from_code(CODE_CONSENT),
            AppError::PermissionDenied {
                reason: "aiConsent"
            }
        );
        assert_eq!(error_from_code("PROVIDER_ERROR").code(), "PROVIDER_ERROR");
    }
}
