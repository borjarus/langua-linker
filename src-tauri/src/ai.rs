//! AI association commands (plan Phase 13, ADR-18): `generate_association` queues requests in the
//! outbox and answers with the `llm` job; `set_ai_api_key` writes the BYOK key to the platform
//! secret store. No command ever returns the key, and no prompt or answer is logged.

use langualinker_application::AppError;
use langualinker_application::llm::GenerationMode;
use langualinker_application::llm::queue::{
    GenerationQueue, QueueAction, QueueItem, QueueItemStatus,
};
use langualinker_application::repositories::{RecordedOperation, UnitOfWork};
use langualinker_application::settings::{self as app_settings, AI_KEY_SECRET};
use langualinker_contracts::ErrorDto;
use langualinker_contracts::dto::{
    AiModelInput, AiSettingsDto, AssociationMode, GenerateAssociationInput, GenerationQueueAction,
    GenerationQueueDto, GenerationQueueItemDto, GenerationQueueStatus, JobDto, SetAiApiKeyInput,
    UpdateGenerationQueueInput,
};
use langualinker_domain::{NoteId, ValidationError};
use serde_json::Value;
use tauri::State;

use std::sync::Arc;

use langualinker_application::ports::CollectionScope;

use crate::backend::{Backend, Collection, error_dto, iso, job_dto};
use crate::commands::{blocking, operation_id, parse_input};
use crate::settings::read_settings;
use crate::study::{app_error, emit, id, text_id};

const OP_SET_AI_KEY: &str = "setAiApiKey";
const MIN_KEY_CHARS: usize = 8;
const MAX_KEY_CHARS: usize = 512;

#[tauri::command]
pub async fn generate_association(
    backend: State<'_, Backend>,
    input: Value,
) -> Result<JobDto, ErrorDto> {
    let input: GenerateAssociationInput = parse_input(input)?;
    operation_id(&input.operation_id)?;
    let note = NoteId(id("noteId", &input.note_id)?);
    let llm = backend.collection()?.llm.clone();
    let mode = match input.mode.unwrap_or_default() {
        AssociationMode::Basic => GenerationMode::Basic,
        AssociationMode::Extended => GenerationMode::Extended,
        AssociationMode::Both => GenerationMode::Both,
    };
    blocking(move || {
        llm.generate_with(&input.operation_id, note, input.variants, mode)
            .map_err(app_error)
            .and_then(|job| job_dto(&job))
    })
    .await
}

/// The AI generation queue (contract 1.16).
#[tauri::command]
pub async fn get_generation_queue(
    backend: State<'_, Backend>,
) -> Result<GenerationQueueDto, ErrorDto> {
    let llm = backend.collection()?.llm.clone();
    blocking(move || llm.queue().map(queue_dto).map_err(app_error)).await
}

/// Pauses, resumes, cancels, retries, regenerates or moves a request (contract 1.16).
#[tauri::command]
pub async fn update_generation_queue(
    backend: State<'_, Backend>,
    input: Value,
) -> Result<GenerationQueueDto, ErrorDto> {
    let input: UpdateGenerationQueueInput = parse_input(input)?;
    operation_id(&input.operation_id)?;
    let request = || -> Result<i64, ErrorDto> {
        let value = input
            .request_id
            .as_deref()
            .ok_or_else(|| app_error(ValidationError::new("requestId", "required").into()))?;
        id("requestId", value)
    };
    let action = match input.action {
        GenerationQueueAction::Pause => QueueAction::Pause,
        GenerationQueueAction::Resume => QueueAction::Resume,
        GenerationQueueAction::ClearFinished => QueueAction::ClearFinished,
        GenerationQueueAction::Cancel => QueueAction::Cancel(request()?),
        GenerationQueueAction::Retry => QueueAction::Retry(request()?),
        GenerationQueueAction::Regenerate => QueueAction::Regenerate(request()?),
        GenerationQueueAction::MoveUp => QueueAction::MoveUp(request()?),
        GenerationQueueAction::MoveDown => QueueAction::MoveDown(request()?),
        GenerationQueueAction::MoveTop => QueueAction::MoveTop(request()?),
        GenerationQueueAction::MoveBottom => QueueAction::MoveBottom(request()?),
    };
    let llm = backend.collection()?.llm.clone();
    blocking(move || {
        llm.queue_action(&input.operation_id, action)
            .map(queue_dto)
            .map_err(app_error)
    })
    .await
}

