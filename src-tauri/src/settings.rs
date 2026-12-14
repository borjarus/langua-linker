//! Statistics, settings, reset, backup and restore commands (plan Phase 12), mapped to contract
//! v1 DTOs. Mutations are idempotent by `operationId`; long work (backup, restore, reset) runs as
//! a durable job. A committed change emits `collection_changed` as a read signal.

use std::sync::Arc;

use langualinker_application::AppError;
use langualinker_application::llm;
use langualinker_application::ports::{CollectionScope, SecretStore};
use langualinker_application::repositories::{CollectionCounts, RecordedOperation, UnitOfWork};
use langualinker_application::settings::{
    self as app_settings, AI_KEY_SECRET, AI_PROVIDERS, BackupTarget, Consent, Settings,
    SettingsChange, Theme,
};
use langualinker_application::stats::{self, Stats};
use langualinker_contracts::ErrorDto;
use langualinker_contracts::dto::{
    AiProviderOptionDto, AiQuotaDto, AiSettingsDto, BackupDto, BackupInput, BackupKind,
    BackupLocation, BackupSettingsDto, CardStatesDto, CollectionCountsDto, ConsentState,
    DeleteBackupInput, DifficultyStabilityPointDto, ForecastAssumptionsDto, ForecastDayDto, JobDto,
    LocalModelDto, LocalModelState, MaturityDto, PermissionState, RatioDto, ResetInput,
    ResetPreviewDto, ResetPreviewInput, ResetScope, RestoreInput, RestorePreviewDto, RestoreSource,
    ReviewDayDto, SettingsDto, ShareFileInput, ShareResultDto, ShareTarget, StabilityBucketDto,
    StatsDto, StatsInput, StatsRange, ThemePreference, TrueRetentionDto, UiLanguage,
    UpdateSettingsInput, ValidateRestoreInput,
};
use langualinker_domain::{DeckConfigId, DeckId, TimestampMs};
use langualinker_infrastructure::backup::{self, BackupInfo};
use langualinker_infrastructure::ondevice::LocalModelState as OnDeviceState;
use serde::Deserialize;
use serde_json::Value;
use tauri::{AppHandle, Runtime, State};

use crate::backend::{Backend, LocalModels, iso, job_dto};
use crate::commands::{blocking, operation_id, parse_input};
use crate::content::{domain_target_language, target_language};
use crate::files::PickedFiles;
use crate::reminders;
use crate::study::{app_error, emit, id, text_id};

const OP_UPDATE_SETTINGS: &str = "updateSettings";

// ---------------------------------------------------------------- mapping

fn ratio_dto(ratio: stats::Ratio) -> RatioDto {
    RatioDto {
        passed: ratio.passed,
        total: ratio.total,
    }
}

fn clamp_ms(value: i64) -> u32 {
    u32::try_from(value.max(0)).unwrap_or(u32::MAX)
}

fn stats_dto(range: StatsRange, deck_id: Option<String>, stats: Stats) -> StatsDto {
    StatsDto {
        range,
        deck_id,
        reviews_by_day: stats
            .reviews_by_day
            .iter()
            .map(|day| ReviewDayDto {
                day: day.day.iso_date(),
                count: day.count,
                active_ms: clamp_ms(day.active_ms),
            })
            .collect(),
        forecast: stats
            .forecast
            .iter()
            .map(|day| ForecastDayDto {
                day: day.day.iso_date(),
                stored: day.stored,
                projected: day.projected,
            })
            .collect(),
        forecast_assumptions: ForecastAssumptionsDto {
            reviews_per_day: stats.reviews_per_day,
            new_per_day: stats.new_per_day,
            includes_new: false,
        },
        overdue: stats.overdue,
        card_states: CardStatesDto {
            new: stats.states.new,
            learning: stats.states.learning,
            review: stats.states.review,
            relearning: stats.states.relearning,
            suspended: stats.states.suspended,
        },
        maturity: MaturityDto {
            young: stats.young,
            mature: stats.mature,
        },
        mature_threshold_days: stats::MATURE_DAYS as u32,
        true_retention: TrueRetentionDto {
            young: stats.retention_young.map(ratio_dto),
            mature: stats.retention_mature.map(ratio_dto),
        },
        stability: stats
            .stability
            .iter()
            .map(|bucket| StabilityBucketDto {
                min_days: bucket.min_days,
                max_days: bucket.max_days,
                count: bucket.count,
            })
            .collect(),
        difficulty_stability: stats
            .memory
            .iter()
            .map(|point| DifficultyStabilityPointDto {
                card_id: text_id(point.card_id.0),
                stability: point.stability,
                difficulty: point.difficulty,
            })
            .collect(),
        streak_days: stats.streak_days,
        longest_streak_days: stats.longest_streak_days,
        generated_at: iso(stats.generated_at),
    }
}

