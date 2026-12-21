//! Этап 6: HTTP-контракт для Frontend.
//!
//! Маршруты:
//! * `POST /api/import/preview` — предварительная проверка (multipart или JSON);
//! * `GET  /api/import/{id}` — статус и отчёт;
//! * `GET  /api/import/{id}/data` — подготовленные данные;
//! * `POST /api/import/{id}/confirm` — подтверждение и сохранение;
//! * `DELETE /api/import/{id}` — отмена и удаление временного набора;
//! * `GET  /health` — проверка доступности сервиса.
//!
//! Поддерживаются два способа загрузки файлов:
//! * `multipart/form-data` — поля с файлами; имена полей `main`/`additional`
//!   задают роль явно, остальные имена — автоопределение роли;
//! * `application/json` — `{ "files": [{ "name", "role", "content_base64" }] }`
//!   либо `{ "main": "<base64>", "additional": "<base64>" }`.

use crate::service::{ImportService, ServiceError};
use crate::source::{SourceRole, UploadedFile};
use axum::extract::{DefaultBodyLimit, FromRequest, Multipart, Path, Request, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;
use uuid::Uuid;

/// Максимальный размер тела запроса (два исходных файла с запасом).
pub const MAX_BODY_BYTES: usize = 128 * 1024 * 1024;

/// Сборка HTTP-маршрутов сервиса.
pub fn router(service: Arc<ImportService>) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/api/import/preview", post(preview))
        .route("/api/import/{id}", get(status).delete(cancel))
        .route("/api/import/{id}/data", get(data))
        .route("/api/import/{id}/confirm", post(confirm))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .with_state(service)
}

async fn health() -> Response {
    Json(json!({
        "status": "ok",
        "service": "import-backend",
        "version": env!("CARGO_PKG_VERSION"),
    }))
    .into_response()
}

fn error_response(status: StatusCode, code: &str, message: impl Into<String>) -> Response {
    (
        status,
        Json(json!({
            "error": code,
            "message": message.into(),
        })),
    )
        .into_response()
}

fn service_error_response(err: ServiceError) -> Response {
    match err {
        ServiceError::EmptyUpload => error_response(
            StatusCode::BAD_REQUEST,
            "empty_request",
            "Не передано ни одного исходного файла. Передайте основной и дополнительный файлы.",
        ),
        ServiceError::NotFound(id) => error_response(
            StatusCode::NOT_FOUND,
            "not_found",
            format!("Импорт с идентификатором {} не найден.", id),
        ),
        ServiceError::AlreadyConfirmed { id, confirmed_at } => (
            StatusCode::CONFLICT,
            Json(json!({
                "error": "already_confirmed",
                "message": format!("Импорт {} уже подтверждён; повторное подтверждение невозможно.", id),
                "import_id": id,
                "status": "confirmed",
                "confirmed_at": confirmed_at,
            })),
        )
            .into_response(),
        ServiceError::CannotCancelConfirmed { id, confirmed_at } => (
            StatusCode::CONFLICT,
            Json(json!({
                "error": "cannot_cancel_confirmed",
                "message": format!("Импорт {} уже подтверждён и сохранён в основном хранилище; отмена невозможна.", id),
                "import_id": id,
                "status": "confirmed",
                "confirmed_at": confirmed_at,
            })),
        )
            .into_response(),
        ServiceError::Blocked {
            id,
            message,
            errors,
            summary,
        } => (
            StatusCode::CONFLICT,
            Json(json!({
                "error": "confirmation_blocked",
                "message": message,
                "import_id": id,
                "status": "pending_confirmation",
                "summary": summary,
                "errors": errors,
            })),
        )
            .into_response(),
        ServiceError::SaveFailed { id, message } => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({
                "error": "save_failed",
                "message": format!("Не удалось сохранить импорт: {}. Основное хранилище не изменено; подготовленный набор остался в статусе ожидания подтверждения.", message),
                "import_id": id,
                "status": "pending_confirmation",
            })),
        )
            .into_response(),
    }
}

