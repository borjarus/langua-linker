# AppApi contract v1.0

Frozen at the Phase 6 gate (2026-10-26). Since Phase 7, Rust is the DTO source for the DTOs in `crates/contracts` (generated into `frontend/src/generated/contracts.ts`); the rest of `types.ts` moves there as its commands become real. The frozen files below are what the Rust commands must answer.

- `frontend/src/api/types.ts` — DTOs, enums, `ERROR_CODES`, `API_VERSION`.
- `frontend/src/api/appApi.ts` — the `AppApi` interface (operations and their input/result types).
- `frontend/src/api/operations.ts` — operation catalogue: kind, Tauri command, errors, emitted events, permission, screens, backend phase. Completeness is a compile-time check (`satisfies Record<AppApiOperation, OperationSpec>`).
- `crates/contracts/src/lib.rs`, `src/dto.rs` — Rust `AppInfoDto`, `ErrorDto`, `ErrorCode` and the Phase 7 DTOs (jobs, events, about, diagnostics); `tests/generated_typescript.rs` fails when `frontend/src/generated/contracts.ts` differs from what they generate, and `types.ts` re-exports them (a compile-time check keeps `ERROR_CODES` equal to the Rust enum).
- `crates/contracts/v1/catalogue.json` — the frozen catalogue: per operation `kind`, `command`, `errors`, `emits`, `permission`, plus `errorCodes`. Screens and backend phases are planning data and stay out of it.
- `crates/contracts/v1/samples.json` — 70 recorded calls covering every callable operation (input, then output or `ErrorDto`) and one payload per event, recorded from the demo adapter on the `happy` collection.
- [integration-checklist.md](integration-checklist.md) — what each screen needs before its mock is replaced.

## Versioning (v1 and later)

`API_VERSION` is `MAJOR.MINOR`. The freeze is a versioning rule, not a ban on change.

- **Minor** (1.0 → 1.1): additive and safe for an older frontend — a new operation, a new optional input field, a new output field the UI does not need, a new event scope.
- **Major** (1.x → 2.0): anything an existing caller can trip over — removing or renaming an operation, field or command; changing a type or nullability; a new required input field; a new enum member in an output (exhaustive `switch` in the UI); a new error code an operation may return.
- A change edits `types.ts`/`operations.ts`, bumps `API_VERSION` on both sides (`types.ts`, `crates/contracts/src/lib.rs`), regenerates the frozen files with `UPDATE_CONTRACT=1 npx vitest run tests/contractV1.test.ts` (from `frontend/`) and adds a "Changes in vX.Y" section here. Without the regeneration `tests/contractV1.test.ts` fails with the bump instruction; without the bump the Rust tests fail on the version.

## Contract tests (dual adapter)

- `frontend/tests/contractV1.test.ts` — the catalogue equals the frozen one; a fresh recording from the mock has the same calls and payload shapes as `samples.json` (same keys, same kinds; `null` matches any kind); every sample follows the transport rules. **Adapter conformance:** the same samples are replayed against `MockAppApi` and against `TauriAppApi` over a stand-in backend that answers each Tauri command with its frozen payload and checks that the adapter sent exactly `{ input }`; events are delivered unchanged.
- `frontend/tests/adapterSwap.test.ts` — every screen renders through `TauriAppApi` (frozen payloads) with `demo = null` and the `release` profile: content appears, no demo banner, no prototype notice, no `INTERNAL` error. The components are not changed for the swap.
- `crates/contracts/tests/contract_v1.rs` — the Rust side reads the same files: version, error codes in Rust order, well-formed catalogue (snake_case unique commands, known kinds/events/permissions, jobs emit `job_progress`), a sample for every callable operation with its command, transport rules, error samples deserialize into `ErrorDto` with a declared code and serialize back byte-equal, the `getAppInfo` sample round-trips through `AppInfoDto`.
- `src-tauri/src/lib.rs` — every catalogue command is registered and granted; over IPC each answers with a payload or an `ErrorDto` (pending ones `NOT_IMPLEMENTED { operation }`); the real Phase 7 commands answer in the frozen shapes (`get_app_info`, `get_about_info`, `get_diagnostics_report`, `get_job_status`, `cancel_job`); the Phase 10 test runs onboarding → 20 ratings with an undo → restart over IPC.
- `crates/contracts/tests/contract_v1.rs` also round-trips the frozen outputs of the Phase 7 operations and both events through their Rust DTOs (`deny_unknown_fields`).

Phase 7 extends the Rust side per command: the DTO deserializes its frozen input and serializes an output of the frozen shape (see the checklist).

## Transport rules (enforced by `frontend/tests/contracts.test.ts`)

- Ids (`id`, `*Id`, `*Ids`) are strings; GUIDs are strings.
- Timestamps (`*At`) are UTC ISO-8601 with milliseconds; study days are `YYYY-MM-DD`.
- Payloads are JSON-safe: no `undefined`, `Date`, `bigint`, `NaN`.
- Every mutation and job takes an `operationId`; the backend returns the previous result for a repeated `operationId`.
- Versioned entities send `expectedVersion`; stale writes fail with `VERSION_CONFLICT`. Rating previews carry a `previewToken`; stale tokens fail with `PREVIEW_STALE`.
- Errors are `ErrorDto { code, messageKey, retryable, details }`; `messageKey` is `errors.<CODE>` and translated in the UI.
- Long-running work returns `JobDto`; `job_progress` events carry a monotonic `sequence`; `getJobStatus` is the durable truth.
- Tauri commands are snake_case and receive a single `input` argument.

## Phase 13 additions (no version bump)

- Rust became the DTO source for `GenerateAssociationInput` and `SetAiApiKeyInput` (shapes unchanged; the frozen samples round-trip in `contract_v1.rs`).
- Real in Rust ([ADR-18](../adr/ADR-18-llm-associations.md)): `generateAssociation` (job `llm`, 1–3 variants, idempotent by `operationId`) and `setAiApiKey` (returns `AiSettingsDto`; the key is written to the platform secret store and never returned; the settings version goes up). `getSettings.ai.quota` is the local daily call limit (`used`, `limit` 100, `resetsAt` next UTC midnight).
- Requested associations not attached yet appear in every `associations` list (study card, note content, note details, `setFavoriteAssociation`) after the stored ones, with `id` `llm-<n>`, `provenance: generated`, `text: ""`, the model and `status` `pending` / `offlineQueued` / `error` (with `error`) / `blocked`. `updateNoteContent` with `deleteAssociation` on such an id dismisses the request.
- `collection_changed`: `notes` when requests are queued and after each one finishes (attached, failed, blocked, offline, dismissed); `settings` after `setAiApiKey`.
- Error details: `PERMISSION_DENIED { reason }` `aiConsent`, `apiKey`, `apiKeyRejected`, `aiProvider`, `aiModel`, `aiEndpoint`, `secretStore`; `QUOTA_EXCEEDED { resetsAt }` in epoch milliseconds (the demo adapter sends an ISO string; no screen reads it); `PROVIDER_ERROR { status }`.
- Known deviation from checklist rule 3, fixed with the next minor version: `generateAssociation` can answer `VALIDATION_FAILED` (`variants` out of range, `noteId` of a deck type without associations), `NOT_FOUND` or `DELETED`; the job of an offline request fails with `NETWORK_UNAVAILABLE` while its row stays queued.