fn ui_language_dto(language: app_settings::UiLanguage) -> UiLanguage {
    match language {
        app_settings::UiLanguage::Pl => UiLanguage::Pl,
        app_settings::UiLanguage::En => UiLanguage::En,
        app_settings::UiLanguage::De => UiLanguage::De,
        app_settings::UiLanguage::Es => UiLanguage::Es,
        app_settings::UiLanguage::Ru => UiLanguage::Ru,
    }
}

fn domain_ui_language(language: UiLanguage) -> app_settings::UiLanguage {
    match language {
        UiLanguage::Pl => app_settings::UiLanguage::Pl,
        UiLanguage::En => app_settings::UiLanguage::En,
        UiLanguage::De => app_settings::UiLanguage::De,
        UiLanguage::Es => app_settings::UiLanguage::Es,
        UiLanguage::Ru => app_settings::UiLanguage::Ru,
    }
}

fn theme_dto(theme: Theme) -> ThemePreference {
    match theme {
        Theme::System => ThemePreference::System,
        Theme::Light => ThemePreference::Light,
        Theme::Dark => ThemePreference::Dark,
    }
}

fn domain_theme(theme: ThemePreference) -> Theme {
    match theme {
        ThemePreference::System => Theme::System,
        ThemePreference::Light => Theme::Light,
        ThemePreference::Dark => Theme::Dark,
    }
}

fn consent_dto(consent: Consent) -> ConsentState {
    match consent {
        Consent::Unset => ConsentState::Unset,
        Consent::Granted => ConsentState::Granted,
        Consent::Declined => ConsentState::Declined,
    }
}

fn domain_consent(consent: ConsentState) -> Consent {
    match consent {
        ConsentState::Unset => Consent::Unset,
        ConsentState::Granted => Consent::Granted,
        ConsentState::Declined => Consent::Declined,
    }
}

fn target_dto(target: BackupTarget) -> BackupLocation {
    match target {
        BackupTarget::App => BackupLocation::App,
        BackupTarget::External => BackupLocation::External,
    }
}

pub(crate) fn has_api_key(secrets: Option<&Arc<dyn SecretStore>>) -> bool {
    secrets.is_some_and(|store| store.has(AI_KEY_SECRET).unwrap_or(false))
}

/// The settings with the AI key presence and today's local AI call count.
pub(crate) fn read_settings(
    db: &langualinker_infrastructure::sqlite::SqliteDatabase,
    secrets: Option<&Arc<dyn SecretStore>>,
    local: &LocalModels,
    now: TimestampMs,
) -> Result<SettingsDto, ErrorDto> {
    let (settings, quota) = db
        .read(move |tx| Ok((app_settings::read(tx)?, llm::quota(tx, now)?)))
        .map_err(app_error)?;
    Ok(settings_dto(
        settings,
        has_api_key(secrets),
        quota,
        local_models(local),
    ))
}

/// The on-device models with their state; empty when the build offers no on-device provider.
pub(crate) fn local_models(local: &LocalModels) -> Vec<LocalModelDto> {
    if !local.offered {
        return Vec::new();
    }
    local
        .store
        .catalog()
        .iter()
        .filter_map(|model| {
            let state = local.store.state(&model.id).ok()?;
            let (state, downloaded_bytes, error) = match state {
                OnDeviceState::NotDownloaded { done } => {
                    (LocalModelState::NotDownloaded, done, None)
                }
                OnDeviceState::Downloading { done } => (LocalModelState::Downloading, done, None),
                OnDeviceState::Ready => (LocalModelState::Ready, model.bytes, None),
                OnDeviceState::Failed { done, code } => {
                    (LocalModelState::Failed, done, Some(code.to_owned()))
                }
            };
            Some(LocalModelDto {
                id: model.id.clone(),
                name: model.name.clone(),
                bytes: model.bytes,
                state,
                downloaded_bytes,
                error,
            })
        })
        .collect()
}