fn parse_id(raw: &str) -> Result<Uuid, Response> {
    Uuid::parse_str(raw).map_err(|_| {
        error_response(
            StatusCode::BAD_REQUEST,
            "invalid_id",
            format!("Идентификатор импорта «{}» имеет неверный формат (ожидается UUID).", raw),
        )
    })
}

// ----------------------------------------------------------------------
// POST /api/import/preview
// ----------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct PreviewJson {
    #[serde(default)]
    files: Vec<JsonFile>,
    /// Удобная форма: содержимое основного файла в base64.
    #[serde(default)]
    main: Option<String>,
    /// Удобная форма: содержимое дополнительного файла в base64.
    #[serde(default)]
    additional: Option<String>,
}

#[derive(Debug, Deserialize)]
struct JsonFile {
    #[serde(default, alias = "filename")]
    name: Option<String>,
    #[serde(default)]
    role: Option<String>,
    #[serde(default, alias = "base64", alias = "content")]
    content_base64: Option<String>,
}

fn parse_role(raw: &str) -> Option<SourceRole> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" => None,
        "main" | "основной" => Some(SourceRole::Main),
        "additional" | "дополнительный" => Some(SourceRole::Additional),
        _ => None,
    }
}

fn decode_base64(value: &str) -> Result<Vec<u8>, String> {
    let cleaned: String = value.chars().filter(|c| !c.is_whitespace()).collect();
    base64::engine::general_purpose::STANDARD
        .decode(&cleaned)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(&cleaned))
        .map_err(|e| format!("некорректная строка base64: {}", e))
}

async fn parse_multipart(mut multipart: Multipart) -> Result<Vec<UploadedFile>, Response> {
    let mut uploads = Vec::new();
    loop {
        let field = match multipart.next_field().await {
            Ok(Some(field)) => field,
            Ok(None) => break,
            Err(e) => {
                return Err(error_response(
                    StatusCode::BAD_REQUEST,
                    "invalid_multipart",
                    format!("Не удалось прочитать multipart-запрос: {}", e),
                ));
            }
        };
        let field_name = field.name().unwrap_or("").to_string();
        let file_name = field.file_name().map(|s| s.to_string()).unwrap_or_default();
        let bytes = match field.bytes().await {
            Ok(b) => b.to_vec(),
            Err(e) => {
                return Err(error_response(
                    StatusCode::BAD_REQUEST,
                    "invalid_multipart",
                    format!("Не удалось прочитать поле «{}»: {}", field_name, e),
                ));
            }
        };
        let role = match field_name.as_str() {
            "main" => Some(SourceRole::Main),
            "additional" => Some(SourceRole::Additional),
            _ => None,
        };
        if file_name.is_empty() && role.is_none() {
            // Текстовое поле, не являющееся файлом, — игнорируем.
            continue;
        }
        if bytes.is_empty() {
            continue;
        }
        let name = if !file_name.is_empty() {
            file_name
        } else if field_name.is_empty() {
            "файл без имени".to_string()
        } else {
            field_name
        };
        uploads.push(UploadedFile { name, role, bytes });
    }
    Ok(uploads)
}

fn parse_json_request(payload: PreviewJson) -> Result<Vec<UploadedFile>, Response> {
    let mut uploads = Vec::new();
    for (i, file) in payload.files.into_iter().enumerate() {
        let content = match file.content_base64 {
            Some(c) => c,
            None => {
                return Err(error_response(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    format!("В элементе files[{}] отсутствует поле content_base64.", i),
                ));
            }
        };
        let bytes = decode_base64(&content).map_err(|e| {
            error_response(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                format!("Не удалось декодировать files[{}].content_base64: {}", i, e),
            )
        })?;
        let role = match file.role.as_deref() {
            None => None,
            Some(r) => {
                let parsed = parse_role(r);
                if parsed.is_none() && !r.trim().is_empty() {
                    return Err(error_response(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        format!(
                            "В files[{}] указана неизвестная роль «{}» (допустимо main или additional).",
                            i, r
                        ),
                    ));
                }
                parsed
            }
        };
        uploads.push(UploadedFile {
            name: file.name.unwrap_or_else(|| format!("file-{}", i + 1)),
            role,
            bytes,
        });
    }
    if uploads.is_empty() {
        if let Some(content) = payload.main {
            uploads.push(UploadedFile {
                name: "main".to_string(),
                role: Some(SourceRole::Main),
                bytes: decode_base64(&content).map_err(|e| {
                    error_response(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        format!("Не удалось декодировать поле main: {}", e),
                    )
                })?,
            });
        }
        if let Some(content) = payload.additional {
            uploads.push(UploadedFile {
                name: "additional".to_string(),
                role: Some(SourceRole::Additional),
                bytes: decode_base64(&content).map_err(|e| {
                    error_response(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        format!("Не удалось декодировать поле additional: {}", e),
                    )
                })?,
            });
        }
    }
    Ok(uploads)
}