## Phase 16 additions (no version bump)

- Opt-in usage metrics outside `AppApi` ([ADR-13](../adr/ADR-13-telemetry-crash.md)), granted by the separate capability `metrics` in every variant: `report_startup { input: { coldStartMs } }` (0–600 000, counted once per process), `report_client_error { input: { kind: "error" | "unhandledRejection" } }` (no other field is accepted), `get_usage_metrics` → `{ enabled, installId, summary }`. Invalid input answers `VALIDATION_FAILED`. The backend records nothing while `telemetryOptIn` is false and deletes everything when it is turned off; nothing is sent over the network.
- Unchanged `AppApi`: `updateSettings { telemetryOptIn }` now also switches the metrics store.

## Phase 15 additions (no version bump)

- Real in Rust ([ADR-20](../adr/ADR-20-native-adapters.md)): `requestNotificationPermission` — the last pending command; every catalogue command now has a backend. `getSettings`, `updateSettings` and `requestNotificationPermission` read `notifications` from the OS on every call (Android/iOS: `granted`/`denied`/`prompt`; desktop: `unsupported`). `requestNotificationPermission` emits `collection_changed { settings }`; a refusal is the state `denied`, never an error.
- Platform adapters outside `AppApi`, granted by the separate capability `platform`: `speech_status { input: { lang } }` → `{ engine, voice, offline }`, `speak { input: { text, lang, rate } }`, `stop_speech`, `take_launch_url` → `string | null`. Invalid `lang`/`rate` answer `VALIDATION_FAILED`; a missing native engine answers `NOT_IMPLEMENTED` (the WebView engine is used instead).

## Phase 12 additions (no version bump)

- Rust became the DTO source for the statistics, settings, reset, backup and restore DTOs: `StatsInput`, `StatsDto` (with `ReviewDayDto`, `ForecastDayDto`, `ForecastAssumptionsDto`, `RatioDto`, `StabilityBucketDto`, `DifficultyStabilityPointDto`), `SettingsDto`, `SettingsPatch`, `UpdateSettingsInput`, `AiSettingsDto`, `AiProviderOptionDto`, `AiQuotaDto`, `BackupSettingsDto`, `ResetPreviewInput`, `ResetPreviewDto`, `ResetInput`, `BackupDto`, `BackupInput`, `ShareFileInput`, `ShareTarget`, `ShareResultDto`, `ValidateRestoreInput`, `RestoreSource`, `RestorePreviewDto`, `RestoreInput` and the enums `StatsRange`, `UiLanguage`, `ThemePreference`, `PermissionState`, `ConsentState`, `BackupLocation`, `BackupKind`, `ResetScope`. Shapes unchanged: every frozen sample of these operations round-trips (`contract_v1.rs`). Inline object types became named structs with the same JSON: `CardStatesDto` (`Record<CardState | 'Suspended', number>`), `MaturityDto`, `TrueRetentionDto`, `CollectionCountsDto`. `SettingsPatch.reminderTime`, `aiModel` and `aiEndpoint` tell a missing field from `null`. `STATS_RANGES` stays a runtime list with a compile-time equality check.
- Real in Rust ([ADR-17](../adr/ADR-17-statistics-settings-backup.md)): `getStats`, `getSettings`, `updateSettings`, `previewReset`, `resetCollection`, `listBackups`, `createBackup`, `validateRestore`, `restoreBackup`, `shareFile` (backups: a copy through the system save dialog; exports answer `NOT_FOUND` until Phase 14) and `pickFile` for `restore` and, on desktop, `backupFolder` (mobile: `PERMISSION_DENIED { reason: "externalFolder" }`). `getSettings.notifications` was `unsupported` until Phase 15; `ai.quota` is `null` until Phase 13.
- `collection_changed`: `updateSettings` → `settings` (zone or cutoff also `decks`, `cards`, `stats`); a finished backup → `backups`; restore and reset → every scope.
- Error details: `BACKUP_CORRUPT { reason }` (`format`, `manifest`, `size`, `checksum`, `integrity`, `database`, `schema`); `UNSUPPORTED_FORMAT { format }` also `sqlite`, `zip`, `newerBackup`, `media`; `PERMISSION_DENIED { reason }` `backupFolder`, `backupStorage`, `externalFolder`, `fileRead`, `fileWrite`; reset confirmation `VALIDATION_FAILED { field: "confirmation", reason: "mismatch" }` or `{ field: "safetyBackupId", reason: "unverified" }`.
- Known deviation from checklist rule 3, fixed with the next minor version: `updateSettings` can answer `NOT_FOUND` (unknown folder token); `listBackups`, `createBackup` and `restoreBackup` can answer `DB_BUSY`, `PERMISSION_DENIED` or `STORAGE_FULL` as listed above; `resetCollection` can answer `STORAGE_FULL`; `shareFile` can answer `STORAGE_FULL`.

## Phase 10 additions (no version bump)

- Rust became the DTO source for the study, word-sheet and card-action DTOs: `StudyCardDto`, `StudySessionDto`, `StartStudyInput`, `UpdateStudySessionInput`, `PreviewInput`, `IntervalPreviewDto`, `RatingPreviewDto`, `RateCardInput`, `ReviewedCardDto`, `ReviewResultDto`, `UndoInput`, `CardActionInput`, `CardActionResultDto`, `SessionCardDto`, `NextDeckDto`, `SessionSummaryDto`, `NoteContentDto`, `AssociationDto`, `GrammarTipDto`, `WordLinkDto`, `WordCandidateDto`, `SetFavoriteAssociationInput`, `ResolveWordLinkInput` and the enums `Rating`, `CardState`, `QueueState`, `CardFlag`, `CardDirection`, `AssociationProvenance`, `AssociationStatus`, `WordLinkResolution`, `StudySessionStatus`, `StudySessionAction`, `CardActionKind`. Shapes unchanged: every frozen sample of the eleven operations round-trips through them (`contract_v1.rs`). `Record<Rating, …>` is generated as an object with `Again`/`Hard`/`Good`/`Easy`; `RATINGS` and `CARD_FLAGS` stay runtime lists with a compile-time equality check.
- Real in Rust ([ADR-16](../adr/ADR-16-learning-flow.md)): `startStudy`, `resumeStudy` (opens a session by id; a paused one stays paused), `updateStudySession`, `getRatingPreview`, `rateCard`, `undoReview`, `applyCardAction`, `getSessionSummary`, `getNoteContent`, `setFavoriteAssociation`, `resolveWordLink`. `getDashboard` now returns the scheduler's limit-aware counts, the open session as `resumable` and a streak in the collection calendar.
- `collection_changed` after a committed rating/undo (`cards`, `stats`; undo also `notes`), card action (`cards`, `decks`; a delete also `notes`, `stats`), favorite or link choice (`notes`), and ending a session (`stats`).
- Known deviation from checklist rule 3, fixed with the next minor version: `startStudy`, `getRatingPreview` and `rateCard` can answer `VALIDATION_FAILED` (paused or finished session, card outside the session, card not studyable) or `DELETED`; `setFavoriteAssociation` and `resolveWordLink` can answer `DELETED` for a deleted note.