fn settings_dto(
    settings: Settings,
    has_key: bool,
    quota: llm::Quota,
    local_models: Vec<LocalModelDto>,
) -> SettingsDto {
    let doc = settings.doc;
    SettingsDto {
        ui_language: ui_language_dto(doc.ui_language),
        native_language: crate::content::native_language(settings.native_language),
        default_target_language: target_language(settings.default_target_language),
        theme: theme_dto(doc.theme),
        daily_goal: settings.daily_goal,
        time_zone: settings.time_zone,
        day_cutoff_hour: settings.day_cutoff_hour,
        default_preset_id: text_id(settings.default_preset_id.0),
        // Filled in by the commands from the OS (`reminders::permission`).
        notifications: PermissionState::Unsupported,
        reminder_time: doc.reminder_time,
        free_weekdays: doc.free_weekdays,
        free_dates: doc.free_dates,
        tts_enabled: doc.tts_enabled,
        tts_rate: doc.tts_rate,
        ai: AiSettingsDto {
            consent: consent_dto(settings.ai_consent),
            provider: doc.ai.provider,
            model: doc.ai.model,
            endpoint: doc.ai.endpoint,
            has_api_key: has_key,
            // The on-device provider only where this build can run a catalog model.
            providers: AI_PROVIDERS
                .iter()
                .filter(|provider| !provider.on_device || !local_models.is_empty())
                .map(|provider| AiProviderOptionDto {
                    id: provider.id.to_owned(),
                    name: provider.name.to_owned(),
                    requires_key: provider.requires_key,
                    models: if provider.on_device {
                        local_models.iter().map(|model| model.id.clone()).collect()
                    } else {
                        provider.models.iter().map(|m| (*m).to_owned()).collect()
                    },
                    custom_endpoint: provider.custom_endpoint,
                    on_device: provider.on_device,
                })
                .collect(),
            // The local daily call limit (cost guard, Phase 13); BYOK providers report none.
            quota: Some(AiQuotaDto {
                used: quota.used,
                limit: quota.limit,
                resets_at: iso(quota.resets_at),
            }),
            local_models,
        },
        telemetry_opt_in: doc.telemetry_opt_in,
        backup: BackupSettingsDto {
            automatic: doc.backup.automatic,
            retention: doc.backup.retention,
            target: target_dto(doc.backup.target),
            external_folder: doc.backup.external_folder,
        },
        version: doc.version,
    }
}

fn counts_dto(counts: CollectionCounts) -> CollectionCountsDto {
    CollectionCountsDto {
        decks: counts.decks,
        notes: counts.notes,
        cards: counts.cards,
        reviews: counts.reviews,
    }
}

fn backup_dto(backup: BackupInfo) -> BackupDto {
    BackupDto {
        id: backup.id,
        created_at: iso(TimestampMs(backup.manifest.created_at)),
        size_bytes: backup.size_bytes,
        schema_version: u32::try_from(backup.manifest.schema_version).unwrap_or(0),
        card_count: backup.manifest.counts.cards,
        location: match backup.location {
            backup::BackupLocation::App => BackupLocation::App,
            backup::BackupLocation::External => BackupLocation::External,
        },
        kind: match backup.manifest.kind {
            backup::BackupKind::Manual => BackupKind::Manual,
            backup::BackupKind::Automatic => BackupKind::Automatic,
            backup::BackupKind::Safety => BackupKind::Safety,
        },
    }
}

fn job(
    record: Result<langualinker_application::jobs::JobRecord, AppError>,
) -> Result<JobDto, ErrorDto> {
    record.map_err(app_error).and_then(|job| job_dto(&job))
}

// ---------------------------------------------------------------- statistics

#[tauri::command]
pub async fn get_stats(backend: State<'_, Backend>, input: Value) -> Result<StatsDto, ErrorDto> {
    let input: StatsInput = parse_input(input)?;
    let deck = input
        .deck_id
        .as_deref()
        .map(|value| id("deckId", value).map(DeckId))
        .transpose()?;
    let range = match input.range {
        StatsRange::OneMonth => stats::StatsRange::Month,
        StatsRange::ThreeMonths => stats::StatsRange::Quarter,
        StatsRange::OneYear => stats::StatsRange::Year,
        StatsRange::All => stats::StatsRange::All,
    };
    let collection = backend.collection()?;
    let (db, now) = (collection.db.clone(), collection.clock.now());
    let result = blocking(move || {
        db.read(move |tx| stats::stats(tx, now, deck, range))
            .map_err(app_error)
    })
    .await?;
    Ok(stats_dto(input.range, input.deck_id, result))
}

// ---------------------------------------------------------------- settings