fn queue_dto(queue: GenerationQueue) -> GenerationQueueDto {
    GenerationQueueDto {
        paused: queue.paused,
        running: queue.running,
        items: queue.items.into_iter().map(queue_item_dto).collect(),
        calls_today: queue.calls_today,
        daily_limit: queue.daily_limit,
    }
}

fn queue_item_dto(item: QueueItem) -> GenerationQueueItemDto {
    GenerationQueueItemDto {
        request_id: text_id(item.request_id),
        note_id: text_id(item.note_id.0),
        front: item.front,
        deck_name: item.deck_name,
        card_id: item.card_id.map(|card| text_id(card.0)),
        extended: item.extended,
        status: match item.status {
            QueueItemStatus::Running => GenerationQueueStatus::Running,
            QueueItemStatus::Waiting => GenerationQueueStatus::Waiting,
            QueueItemStatus::OfflineQueued => GenerationQueueStatus::OfflineQueued,
            QueueItemStatus::Failed => GenerationQueueStatus::Failed,
            QueueItemStatus::Blocked => GenerationQueueStatus::Blocked,
            QueueItemStatus::Done => GenerationQueueStatus::Done,
            QueueItemStatus::Cancelled => GenerationQueueStatus::Cancelled,
        },
        error: item.error.as_ref().map(error_dto),
        attempts: item.attempts,
        model: item.model,
        created_at: iso(item.created_at),
        updated_at: iso(item.updated_at),
    }
}

/// A key is one token of printable characters; it is never echoed back, not even in errors.
fn validated_key(key: Option<String>) -> Result<Option<String>, ErrorDto> {
    let Some(key) = key else {
        return Ok(None);
    };
    let key = key.trim().to_owned();
    let length = key.chars().count();
    if !(MIN_KEY_CHARS..=MAX_KEY_CHARS).contains(&length)
        || key.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(app_error(ValidationError::new("apiKey", "format").into()));
    }
    Ok(Some(key))
}

#[tauri::command]
pub async fn set_ai_api_key(
    backend: State<'_, Backend>,
    input: Value,
) -> Result<AiSettingsDto, ErrorDto> {
    let input: SetAiApiKeyInput = parse_input(input)?;
    operation_id(&input.operation_id)?;
    let key = validated_key(input.api_key)?;
    let collection = backend.collection()?;
    let secrets = collection.secrets.clone().ok_or_else(|| {
        app_error(AppError::PermissionDenied {
            reason: "secretStore",
        })
    })?;
    let db = collection.db.clone();
    let operation = input.operation_id;
    let replayed = {
        let (db, operation) = (db.clone(), operation.clone());
        blocking(move || {
            db.read(move |tx| Ok(tx.recorded_operation(&operation)?.is_some()))
                .map_err(app_error)
        })
        .await?
    };
    if !replayed {
        // The store first: a retry after a failure in between writes the same key again.
        let store = secrets.clone();
        blocking(move || {
            match key {
                Some(key) => store.save(AI_KEY_SECRET, &key),
                None => store.remove(AI_KEY_SECRET).map(drop),
            }
            .map_err(app_error)
        })
        .await?;
        let now = collection.clock.now();
        let (db, operation) = (db.clone(), operation.clone());
        blocking(move || {
            db.write(move |tx| {
                if tx.recorded_operation(&operation)?.is_some() {
                    return Ok(());
                }
                app_settings::api_key_changed(tx, now)?;
                tx.record_operation(
                    &operation,
                    &RecordedOperation {
                        operation: OP_SET_AI_KEY.into(),
                        result_json: "null".into(),
                    },
                    now,
                )
            })
            .map_err(app_error)
        })
        .await?;
        emit(
            collection,
            &[langualinker_application::ports::CollectionScope::Settings],
            now,
        );
        tracing::info!("AI key changed");
    }
    let now = collection.clock.now();
    let secrets = collection.secrets.clone();
    let local = collection.local.clone();
    // Only the AI part comes back, with `hasApiKey`; the key itself never does.
    blocking(move || read_settings(&db, secrets.as_ref(), &local, now).map(|settings| settings.ai))
        .await
}