## Changes in v1.17 (Russian, deck study order, 2026-12-14)

- Minor (additive), with the documented deviation of v1.13: `TargetLanguage` and `NativeLanguage` gain `ru`, `UiLanguage` gains `de`, `es` and `ru` (new members of output enums, accepted because frontend and backend ship as one app). Speech asks the native engine for `ru` voices too.
- Content (no DTO change): a deck manifest may carry `studyOrder` (`preset` | `sequential`; absent = `preset`) and `studyFirst` (bool, absent = false). A `sequential` deck introduces its new cards in the order of its notes file, whatever the preset's new-card order (Random included). A `studyFirst` deck opens every session: its due learning cards, then its reviews, then its new cards come before any other card; a session over a studied deck also takes the `studyFirst` decks of the same language pair (native + target) that lie outside it, each as a root with its own daily limits. "All decks" sessions take them anyway. Both flags are set again from the manifest at each install or import and are written by deck export.
- Schema v12: `decks.sequential` and `decks.study_first` (0/1, default 0).

## Changes in v1.16 (AI generation queue, 2026-12-10)

- Minor (additive). New query `getGenerationQueue` (`get_generation_queue`, no input → `GenerationQueueDto { paused, running, items, callsToday, dailyLimit }`) and mutation `updateGenerationQueue` (`update_generation_queue`, `UpdateGenerationQueueInput { operationId, action, requestId }` → `GenerationQueueDto`).
- `GenerationQueueItemDto { requestId, noteId, front, deckName, cardId, extended, status, error, attempts, model, createdAt, updatedAt }`; `status` is `running` | `waiting` | `offlineQueued` | `failed` | `blocked` | `done` | `cancelled`. Items come running first, then waiting in run order, then failed/blocked and finished ones newest first (at most 100 finished; `clearFinished` hides them). `requestId` is the outbox row id (the `llm-<id>` of a placeholder without the prefix). `cardId` is the note's first card that is not deleted (lowest template ordinal), which the screen opens; `null` when the note or its cards are gone.
- `GenerationQueueAction`: `pause` (the running request is interrupted and waits again; the interrupted call is not counted as an attempt), `resume`, `cancel` (waiting, running, failed or blocked → `cancelled`), `retry` (failed, blocked or cancelled → waiting at the end; needs consent, provider and key like `generateAssociation`; `QUOTA_EXCEEDED` at the daily limit), `regenerate` (done → a new request for the same note and kind; an extended one writes to the same association), `moveUp`, `moveDown`, `moveTop`, `moveBottom` (waiting only), `clearFinished`. Every action but `pause`, `resume` and `clearFinished` needs `requestId` (`VALIDATION_FAILED { field: "requestId", reason: "required" }`); an action that does not fit the request's status answers `VALIDATION_FAILED { field: "requestId", reason: "status" }`; an unknown id `NOT_FOUND { entity: "generation" }`. Emits `collection_changed` `notes`.
- Behaviour of `generateAssociation` (unchanged shape): requests of all jobs run one at a time on one queue runner, in queue order; a job only tracks its rows and finishes when each is done, failed, blocked, dismissed or waiting for the network, as before. The pause switch is stored (`settings` key `aiQueuePaused`) and survives a restart. The runner emits `collection_changed` `notes` when a request starts.
- Schema v11: `llm_requests.queue_position` (run order, new rows at the end, existing rows keep their id order) and `archived` (hidden from the queue screen; finished rows of older versions start archived).

## Changes in v1.15 (Extended associations from the AI provider, 2026-12-09)

- Minor (additive). `GenerateAssociationInput` gains optional `mode: AssociationMode` (`basic` | `extended` | `both`; missing = `basic`, as before). `extended` queues one long Markdown text (prompt `association-extended-compact-v1`: four sections — sound or key words, story, sentences, grammar — 700–1 500 characters, sized for the on-device model) for the note's favorite association, else its first; it becomes that association's `extended` text, never a new association, and `variants` is ignored. `both` queues the short association and then its extended text per variant. A note without an association answers `VALIDATION_FAILED { field: "mode", reason: "noAssociation" }` for `extended` (now declared for `generateAssociation`, as is the existing `variants` range check).
- `AssociationDto` gains optional `extendedRequest: true` on a placeholder whose answer becomes an `extended` text. Such a placeholder can fail or be dismissed like any other; the short association it follows stays.
- The job's `progress.total` counts the short and the extended requests. An extended request costs one call of the daily limit; on the device it takes a few minutes.
- A bundle update no longer clears an `extended` text the bundle does not ship (one the learner generated stays); a bundled `extended` text still replaces it.
- Outbox: extended rows have prompt kind `extended` and the operation id `<operationId>#extended`; no migration.

## Changes in v1.14 (Deleting presets, free-day backlog, 2026-12-08)

- Minor (additive). New mutation `deletePreset` (`delete_preset`, `DeletePresetInput { operationId, presetId, expectedVersion }` → `DeletePresetResultDto { movedDecks }`). It soft-deletes a preset the user made; decks using it move to the collection's default preset (the built-in one when the deleted preset was the default). Errors: `NOT_FOUND`, `VERSION_CONFLICT`, `VALIDATION_FAILED { field: "presetId", reason: "builtIn" }`. Emits `collection_changed` `decks`, `cards`. Duplicating a preset stays `savePreset` with `presetId: null`.
- Behaviour of study-free days (v1.11): changing them moves reviews already scheduled for a free day to the nearest study day (the same 1–3-day rule as new intervals). On a free day, every review and day-learning card due by its end, overdue ones included, moves to the next study days (spread over up to three of them, most overdue first) before counts or a queue are read, so the day after a free day starts without the free day's backlog piled on it. A change of free days now also emits `cards`.

## Changes in v1.13 (Native languages, deck limits and weights, 2026-12-07)