#[tauri::command]
pub async fn get_settings<R: Runtime>(
    app: AppHandle<R>,
    backend: State<'_, Backend>,
) -> Result<SettingsDto, ErrorDto> {
    let collection = backend.collection()?;
    let (db, secrets) = (collection.db.clone(), collection.secrets.clone());
    let local = collection.local.clone();
    let now = collection.clock.now();
    blocking(move || with_permission(&app, read_settings(&db, secrets.as_ref(), &local, now))).await
}

/// The notification permission lives in the OS, not in the settings document.
fn with_permission<R: Runtime>(
    app: &AppHandle<R>,
    settings: Result<SettingsDto, ErrorDto>,
) -> Result<SettingsDto, ErrorDto> {
    settings.map(|mut settings| {
        settings.notifications = reminders::permission(app);
        settings
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RequestPermissionInput {
    operation_id: String,
}

/// Asks the OS for the notification permission (Phase 15 step 3). The OS shows its prompt at
/// most once; after a refusal the answer stays `denied` and the screen points to the system
/// settings. A grant schedules the reminders right away.
#[tauri::command]
pub async fn request_notification_permission<R: Runtime>(
    app: AppHandle<R>,
    backend: State<'_, Backend>,
    input: Value,
) -> Result<SettingsDto, ErrorDto> {
    let input: RequestPermissionInput = parse_input(input)?;
    operation_id(&input.operation_id)?;
    let collection = backend.collection()?;
    let (db, secrets) = (collection.db.clone(), collection.secrets.clone());
    let worker = app.clone();
    let state = blocking(move || Ok(reminders::request_permission(&worker))).await?;
    if state == PermissionState::Granted {
        reminders::sync_in_background(&app);
    }
    emit(
        collection,
        &[CollectionScope::Settings],
        collection.clock.now(),
    );
    let now = collection.clock.now();
    let local = collection.local.clone();
    blocking(move || {
        read_settings(&db, secrets.as_ref(), &local, now).map(|mut settings| {
            settings.notifications = state;
            settings
        })
    })
    .await
}

#[tauri::command]
pub async fn update_settings<R: Runtime>(
    app: AppHandle<R>,
    backend: State<'_, Backend>,
    files: State<'_, PickedFiles>,
    input: Value,
) -> Result<SettingsDto, ErrorDto> {
    let input: UpdateSettingsInput = parse_input(input)?;
    operation_id(&input.operation_id)?;
    let patch = input.patch;
    let backup_folder = match patch.backup_folder_token.as_deref() {
        Some(token) => {
            let folder = files
                .get(token)
                .and_then(|file| Some((file.name, file.path?)))
                .ok_or_else(|| app_error(AppError::NotFound { entity: "folder" }))?;
            let path = folder
                .1
                .to_str()
                .ok_or_else(|| {
                    app_error(AppError::PermissionDenied {
                        reason: "externalFolder",
                    })
                })?
                .to_owned();
            Some((folder.0, path))
        }
        None => None,
    };
    let change = SettingsChange {
        ui_language: patch.ui_language.map(domain_ui_language),
        native_language: patch
            .native_language
            .map(crate::content::domain_native_language),
        default_target_language: patch.default_target_language.map(domain_target_language),
        theme: patch.theme.map(domain_theme),
        daily_goal: patch.daily_goal,
        time_zone: patch.time_zone,
        day_cutoff_hour: patch.day_cutoff_hour,
        default_preset_id: patch
            .default_preset_id
            .as_deref()
            .map(|value| id("defaultPresetId", value).map(DeckConfigId))
            .transpose()?,
        reminder_time: patch.reminder_time,
        free_weekdays: patch.free_weekdays,
        free_dates: patch.free_dates,
        tts_enabled: patch.tts_enabled,
        tts_rate: patch.tts_rate,
        telemetry_opt_in: patch.telemetry_opt_in,
        ai_consent: patch.ai_consent.map(domain_consent),
        ai_provider: patch.ai_provider,
        ai_model: patch.ai_model,
        ai_endpoint: patch.ai_endpoint,
        backup_automatic: patch.backup_automatic,
        backup_retention: patch.backup_retention,
        backup_target: patch.backup_target.map(|target| match target {
            BackupLocation::App => BackupTarget::App,
            BackupLocation::External => BackupTarget::External,
        }),
        backup_folder,
    };
    let collection = backend.collection()?;
    let (db, now) = (collection.db.clone(), collection.clock.now());
    let operation = input.operation_id;
    let expected = input.expected_version;
    let effects = blocking(move || {
        db.write(move |tx| {
            // A retried request returns the current settings without applying the patch again.
            if tx.recorded_operation(&operation)?.is_some() {
                return Ok(None);
            }
            let effects = app_settings::update(tx, expected, change, now)?;
            tx.record_operation(
                &operation,
                &RecordedOperation {
                    operation: OP_UPDATE_SETTINGS.into(),
                    result_json: "null".into(),
                },
                now,
            )?;
            Ok(Some(effects))
        })
        .map_err(app_error)
    })
    .await?;
    if let Some(effects) = effects {
        if effects.remove_api_key
            && let Some(secrets) = collection.secrets.clone()
        {
            let removed = blocking(move || secrets.remove(AI_KEY_SECRET).map_err(app_error)).await;
            if removed.is_err() {
                tracing::warn!("AI key of the previous provider not removed");
            }
        }
        if effects.blocked_requests > 0 {
            tracing::info!(
                count = effects.blocked_requests,
                "AI requests blocked after consent withdrawal"
            );
        }
        let mut scopes = vec![CollectionScope::Settings];
        if effects.calendar_changed {
            scopes.extend([
                CollectionScope::Decks,
                CollectionScope::Cards,
                CollectionScope::Stats,
            ]);
        } else if effects.free_days_changed {
            // The dashboard shows today's free day and the streak skips free days; reviews due
            // on a free day moved off it.
            scopes.extend([
                CollectionScope::Decks,
                CollectionScope::Cards,
                CollectionScope::Stats,
            ]);
        }
        emit(collection, &scopes, collection.clock.now());
        // Opting out deletes the collected metrics at once (Phase 16).
        let (db, telemetry) = (collection.db.clone(), collection.telemetry.clone());
        blocking(move || {
            crate::metrics::sync_consent(&db, &telemetry);
            Ok(())
        })
        .await?;
        // Reminder time, language, goal or calendar may have changed the reminder plan.
        reminders::sync_in_background(&app);
    }
    let collection_db = collection.db.clone();
    let secrets = collection.secrets.clone();
    let local = collection.local.clone();
    let now = collection.clock.now();
    blocking(move || {
        with_permission(
            &app,
            read_settings(&collection_db, secrets.as_ref(), &local, now),
        )
    })
    .await
}

// ---------------------------------------------------------------- reset

#[tauri::command]
pub async fn preview_reset(
    backend: State<'_, Backend>,
    input: Value,
) -> Result<ResetPreviewDto, ErrorDto> {
    let input: ResetPreviewInput = parse_input(input)?;
    let scope = match input.scope {
        ResetScope::Progress => backup::ResetScope::Progress,
        ResetScope::Everything => backup::ResetScope::Everything,
    };
    let backups = backend.collection()?.backups.clone();
    let preview = blocking(move || backups.preview_reset(scope).map_err(app_error)).await?;
    Ok(ResetPreviewDto {
        scope: input.scope,
        counts: counts_dto(preview.counts),
        confirmation_phrase: preview.phrase.to_owned(),
        latest_backup_at: preview.latest_backup_at.map(iso),
        preview_token: preview.token,
    })
}

#[tauri::command]
pub async fn reset_collection(
    backend: State<'_, Backend>,
    input: Value,
) -> Result<JobDto, ErrorDto> {
    let input: ResetInput = parse_input(input)?;
    operation_id(&input.operation_id)?;
    if input
        .safety_backup_id
        .as_deref()
        .is_some_and(|id| !backup::valid_id(id))
    {
        return Err(app_error(
            langualinker_domain::ValidationError::new("safetyBackupId", "format").into(),
        ));
    }
    let backups = backend.collection()?.backups.clone();
    blocking(move || {
        job(backups.reset(
            input.operation_id,
            &input.preview_token,
            input.safety_backup_id,
            input.confirmation_phrase,
        ))
    })
    .await
}

// ---------------------------------------------------------------- backups

#[tauri::command]
pub async fn list_backups(backend: State<'_, Backend>) -> Result<Vec<BackupDto>, ErrorDto> {
    let backups = backend.collection()?.backups.clone();
    blocking(move || {
        backups
            .list()
            .map(|list| list.into_iter().map(backup_dto).collect())
            .map_err(app_error)
    })
    .await
}

#[tauri::command]
pub async fn create_backup(backend: State<'_, Backend>, input: Value) -> Result<JobDto, ErrorDto> {
    let input: BackupInput = parse_input(input)?;
    operation_id(&input.operation_id)?;
    let backups = backend.collection()?.backups.clone();
    blocking(move || job(backups.create(Some(input.operation_id), backup::BackupKind::Manual)))
        .await
}

/// Deletes one backup file and returns the backups that remain (contract 1.11).
#[tauri::command]
pub async fn delete_backup(
    backend: State<'_, Backend>,
    input: Value,
) -> Result<Vec<BackupDto>, ErrorDto> {
    let input: DeleteBackupInput = parse_input(input)?;
    operation_id(&input.operation_id)?;
    let backups = backend.collection()?.backups.clone();
    blocking(move || {
        backups
            .delete(&input.backup_id)
            .map(|list| list.into_iter().map(backup_dto).collect())
            .map_err(app_error)
    })
    .await
}

#[tauri::command]
pub async fn validate_restore(
    backend: State<'_, Backend>,
    files: State<'_, PickedFiles>,
    input: Value,
) -> Result<RestorePreviewDto, ErrorDto> {
    let input: ValidateRestoreInput = parse_input(input)?;
    let picked = match &input.source {
        RestoreSource::File { file_token } => Some(
            files
                .get(file_token)
                .and_then(|file| Some((file.name, file.path?)))
                .ok_or_else(|| app_error(AppError::NotFound { entity: "file" }))?,
        ),
        RestoreSource::Backup { .. } => None,
    };
    let backups = backend.collection()?.backups.clone();
    let preview = blocking(move || {
        match (input.source, picked) {
            (_, Some((name, path))) => backups.validate_file(&name, &path),
            (RestoreSource::Backup { backup_id }, None) => backups.validate_backup(&backup_id),
            (RestoreSource::File { .. }, None) => Err(AppError::NotFound { entity: "file" }),
        }
        .map_err(app_error)
    })
    .await?;
    Ok(RestorePreviewDto {
        file_name: preview.file_name,
        created_at: iso(preview.created_at),
        schema_version: u32::try_from(preview.schema_version).unwrap_or(0),
        counts: counts_dto(preview.counts),
        current: counts_dto(preview.current),
        compatible: true,
        issues: Vec::new(),
        preview_token: preview.token,
    })
}

#[tauri::command]
pub async fn restore_backup(backend: State<'_, Backend>, input: Value) -> Result<JobDto, ErrorDto> {
    let input: RestoreInput = parse_input(input)?;
    operation_id(&input.operation_id)?;
    let backups = backend.collection()?.backups.clone();
    blocking(move || job(backups.restore(input.operation_id, &input.preview_token))).await
}

/// Saves a copy of a backup (plan Phase 12 step 13) or of a finished export (Phase 14) outside
/// the app sandbox through the system save dialog.
#[tauri::command]
pub async fn share_file<R: Runtime>(
    app: AppHandle<R>,
    backend: State<'_, Backend>,
    input: Value,
) -> Result<ShareResultDto, ErrorDto> {
    let input: ShareFileInput = parse_input(input)?;
    operation_id(&input.operation_id)?;
    let backup_id = match input.target {
        ShareTarget::Backup { backup_id } => backup_id,
        ShareTarget::Export { job_id } => {
            let transfer = backend.collection()?.transfer.clone();
            let (path, file_name) = blocking(move || {
                transfer
                    .export_file(&langualinker_application::jobs::JobId(job_id))
                    .map_err(|error| match error {
                        AppError::NotFound { .. } => AppError::NotFound { entity: "export" },
                        other => other,
                    })
                    .map_err(app_error)
            })
            .await?;
            let shared = blocking(move || {
                crate::files::save_copy(&app, &path, &file_name).map_err(app_error)
            })
            .await?;
            return Ok(ShareResultDto { shared });
        }
    };
    let backups = backend.collection()?.backups.clone();
    let info = blocking(move || backups.find(&backup_id).map_err(app_error)).await?;
    let file_name = format!("langualinker-{}.{}", info.id, backup::BACKUP_EXTENSION);
    let shared =
        blocking(move || crate::files::save_copy(&app, &info.path, &file_name).map_err(app_error))
            .await?;
    Ok(ShareResultDto { shared })
}

/// Starts the automatic backup when it is due (app start and return to the foreground).
pub fn automatic_backup(backend: &Backend) {
    let Ok(collection) = backend.collection() else {
        return;
    };
    let backups = collection.backups.clone();
    tauri::async_runtime::spawn_blocking(move || match backups.start_automatic() {
        Ok(Some(job)) => tracing::info!(job_id = %job.id, "automatic backup started"),
        Ok(None) => {}
        Err(error) => tracing::warn!(code = error.code(), "automatic backup not started"),
    });
}