/// The AI settings after a model command.
async fn ai_settings(collection: &Collection) -> Result<AiSettingsDto, ErrorDto> {
    let (db, secrets) = (collection.db.clone(), collection.secrets.clone());
    let local = collection.local.clone();
    let now = collection.clock.now();
    blocking(move || read_settings(&db, secrets.as_ref(), &local, now).map(|settings| settings.ai))
        .await
}

fn offered_model<'a>(collection: &'a Collection, model_id: &str) -> Result<&'a str, ErrorDto> {
    if !collection.local.offered {
        return Err(app_error(AppError::PermissionDenied {
            reason: "aiProvider",
        }));
    }
    collection
        .local
        .store
        .catalog()
        .iter()
        .find(|model| model.id == model_id)
        .map(|model| model.id.as_str())
        .ok_or_else(|| app_error(ValidationError::new("modelId", "unknown").into()))
}

/// Starts or resumes the download of an on-device model (ADR-23) and answers at once; progress
/// and the end arrive as `collection_changed { settings }` (at most every 750 ms). Starting a
/// running or finished download changes nothing, so a repeated operation is harmless.
#[tauri::command]
pub async fn download_ai_model(
    backend: State<'_, Backend>,
    input: Value,
) -> Result<AiSettingsDto, ErrorDto> {
    let input: AiModelInput = parse_input(input)?;
    operation_id(&input.operation_id)?;
    let collection = backend.collection()?;
    let model = offered_model(collection, &input.model_id)?.to_owned();
    let (events, clock) = (collection.events.clone(), collection.clock.clone());
    let report: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        events.collection_changed(&[CollectionScope::Settings], clock.now());
    });
    collection
        .local
        .store
        .start(&model, report)
        .map_err(|_| app_error(ValidationError::new("modelId", "unknown").into()))?;
    tracing::info!(model = %model, "model download started");
    ai_settings(collection).await
}

/// Cancels a running download and removes the model's files.
#[tauri::command]
pub async fn delete_ai_model(
    backend: State<'_, Backend>,
    input: Value,
) -> Result<AiSettingsDto, ErrorDto> {
    let input: AiModelInput = parse_input(input)?;
    operation_id(&input.operation_id)?;
    let collection = backend.collection()?;
    let model = offered_model(collection, &input.model_id)?.to_owned();
    let store = collection.local.store.clone();
    blocking(move || {
        store
            .delete(&model)
            .map_err(|_| app_error(ValidationError::new("modelId", "unknown").into()))
    })
    .await?;
    emit(
        collection,
        &[CollectionScope::Settings],
        collection.clock.now(),
    );
    ai_settings(collection).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_single_printable_tokens() {
        assert_eq!(validated_key(None).unwrap(), None);
        assert_eq!(
            validated_key(Some("  sk-ant-api03-abcdef  ".into())).unwrap(),
            Some("sk-ant-api03-abcdef".into())
        );
        for bad in [
            "short",
            "has space inside",
            "tab\tkey12345",
            &"x".repeat(513),
        ] {
            let error = validated_key(Some(bad.to_owned())).unwrap_err();
            let json = serde_json::to_string(&error).unwrap();
            assert!(!json.contains(bad), "the key is never echoed: {json}");
            assert_eq!(error.details.unwrap()["field"], "apiKey");
        }
    }
}