async fn preview(State(service): State<Arc<ImportService>>, req: Request) -> Response {
    let content_type = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();

    let uploads = if content_type.starts_with("multipart/form-data") {
        let multipart = match Multipart::from_request(req, &()).await {
            Ok(m) => m,
            Err(e) => {
                return error_response(
                    StatusCode::BAD_REQUEST,
                    "invalid_multipart",
                    format!("Не удалось разобрать multipart-запрос: {}", e),
                );
            }
        };
        match parse_multipart(multipart).await {
            Ok(uploads) => uploads,
            Err(response) => return response,
        }
    } else if content_type.starts_with("application/json") {
        let payload = match Json::<PreviewJson>::from_request(req, &()).await {
            Ok(Json(payload)) => payload,
            Err(e) => {
                return error_response(
                    StatusCode::BAD_REQUEST,
                    "invalid_json",
                    format!("Не удалось разобрать JSON-запрос: {}", e),
                );
            }
        };
        match parse_json_request(payload) {
            Ok(uploads) => uploads,
            Err(response) => return response,
        }
    } else {
        return error_response(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_content_type",
            "Ожидается multipart/form-data или application/json.",
        );
    };

    match service.preview(uploads) {
        Ok(response) => (StatusCode::OK, Json(response)).into_response(),
        Err(err) => service_error_response(err),
    }
}

// ----------------------------------------------------------------------
// GET /api/import/{id}
// ----------------------------------------------------------------------

async fn status(State(service): State<Arc<ImportService>>, Path(id): Path<String>) -> Response {
    let id = match parse_id(&id) {
        Ok(id) => id,
        Err(response) => return response,
    };
    match service.status(id) {
        Ok(response) => (StatusCode::OK, Json(response)).into_response(),
        Err(err) => service_error_response(err),
    }
}

// ----------------------------------------------------------------------
// GET /api/import/{id}/data
// ----------------------------------------------------------------------

async fn data(State(service): State<Arc<ImportService>>, Path(id): Path<String>) -> Response {
    let id = match parse_id(&id) {
        Ok(id) => id,
        Err(response) => return response,
    };
    match service.data(id) {
        Ok(response) => (StatusCode::OK, Json(response)).into_response(),
        Err(err) => service_error_response(err),
    }
}

// ----------------------------------------------------------------------
// POST /api/import/{id}/confirm
// ----------------------------------------------------------------------

async fn confirm(State(service): State<Arc<ImportService>>, Path(id): Path<String>) -> Response {
    let id = match parse_id(&id) {
        Ok(id) => id,
        Err(response) => return response,
    };
    match service.confirm(id) {
        Ok(response) => (StatusCode::OK, Json(response)).into_response(),
        Err(err) => service_error_response(err),
    }
}

// ----------------------------------------------------------------------
// DELETE /api/import/{id}
// ----------------------------------------------------------------------

async fn cancel(State(service): State<Arc<ImportService>>, Path(id): Path<String>) -> Response {
    let id = match parse_id(&id) {
        Ok(id) => id,
        Err(response) => return response,
    };
    match service.cancel(id) {
        Ok(response) => (StatusCode::OK, Json(response)).into_response(),
        Err(err) => service_error_response(err),
    }
}