- Minor (additive), with one documented deviation: `NativeLanguage` gains `en`, `de`, `es` and `TargetLanguage` gains `pl` — new members of output enums, accepted because frontend and backend ship as one app (as in v1.3 and v1.5).
- `SettingsPatch` gains optional `nativeLanguage`; `SettingsDto.nativeLanguage` is the stored choice (else the onboarding answer, else `pl`). New decks, CSV imports and the deck catalogue follow it; existing decks keep theirs. `completeOnboarding` accepts every native language and refuses a target language equal to it (`VALIDATION_FAILED { field: "targetLanguages", reason: "native" }`).
- `BundledDeckDto` gains `nativeLanguage` (a 1.12 payload without it deserializes as `pl`); onboarding offers the decks of the chosen native language.
- `DeckSummaryDto` gains `dailyLimit: number | null` (most cards — new and review together — a day from the deck and its subdecks, on top of the preset limits) and `weight: number` (1–10, the deck's share of the cards in a session over its parent; default 5). `DeckPatchDto` gains optional `dailyLimit` (`null` removes it) and `weight`. Out of range: `VALIDATION_FAILED { field: "dailyLimit" | "weight" }`.
- Decks nest at most 3 levels deep (was 8): `createDeck` / `updateDeck` answer `VALIDATION_FAILED { field: "parentId", reason: "tooDeep" }` when the deck with its own subdecks would end up deeper; trees made by older versions stay until moved. CSV deck paths take at most 3 levels.
- Storage: migration 0010 adds `decks.daily_limit` (NULL) and `decks.weight` (5).
- Content: deck manifests may declare `nativeLanguage` `en`/`de`/`es` and `targetLanguage` `pl` (never the same), and texts may carry `pl` translations besides `en`.

## Changes in v1.12 (Deck archives, 2026-12-01)

- Minor (additive), [ADR-14](../adr/ADR-14-bundled-content.md) §22–24. `previewDeckImport` also reads a deck archive: an unencrypted 7-Zip file with a `MANIFEST` (the flat directory tree of the archive) and one or more decks of the content format (`<stem>.json` manifest + `<stem>.ndjson` notes). `DeckImportPreviewDto` gains `decks: DeckImportDeckDto[]` (`deckGuid`, `name`, `targetLanguage`, `contentKind`, `noteType`, `level`, `notes`, `cards`, `newNotes`, `existingNotes`, `existingDeckId`), every deck of the file in import order; for an archive the other fields describe its first deck and their counts are totals. A 1.11 payload without it deserializes as `[]`. `commitDeckImport` imports all decks of an archive in one transaction; `JobResultDto.import.deckId` is the first deck.
- New error details: `UNSUPPORTED_FORMAT { format: "encrypted7z" }` (a password-protected archive), `VALIDATION_FAILED { field: "file", reason: "unreadable" }` (a damaged archive or one larger than 256 MiB unpacked), `VALIDATION_FAILED { field: "content", reason }` with the archive codes `set.manifest`, `set.fileName`, `set.unexpectedFile`, `set.empty` besides the content-rule codes.
- `ExportFormat` gains `deck` — a new member in an input enum. `exportDeck` with `format: "deck"` writes a deck archive (`.7z`) in the layout the import reads: content only (notes, tags, associations, tips, word links, chapters), manifests with `source: "import"`, a sentence deck together with the word decks its links point to. `losses` codes `progress`, `wordLinks`, `duplicateNotes`, `noteTypes`. The job can fail with `VALIDATION_FAILED { field: "content", reason }` when the deck breaks a content rule the import would refuse (now declared for `exportDeck`).
- Content format: a manifest with `source: "import"` may leave `level` and `description` empty and, inside a deck archive, depend on a word deck of the same archive (a single-file package still may not: `package.dependency`).

## Changes in v1.11 (Study-free days, deleting backups, 2026-11-22)

- Minor (additive). New mutation `deleteBackup` (`delete_backup`, `permission: file`, `DeleteBackupInput { operationId, backupId }` → `BackupDto[]`, the backups that remain, newest first). It removes the backup file from the app folder or the external folder and emits `collection_changed { backups }`. Errors: `NOT_FOUND` (unknown id), `PERMISSION_DENIED { reason: "backupFolder" }` (the file cannot be removed).
- `SettingsDto` gains `freeWeekdays: number[]` (study-free ISO weekdays, 1 = Monday … 7 = Sunday) and `freeDates: string[]` (single `YYYY-MM-DD` dates), both ascending; `SettingsPatch` gains optional `freeWeekdays` and `freeDates`, each replacing the whole list. Errors `VALIDATION_FAILED { field: "freeWeekdays", reason: "range" }`, `{ field: "freeDates", reason: "format" | "tooMany" }` (at most 400 dates). A change emits `collection_changed` `settings`, `decks`, `stats`. Older payloads deserialize with `[]`.
- `DashboardDto` gains `freeToday: boolean`. Older payloads deserialize with `false`.
- Behaviour: a review interval of whole days that ends on a free day moves to the nearest day that is not free, at most 3 days away, earlier first, never to today and never above the preset's maximum interval (`getRatingPreview` shows the moved interval; its token covers the free days). Reminders skip free days. Streaks (`getDashboard`, `getStats`) skip free days without a rating (up to 62 in a row). With all seven weekdays free, nothing is moved.
- `getDashboard.decks` lists decks in study first, then reference-only decks, each group by name.

## Changes in v1.10 (On-device association model, 2026-11-20)

- Minor (additive), [ADR-23](../adr/ADR-23-on-device-associations.md). `AiProviderOptionDto.onDevice` marks the provider `onDevice` (no key; `models` are the ids of `localModels`). `AiSettingsDto.localModels: LocalModelDto[]` with `id`, `name`, `bytes`, `state` (`notDownloaded` | `downloading` | `ready` | `failed`), `downloadedBytes` and `error` (`network`, `http`, `refused`, `size`, `checksum`, `storage`). Older payloads deserialize with `false` and `[]`.
- New mutations `downloadAiModel` and `deleteAiModel` (`AiModelInput { operationId, modelId }` → `AiSettingsDto`). The download runs in the background; progress and the end are `collection_changed { settings }` (at most every 750 ms). A repeated start of a running or finished download changes nothing. Errors: `VALIDATION_FAILED { field: "modelId" }`, `PERMISSION_DENIED { reason: "aiProvider" }` when the build offers no on-device provider.
- `generateAssociation` with the on-device provider answers `PERMISSION_DENIED { reason: "localModel" }` until the model is downloaded and verified.
- The provider and `localModels` appear only when the build has an engine and the catalog lists a model; until the first release (ADR-23 steps 4–5) the Rust backend lists neither. The demo adapter offers both, so the screen can be tried.

## Changes in v1.9 (Card deck, more word links, grammar translations, 2026-11-20)

- Minor (additive). New mutation `addWordLink { operationId, sentenceNoteId, startIndex, endIndex, surface, wordNoteId }` → `WordLinkDto[]` (every link of the sentence; stored links get new ids). It links one more phrase of a sentence's front to a word note from the study word sheet; the range is UTF-16 over the NFC front (plan §14.1). Errors: `VALIDATION_FAILED` (`wordLinks` `range` for a bad or overlapping range, `sameNote`, `wordNotFound`, `notSupported` for a note that is not a sentence or a deck without word links), `NOT_FOUND`, `DELETED`. Emits `collection_changed { notes }`. The note's links become the learner's (`wordLinks` content override), so a content update no longer replaces them.
- `StudyCardDto` gains `deckName` (the card's own deck) and `noteTypeKind` (only sentences offer unlinked words for linking). Older payloads deserialize with `""` and `Basic`.
- `GrammarTipDto` and `GrammarEntryDto` gain `translations`, `GrammarSectionDto` gains `titleTranslations`: `{ "en": "…" }` from the bundled content (schema v9, content format `translations` on tips and sections). The UI shows the one of its language, else the text. Editing a tip drops its translations. Older payloads deserialize with `{}`.

## Changes in v1.8 (Default deck for new words, 2026-11-19)

- Minor (additive). `EditorDeckOptionDto` gains `wordCount: number` — the deck's live word notes (non-sentence note types, counted in the deck of their first live card, as `searchWords` sees them). The word sheet adds a new word to the deck of the sentence's language with the most words instead of the first deck without word links: bundled word decks are Linguistic decks, so that rule fell back to the sentence deck. A 1.7 payload without the field deserializes as `0` (Rust `#[serde(default)]`).

## Changes in v1.7 (Reference decks, 2026-11-19)

- Minor (additive). `DeckSummaryDto` gains `inStudy: boolean`; `false` marks a reference deck that no session (of the deck, a parent or all decks) takes cards from and that adds nothing to due counts, so its `counts` are zero. Its subdecks keep their own flag. Chosen-card sessions (`startStudy` with `cardIds`) are not affected. A 1.6 payload without the field deserializes as `true` (Rust `#[serde(default)]`).
- `DeckPatchDto` gains optional `inStudy: boolean` for `updateDeck`.
- Storage: migration 0008 adds `decks.in_study` (`1` for every existing deck).

## Changes in v1.6 (Grammar screen, 2026-11-19)

- Minor (additive). New operation `getGrammar` (query, `get_grammar`, `permission: none`, `GetGrammarInput { deckId: string | null }` → `GrammarDto`): `decks` (`GrammarDeckSummaryDto`: `deckId`, `name`, `targetLanguage`, `level`, `tipCount`, `sectionCount` — chapters holding at least one tip) lists the live decks whose type shows grammar tips and that have tips, by name; `deck` (`GrammarDeckDto`: `deckId`, `name`, `targetLanguage`, `level`, `sections`) is the requested deck or the first listed one, `null` when no deck has tips. `sections` (`GrammarSectionDto`: `tag`, `title`, `entries`) follow the deck's chapter order and leave out empty chapters; tips outside every chapter close the list in a section with `tag` and `title` `null`. `GrammarEntryDto`: `tipId`, `text`, `noteId`, `cardId` (first live card of the note, for `/card/:id`), the note's `front` and `back`. Errors `NOT_FOUND` (a `deckId` that is unknown, deleted or has no tips), `DB_BUSY`.
- `DeckSummaryDto` gains `level: string | null` — the CEFR level of the content the deck came from (`A1`, or a range `A1-A2`); `null` for decks made in the app. A 1.5 payload without it still deserializes (Rust `#[serde(default)]`).
- Screen `grammar` (route `/grammar?deck=`), a main navigation tab; the deck screen links to it for decks whose type shows grammar tips.

## Changes in v1.5 (Phase 18, FSRS optimizer, 2026-11-18)

- Minor (additive). New operations, all `permission: none`:
  - `getOptimizer` (query, `get_optimizer`, `{ presetId }` → `OptimizerDto`): the preset (`presetName`, `presetVersion`, `desiredRetention`, `currentWeights`, `defaultWeights`), the usable history `dataset` (`OptimizerDatasetDto`: `reviews`, `cards`, `usable`, `excludedUndone`, `excludedManual`, `excludedIncomplete`), `minimumReviews` (200, below it the start is refused) and `recommendedReviews` (1000, a UX heuristic: below it results carry `fewReviews`), `runningJobId` of a run in progress and `runs` (`OptimizerRunDto`, newest first). Errors `NOT_FOUND`, `DB_BUSY`.
  - `startOptimizer` (job, `start_optimizer`, `{ operationId, presetId }` → `JobDto` kind `optimize`, emits `job_progress`; cancellable with `cancelJob`). Result `JobResultDto` `{ type: "optimize", runId }`. A start while a run of the same preset is in progress returns that job. Errors `VALIDATION_FAILED { field: "presetId", reason: "notEnoughReviews" }`, `NOT_FOUND`, `DB_BUSY`, `CANCELLED`.
  - `applyOptimizerRun` / `revertOptimizerRun` (mutations, `apply_optimizer_run` / `revert_optimizer_run`, `OptimizerRunActionInput { operationId, runId, expectedVersion }` with the preset version → `PresetDto`, emit `collection_changed` `decks`, `cards`). Apply sets the preset weights to `weightsProposed` (run `proposed` → `applied`); revert restores `weightsBefore` (`applied` → `reverted`). Errors: `VERSION_CONFLICT` (preset version), `VALIDATION_FAILED { field: "runId", reason: "status" }` (run not in the needed status) or `reason: "stale"` (the preset weights are no longer the ones the run started from / proposed), `NOT_FOUND`, `DB_BUSY`.
- `OptimizerRunDto`: `runId`, `status` (`proposed` | `applied` | `reverted`), `createdAt`, `appliedAt`, `revertedAt`, provenance (`optimizerVersion`, `fsrsVersion`, `dataset`), `trainingReviews` / `validationReviews` (whole cards held out, no card on both sides), `weightsBefore`, `weightsProposed`, `current` and `proposed` (`OptimizerMetricsDto`: held-out `logLoss` and `rmse`, workload preview `dailyReviews` and `medianIntervalDays`), `recommended`, `fewReviews`, and the derived `canApply` / `canRevert`.
- Only the preset weights change: no card is rescheduled, due dates stay, the new weights apply from the next answer; review history stays on the device.
- `JobKind` gains `optimize` — a new member in an output enum, accepted as a documented deviation because frontend and backend ship as one app (as in v1.3). `JobResultDto` gains `optimize { runId }`.
- Screen `optimizer` (route `/preset/:id/optimizer`), reached from the deck screen and the preset editor's advanced section.

## Changes in v1.4 (extended associations, 2026-11-18)

- Minor (additive): `AssociationDto` gains optional `extended` — the long Markdown version of a bundled association (headings, paragraphs, `-` lists, `>` quotes, `---` rules, inline bold/italic). The UI renders it as text nodes, collapsed by default. Absent for generated and manual associations and for LLM placeholders; a 1.3 payload without it still deserializes.

## Changes in v1.3 (Phase 14a, CSV and Anki export)

- Minor (additive), [ADR-19](../adr/ADR-19-csv-anki-interop.md). Rust became the DTO source for `ImportInput`, `ImportPreviewDto`, `CommitImportInput`, `ExportDeckInput` and the enums `CsvDelimiter`, `DuplicatePolicy`, `CsvColumnTarget`; new `CsvEncoding`, `ExportFormat`, `ExportLossDto`.
- `ImportInput` gains optional `encoding` (`UTF-8` | `UTF-16LE` | `UTF-16BE` | `windows-1252`; omitted = detect) and `formulaGuard` (strip the guard `'`). `ImportPreviewDto` gains `newDecks` (decks the import creates). `CsvColumnTarget` gains `guid`, `deck`, `noteType`, `due`, `interval`, `reps`, `lapses`, `position` — a new member in an output enum, accepted as a documented deviation because frontend and backend ship as one app.
- `ExportDeckInput.format` accepts `apkg` (Anki package, schema 11); optional `formulaGuard` for CSV (omitted = raw). `JobResultDto.export` gains optional `format` and `losses: ExportLossDto[]` (`code`, `count`); a 1.2 result without them still deserializes.
- Real in Rust: `previewImport`, `commitImport` (job `import`), `exportDeck` (job `export`), and `shareFile` for `{ kind: "export", jobId }` (save dialog). Errors stay within the catalogue: a deleted deck in `exportDeck` is `NOT_FOUND`; `previewImport` answers `VALIDATION_FAILED { field: "file" | "mapping" | "targetDeckId", reason }` for unreadable files and mappings.
- Transfer screen: encoding picker, formula-guard options, new mapping targets, new decks line; export format choice (CSV / `.apkg`) and the list of what the file leaves out.

## Changes in v1.2 (Phase 8, Anki converter)

- Minor (additive): new operations `previewDeckImport` (query, `preview_deck_import`, input `{ fileToken }` → `DeckImportPreviewDto`) and `commitDeckImport` (job, `commit_deck_import`, input `{ operationId, previewToken }` → `JobDto` kind `import`, result `JobResultDto::Import`). Errors: `UNSUPPORTED_FORMAT` (`format: "apkg"` for an unconverted Anki file), `VALIDATION_FAILED` (`field: "content"`, `reason`: lint code), `NOT_FOUND` (file token), `DELETED`, `PREVIEW_STALE`, `STORAGE_FULL`, `DB_BUSY`.
- Rust became the DTO source for `FilePurpose`, `PickFileInput`, `FileHandleDto` and `NoteTypeKind` (shapes unchanged). `pickFile` is real for `purpose: "import"` (Phase 8); restore and backup folders became real in Phase 12.
- Transfer screen: a Deck package panel above the CSV import; the CSV panel's APKG notice points to the converter.

## Changes in v1.1 (Phase 8)

- Minor (additive): `JobResultDto` `prepareContent` gains `created`, `updated`, `unchanged`, `kept`, `archived` and `warnings: ContentWarningDto[]` (`code` `overrideConflict` | `deckDeleted`, `deckGuid`, `noteGuid`, `field`). A 1.0 result with only `deckIds` still deserializes (Rust `#[serde(default)]`).
- Rust became the DTO source for `OnboardingStateDto`, `CompleteOnboardingInput`, `BundledDeckDto`, `AttributionDto`, `DashboardDto` (with `DeckSummaryDto`, `DeckCountsDto`, `DeckCapabilitiesDto`, `ResumableSessionDto`) and the enums `NativeLanguage`, `TargetLanguage`, `DeckType`, `ContentState`, `OnboardingStep`, `AttributionScope`; their TypeScript is generated, shapes unchanged. `DECK_TYPES` and `ONBOARDING_STEPS` stay runtime lists with a compile-time equality check against the generated unions.
- Real in Rust: `getOnboardingState`, `completeOnboarding` (job `prepareContent`), `getAttributions`, `getDashboard` (counts from stored card state; `resumable` stays `null` and the study day uses the collection cutoff in UTC until Phases 9–10). Invalid bundled content fails the job with `VALIDATION_FAILED { field: "content", reason: <lint code> }`.
- `AboutDto.schemaVersion` is 2 (migration `0002_bundled_content`); `contentVersion` is the newest installed bundled version (`YYYY.MM.DD`).

## Phase 7 additions (no version bump)

- Rust became the DTO source for `ErrorCode`, `ErrorDto`, `AppInfoDto`, jobs (`JobDto`, `JobEventDto`, `JobResultDto`, `ImportCountsDto`, `ImportRowErrorDto`), `CollectionChangedEventDto`, `AboutDto` and the diagnostics DTOs; their TypeScript is generated, shapes unchanged.
- The backend redaction marker is `[redacted]` (as in the demo), both when logs are written and when `getDiagnosticsReport` re-redacts them.
- `AboutDto.schemaVersion` is `null` only when the database could not be opened; `contentVersion` is `none` until bundled content is installed (Phase 8).
- Job ids are decimal strings of the `jobs` row id.

## Changes in v1.0 (Phase 6)

- Later addition without a version bump (decided 2026-10-30): `NoteTypeKind` gains `SentenceAndReversed` — a sentence note with two cards (`ordinal` 0 forward, 1 reverse) whose words link like a `Sentence`. `EditorDataDto.noteTypes` lists it; `samples.json` is regenerated with it (no other sample changed).

- No operation, DTO or error code changed; v1.0 freezes the v0.5 surface (catalogue and samples above).
- Prototype notices (`Screen` `prototype` / `notice`) render only with demo services (`AppServices.demo !== null`); with the production adapter the same screens show none. The unused `phase` placeholder of `Screen` and `common.phasePlaceholder` are removed. Two strings that described the mock outside a notice are neutral now (`about.noDatabase`, `deck.preset.weightsHint`).
- Demo controls gain `failNextSave(code)` — the next mutation of any kind fails once; the demo banner has "Fail the next save" so a reviewer can reach save-error and retry flows.

## Changes in v0.5 (Phase 5)

- Jobs: `JobDto.result: JobResultDto | null` — the outcome of a finished job (`import` counts and row errors, `export` file name, `backup` id, `restore` safety-copy id, `reset`, `prepareContent` deck ids), read with `getJobStatus`; events never carry it. A failed restore keeps its `result`, so the UI can offer the safety copy. New `JobKind` `reset`.
- Statistics: `getStats({ deckId, range })` returns every study day of the range (`reviewsByDay`, zeros included), a 30-day `forecast` with `stored` (due dates as stored; day 0 holds overdue cards) and `projected` (with the deck's reviews/day limit, backlog carried forward) plus `forecastAssumptions`, `overdue`, `maturity` (young/mature at `matureThresholdDays` = 21), `stability` buckets, `difficultyStability` points, `longestStreakDays`, `generatedAt`. `trueRetention` is `null` below 10 reviews — never 0%. Unknown deck → `NOT_FOUND`.
- Settings: `SettingsDto` gains `defaultTargetLanguage`, `defaultPresetId`, `ttsRate` (0.5–1.5), `ai.providers` (`AiProviderOptionDto`: models, key requirement, custom HTTPS endpoint) and `ai.quota`, and `backup` (`automatic`, `retention` 1–50, `target` app/external, `externalFolder` display name). `SettingsPatch` gains `aiProvider`/`aiModel`/`aiEndpoint` (HTTPS only) and `backupAutomatic`/`backupRetention`/`backupTarget`/`backupFolderToken` (from `pickFile({ purpose: 'backupFolder' })`). A provider change drops the stored key.
- `setAiApiKey({ operationId, apiKey | null })` → `AiSettingsDto`: the key goes to the SecretStore and is never returned (only `hasApiKey`). Generation with a key-requiring provider and no key fails `PERMISSION_DENIED { reason: 'apiKey' }`; declined consent fails `{ reason: 'aiConsent' }` — learning is never blocked.
- `requestNotificationPermission({ operationId })` → `SettingsDto`; a refusal is the state `denied`, not an error, and the prompt does not come back.
- Onboarding: `OnboardingStateDto` gains `installedDeckGuids`, `nativeLanguage`, `targetLanguages`, `dailyGoal`; `BundledDeckDto.description`; `CompleteOnboardingInput.nativeLanguage`. `deckGuids` may be empty and must match the chosen languages; onboarding again (from the settings) only adds missing bundled decks.
- Privacy: `previewReset({ scope: 'progress' | 'everything' })` → counts, `confirmationPhrase`, `latestBackupAt`, `previewToken`; `resetCollection({ operationId, previewToken, safetyBackupId, confirmationPhrase })` is a job and needs either a backup created after the preview or the exact phrase. `everything` keeps backups.
- About: `getAboutInfo()` (app, contract, schema — `null` without a database — FSRS, content, platform) and `getDiagnosticsReport()` (log lines already redacted by the backend, with the number of redactions). `AppInfoDto` is unchanged (Rust side).
- Transfer: `ImportInput.mapping` targets are `front | back | tags | ignore`; `targetDeckId: null` imports into a new deck named after the file. `ImportPreviewDto` gains `delimiter`, `hasHeader`, `totalRows`, `targetDeckId`, `targetDeckName`; `rowErrors` are 1-based file lines. A preview is a dry run; `commitImport` is all-or-nothing (cancel writes nothing) and rejects a preview older than the last collection change (`PREVIEW_STALE`). APKG → `UNSUPPORTED_FORMAT { format: 'apkg' }`. `exportDeck({ operationId, deckId, format: 'csv', includeScheduling })` (job) and `shareFile({ operationId, target: backup | export })` → `{ shared }`.
- Backup: `BackupDto.kind` (`manual | automatic | safety`); retention never prunes safety copies. `validateRestore({ source: { kind: 'file', fileToken } | { kind: 'backup', backupId } })` → preview with `current` counts next to the backup's. `restoreBackup` stores a safety copy before anything changes; on success the UI clears every cached read and reopens on the dashboard.
- `FilePurpose` gains `backupFolder`; the demo picker's answer per purpose is chosen in the demo banner (`DemoControls.setPickedFile`, `null` = picker closed).
- A scrolling dialog body becomes focusable (`Dialog.svelte`), so long content at 200% text can be scrolled from the keyboard.

## Changes in v0.4 (Phase 4)

- Decks: `DeckOverviewDto.children` → `subdecks` (every descendant, parents first) plus `typeOptions: DeckTypeOptionDto[]` (each deck type with what it would hide); `hiddenSectionCounts` counts only the deck's own notes. `UpdateDeckInput.patch.description`. A deck-type change hides sections and never deletes content.
- Presets: `listPresets()` → `PresetDto[]` (config, `dependentDecks`, `builtIn`, `version`) and `savePreset({ operationId, presetId | null, expectedVersion, name, config })` — `presetId: null` creates (clones). Validated ranges: new/day 0–9999, reviews/day 0–99 999, desired retention 0.70–0.99, max interval 1–36 500 days, up to 10 steps of 0–43 200 min, exactly `FSRS_WEIGHT_COUNT` (21) weights. A change applies to every dependent deck; the UI warns before saving a shared preset.
- Notes: `NoteDetailsDto` gains `deckId`, `targetLanguage`, `capabilities`, `archivedOrdinals`; `CardDetailsDto.deckName`. `EditorDataDto.noteTypes` is `NoteTypeDto[]` (kind + card templates with direction) so the editor previews cards without a second domain map; `EditorDeckOptionDto.parentId`.
- `SaveNoteInput` gains `grammarTips: string[]` (appended) and `wordLinks: WordLinkDraftDto[] | null` (complete replacement for a sentence; `null` keeps stored links and drops those whose words an edit removed). A note-type change archives cards (never destroys them); switching back restores the same card with its history.
- `deleteNote({ operationId, noteId, expectedVersion })` → `{ deletedCards }`; word links pointing at the deleted word become `unresolved`.
- `updateNoteContent({ operationId, noteId, change })` with `NoteContentChange` = add/edit/delete/reorder tip, add/edit/delete association (only `manual` ones are editable), unlink word. Each change is its own transaction and does not bump the note version, so an open editor draft stays valid.
- `searchWords({ targetLanguage, text, limit })` → `WordMatchDto[]` with `match: 'exact' | 'normalized'`; no match returns `[]` — the backend never picks a word.
- Browser: `SearchInput.tag`; `CardRowDto.position` (new-queue order) and `direction`; bulk actions `removeTag` and `reposition { start, step }` (new cards only); `previewBulkAction({ selection, action })` → `BulkPreviewDto { selected, affected, unchanged, notes, decks }` shown before the user confirms.
- The editor route takes `cardId` (`/editor?cardId=&deckId=`), because `getNoteDetails` reads a note through one of its cards.

## Changes in v0.3 (Phase 3)

- `updateStudySession({ operationId, sessionId, action: 'pause' | 'resume' | 'end' })` → `StudySessionDto`. A paused session rejects `rateCard` with `VALIDATION_FAILED`; ending early keeps every committed rating; one unfinished session at a time (`startStudy` closes the previous one).
- `getNoteContent(noteId)` → `NoteContentDto` (front/back, capabilities, associations, grammar tips) for the study word sheet.
- `StartStudyInput.cardIds?` restricts a session to given cards (summary: "study the Again cards again").
- `DashboardDto.resumableSessionId` → `resumable: ResumableSessionDto | null` (deck, status, progress) and `nextDueAt`.
- `StudySessionDto.deckName`; `SessionSummaryDto` gains `deckName`, `status`, `againCards` (replaces `againCardIds`), `remainingDue`, `nextDeck`, `firstCompleted`.
- Failed associations carry `error` for both `error` and `blocked` status, so the UI distinguishes provider error, invalid output and moderation.

Rating commits wait for the rating preview of the shown card; a commit never sends an empty or foreign `previewToken` (regression found by the Phase 3 E2E run).

## Demo scenarios (`MockAppApi`)

Phase 4 content (same seeds): deck 4 holds four reversed notes (eight cards), deck 1 has subdeck 5, decks 1/5/2/3 share the default preset (four dependent decks) and deck 4 uses the light one; `searchWords` matches `Bank` exactly to two homographs and `kuhlschrank` only after normalization.

Phase 5 content: three backups (automatic, manual, external) with snapshots of the collection, so restoring a listed backup really replaces the demo collection; demo files for the picker — `slowka-niemiecki.csv` (semicolon, BOM, header; 15 rows, 2 duplicates of deck 1, 1 row without a front), `english-phrases.csv` (comma, no header), `Deutsch_A1.apkg` (unsupported), and the backups `…-02-27` (valid), `…uszkodzona` (corrupt), `…-v9` (newer schema), `…przerwana` (validates, then fails while restoring); one backup folder. `newUser` starts with AI consent unset; `quota` reports the AI limit as used up.

`happy`, `newUser`, `empty`, `noCards` (decks without cards), `caughtUp` (cards, nothing due today), `preparing` (one deck finishes preparing in the background and emits `collection_changed`), `loading`, `error`, `offline`, `quota`, `aiErrors` (provider error / invalid output / moderation, failing generation jobs), `ambiguous`, `large` (50 000 browser rows, generated on demand). Deterministic for a given seed and clock; `setScenario` resets all demo memory; `failNext(operation, code)` injects one failure for one operation, `failNextSave(code)` for whichever mutation runs next (banner button "Fail the next save"). The mock never touches user files and is excluded from release bundles.

## UI → backend matrix (v1.0, Phase 6 gate)

Every operation a screen calls lists that screen in `operations.ts`; `frontend/tests/management.test.ts` (Phase 4) and `frontend/tests/phase5.test.ts` (Phase 5) record the calls of each flow and fail on an operation the catalogue does not assign to the screen (no action without a future backend contract). "Mock status" is the state accepted at the Phase 6 gate; the per-screen steps for replacing the mock are in [integration-checklist.md](integration-checklist.md).

| Screen / route | Operations | Mock status | Rust phase |
|---|---|---|---|
| Dashboard `/home` | getDashboard, startStudy, createDeck | getDashboard real (Phase 8): decks, counts from stored card state, preparing state, streak/studied today from logs; resume and scheduler counts pending (Phases 9–10) | 8/10–11 |
| Deck `/deck/:id` | getDeck, getEditorData, startStudy, updateDeck, deleteDeck, listPresets, savePreset | complete prototype (counters, study/browse/add, subdeck tree with collapse, rename/move without cycles, type change that hides and restores, delete with scope, preset picker with dependents, preset editor with validation, shared-preset warning and clone) | 10–11 |
| Study `/study/:deckId?session=` | resumeStudy, updateStudySession, getRatingPreview, rateCard, undoReview, applyCardAction, getNoteContent, resolveWordLink, generateAssociation, setFavoriteAssociation, job events | complete prototype (pause/end, leave guard, recovery, card actions, word sheet, association states, TTS states) | 10–11/13/15 |
| Summary `/summary/:sessionId` | getSessionSummary, startStudy, getSettings, updateSettings | complete prototype (distribution, time, Again list, next steps, reminder offer) | 10/12/15 |
| Card `/card/:id` | getNoteDetails, applyCardAction, deleteNote, updateNoteContent, setFavoriteAssociation, resolveWordLink, searchWords, generateAssociation, getNoteContent, job events | complete prototype (note, every card with its own S/D/R/due/reps/lapses and history, R with calculation time, suspend/flag/delete per card, tips add/edit/delete/reorder, associations favorite/add/edit own/delete/generate, word links change/choose/unlink, delete note) | 10–11/13 |
| Editor `/editor?cardId=&deckId=` | getEditorData, getNoteDetails, checkDuplicate, saveNote, searchWords, generateAssociation | complete prototype (deck, note types with live card previews incl. kept/new/restored/archived, tags, capability-driven association/tip/link fields, phrase selection with word picker, duplicate warning, validation, save / save and add next, version conflict, draft guard, demo-draft notice) | 11/13 |
| Browser `/browser?q=&deck=` | searchCards, getEditorData, previewBulkAction, applyBulkAction | complete prototype (contract paging into VirtualList, search help and parser errors, deck/tag/state/flag filters, sort keys and direction, selected rows vs all matches minus exclusions, bulk change deck / add or remove tag / flag / suspend / unsuspend / reposition / delete with previewed effect and confirmation, arrow-key row navigation) | 11 |
| Grammar `/grammar?deck=` | getGrammar | grammar tips of a deck grouped by numbered chapters (collapsed, with counts), deck picker with levels, search over tip, sentence and translation that opens the matching chapters, link from each tip to its card, fallback to the first deck when the linked one has no tips, empty state with a way out | 19 |
| Statistics `/stats` | getStats, getEditorData | complete prototype (deck and period filters that keep the previous charts while reloading; streak, reviews, time and young/mature true retention with "not enough data" below 10 reviews and an explanation; activity heatmap, reviews and time per day/week/month, 30-day forecast with stored due dates vs expected with limits and its assumptions, card states with young/mature, stability histogram, advanced difficulty vs stability; every chart has a table view, keyboard reading and hover/focus tooltips; empty collection with a way out) | 12 |
| Settings `/settings` | getSettings, updateSettings, listPresets, requestNotificationPermission | complete prototype (UI language, native language, default target language, theme, text size, daily goal, time zone, day cutoff, default preset, notification permission and reminder, TTS on/off, rate and voice check; each change saved on its own with the current version, a conflict reloads) | 12/15 |
| AI `/settings/ai` | getSettings, updateSettings, setAiApiKey | complete prototype (consent that can be declined, provider/model/HTTPS endpoint, BYOK key that is never shown again, quota) | 12–13 |
| Privacy `/settings/privacy` | getSettings, updateSettings, previewReset, resetCollection, createBackup, listBackups, job events | complete prototype (telemetry opt-in, off by default; reset progress / delete everything naming scope and reversibility, protected by a fresh safety backup or the typed phrase) | 12 |
| About `/settings/about` | getAppInfo, getAboutInfo, getDiagnosticsReport | backend real (Phase 7): versions with the schema from the database, log read and re-redacted in Rust; device check pending | 7/12 |
| Transfer `/settings/transfer` | pickFile, previewDeckImport, commitDeckImport, getEditorData, previewImport, commitImport, exportDeck, shareFile, job events | deck packages (Anki via `apkg-convert`) real from Phase 8 with progress and history; CSV and export: complete prototype (file pick, dry run with delimiter, BOM, header, column mapping, target or new deck, skip/update/duplicate, counts and row errors, progress with a cancel that writes nothing, result report, APKG instructions; deck export with share, separate from backup) | 14–15 |
| Backup `/settings/backup` | listBackups, createBackup, getSettings, updateSettings, pickFile, validateRestore, restoreBackup, shareFile, job events | complete prototype (create with progress, automatic/retention/target folder, list with kind and location, share, restore from a listed backup or a file: validation, preview of now vs after, safety copy, confirmation, reopen; corrupt and newer files rejected before anything changes; a failed restore offers the safety copy) | 12/15 |
| Attributions `/settings/attributions` | getAttributions | backend real (Phase 8): deck licences from the bundled manifests plus the main dependencies; generated full list with the release audit | 8/16–17 |
| Onboarding `/onboarding?from=` | getOnboardingState, completeOnboarding, job events | backend real (Phase 8): catalog from the bundled manifests, answers in SQLite, prepare job with the streaming importer, resumed after a kill; device check pending | 8/12 |
| Shell | getAppInfo, onCollectionChanged | demo banner, nav | 7 |
