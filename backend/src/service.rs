//! Этап 4: сервис двухэтапного импорта.
//!
//! * `preview` — читает файлы, нормализует данные и формирует отчёт,
//!   сохраняя подготовленный набор во временном хранилище (в памяти);
//! * `status`/`data` — состояние и подготовленные данные;
//! * `confirm` — повторно проверяет набор и атомарно сохраняет его в основное
//!   хранилище; при ошибке проверки или сохранения ничего не меняется;
//! * `cancel` — удаляет подготовленный набор.
//!
//! Основное хранилище скрыто за трейтом [`ImportRepository`], поэтому сервис
//! не зависит от конкретной БД.

use crate::model::{Dataset, DatasetSummary};
use crate::report::{ImportReport, Issue, ReportSummary};
use crate::repository::{ImportRepository, SavedImport};
use crate::source::{read_sources, SourceRole, UploadedFile};
use crate::transform::transform;
use crate::validate::validate_dataset;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

/// Статус временного импорта.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportStatus {
    /// Данные подготовлены и ждут подтверждения.
    PendingConfirmation,
    /// Импорт подтверждён и сохранён в основном хранилище.
    Confirmed,
}

impl ImportStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            ImportStatus::PendingConfirmation => "pending_confirmation",
            ImportStatus::Confirmed => "confirmed",
        }
    }
}

/// Информация о переданном файле.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UploadedFileInfo {
    pub name: String,
    /// Явно указанная роль (`main`/`additional`), если была.
    pub declared_role: Option<String>,
    pub size_bytes: usize,
}

/// Временный импорт, ожидающий подтверждения или уже подтверждённый.
#[derive(Debug, Clone)]
pub struct ImportSession {
    pub id: Uuid,
    pub status: ImportStatus,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub confirmed_at: Option<DateTime<Utc>>,
    pub files: Vec<UploadedFileInfo>,
    pub report: ImportReport,
    pub dataset: Dataset,
}

/// Ответ на предварительную проверку.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PreviewResponse {
    pub import_id: Uuid,
    pub status: ImportStatus,
    pub files: Vec<UploadedFileInfo>,
    pub report: ImportReport,
}

/// Ответ на запрос статуса.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StatusResponse {
    pub import_id: Uuid,
    pub status: ImportStatus,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub confirmed_at: Option<DateTime<Utc>>,
    pub files: Vec<UploadedFileInfo>,
    pub report: ImportReport,
}

/// Ответ с подготовленными (но ещё не сохранёнными) данными.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DataResponse {
    pub import_id: Uuid,
    pub status: ImportStatus,
    pub summary: DatasetSummary,
    pub dataset: Dataset,
}

/// Ответ на успешное подтверждение.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConfirmResponse {
    pub import_id: Uuid,
    pub status: ImportStatus,
    pub saved: bool,
    pub confirmed_at: DateTime<Utc>,
    pub dataset: DatasetSummary,
    pub report: ReportSummary,
}

/// Ответ на отмену импорта.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CancelResponse {
    pub import_id: Uuid,
    pub status: String,
    pub cancelled: bool,
}

/// Ошибки сервиса импорта (отображаются API в HTTP-коды).
#[derive(Debug, Clone)]
pub enum ServiceError {
    /// Не передано ни одного файла.
    EmptyUpload,
    /// Импорт с таким идентификатором не найден.
    NotFound(Uuid),
    /// Импорт уже подтверждён; отмена сохранённого импорта невозможна.
    AlreadyConfirmed {
        id: Uuid,
        confirmed_at: Option<DateTime<Utc>>,
    },
    /// Нельзя отменить подтверждённый импорт.
    CannotCancelConfirmed { id: Uuid, confirmed_at: Option<DateTime<Utc>> },
    /// Подтверждение заблокировано критическими ошибками.
    Blocked {
        id: Uuid,
        message: String,
        errors: Vec<Issue>,
        summary: ReportSummary,
    },
    /// Не удалось сохранить данные в основное хранилище.
    SaveFailed { id: Uuid, message: String },
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ServiceError::EmptyUpload => write!(f, "Не передано ни одного исходного файла."),
            ServiceError::NotFound(id) => write!(f, "Импорт с идентификатором {} не найден.", id),
            ServiceError::AlreadyConfirmed { id, .. } => {
                write!(f, "Импорт {} уже подтверждён.", id)
            }
            ServiceError::CannotCancelConfirmed { id, .. } => {
                write!(f, "Импорт {} уже подтверждён; отмена невозможна.", id)
            }
            ServiceError::Blocked { message, .. } => write!(f, "{}", message),
            ServiceError::SaveFailed { id, message } => {
                write!(f, "Не удалось сохранить импорт {}: {}", id, message)
            }
        }
    }
}

impl std::error::Error for ServiceError {}

/// Сервис двухэтапного импорта.
pub struct ImportService {
    repo: Arc<dyn ImportRepository>,
    sessions: Mutex<HashMap<Uuid, ImportSession>>,
}

impl ImportService {
    pub fn new(repo: Arc<dyn ImportRepository>) -> Self {
        ImportService {
            repo,
            sessions: Mutex::new(HashMap::new()),
        }
    }

    /// Количество временных (не подтверждённых и не отменённых) импортов.
    pub fn pending_count(&self) -> usize {
        self.sessions
            .lock()
            .expect("sessions mutex poisoned")
            .values()
            .filter(|s| s.status == ImportStatus::PendingConfirmation)
            .count()
    }

    /// Этап 1–4: чтение, преобразование, проверка и подготовка ответа.
    /// Ничего не сохраняет в основное хранилище.
    pub fn preview(&self, uploads: Vec<UploadedFile>) -> Result<PreviewResponse, ServiceError> {
        if uploads.is_empty() {
            return Err(ServiceError::EmptyUpload);
        }
        let files: Vec<UploadedFileInfo> = uploads
            .iter()
            .map(|u| UploadedFileInfo {
                name: if u.name.trim().is_empty() {
                    "файл без имени".to_string()
                } else {
                    u.name.clone()
                },
                declared_role: u.role.map(|r: SourceRole| r.as_str().to_string()),
                size_bytes: u.bytes.len(),
            })
            .collect();

        let read = read_sources(&uploads);
        let transformed = transform(&read);
        let mut issues = read.issues;
        issues.extend(transformed.issues);
        let dataset = transformed.dataset;
        // Этап проверки инвариантов набора: его ошибки должны попасть в отчёт
        // уже на предварительной проверке. Уже зафиксированные ошибки не
        // дублируем (они пришли из этапов чтения/преобразования).
        for issue in crate::validate::validation_errors(&dataset) {
            let duplicate = issues.iter().any(|e| {
                e.code == issue.code
                    && e.file == issue.file
                    && e.sheet == issue.sheet
                    && e.row == issue.row
                    && e.column == issue.column
            });
            if !duplicate {
                issues.push(issue);
            }
        }
        let report = ImportReport::new(issues, transformed.statistics, &dataset.summary());

        let id = Uuid::new_v4();
        let now = Utc::now();
        let session = ImportSession {
            id,
            status: ImportStatus::PendingConfirmation,
            created_at: now,
            updated_at: now,
            confirmed_at: None,
            files: files.clone(),
            report: report.clone(),
            dataset,
        };
        self.sessions
            .lock()
            .expect("sessions mutex poisoned")
            .insert(id, session);

        Ok(PreviewResponse {
            import_id: id,
            status: ImportStatus::PendingConfirmation,
            files,
            report,
        })
    }

    /// Состояние импорта и отчёт предварительной проверки.
    pub fn status(&self, id: Uuid) -> Result<StatusResponse, ServiceError> {
        let sessions = self.sessions.lock().expect("sessions mutex poisoned");
        let session = sessions.get(&id).ok_or(ServiceError::NotFound(id))?;
        Ok(StatusResponse {
            import_id: session.id,
            status: session.status,
            created_at: session.created_at,
            updated_at: session.updated_at,
            confirmed_at: session.confirmed_at,
            files: session.files.clone(),
            report: session.report.clone(),
        })
    }

    /// Подготовленные данные (до подтверждения) или сохранённые данные.
    pub fn data(&self, id: Uuid) -> Result<DataResponse, ServiceError> {
        let sessions = self.sessions.lock().expect("sessions mutex poisoned");
        let session = sessions.get(&id).ok_or(ServiceError::NotFound(id))?;
        Ok(DataResponse {
            import_id: session.id,
            status: session.status,
            summary: session.dataset.summary(),
            dataset: session.dataset.clone(),
        })
    }

    /// Подтверждение импорта: повторная проверка и атомарное сохранение.
    pub fn confirm(&self, id: Uuid) -> Result<ConfirmResponse, ServiceError> {
        let mut sessions = self.sessions.lock().expect("sessions mutex poisoned");
        let session = sessions.get_mut(&id).ok_or(ServiceError::NotFound(id))?;
        if session.status == ImportStatus::Confirmed {
            return Err(ServiceError::AlreadyConfirmed {
                id,
                confirmed_at: session.confirmed_at,
            });
        }

        // Повторная проверка подготовленного набора.
        let revalidation = validate_dataset(&session.dataset);
        let mut errors: Vec<Issue> = session
            .report
            .errors()
            .cloned()
            .collect();
        for issue in revalidation
            .into_iter()
            .filter(|i| i.severity == crate::report::Severity::Error)
        {
            // Ошибки этапа преобразования уже есть в отчёте предварительной
            // проверки; добавляем только то, что повторная проверка нашла нового.
            let duplicate = errors.iter().any(|e| {
                e.code == issue.code
                    && e.file == issue.file
                    && e.sheet == issue.sheet
                    && e.row == issue.row
                    && e.column == issue.column
            });
            if !duplicate {
                errors.push(issue);
            }
        }
        if !errors.is_empty() {
            let preview_errors = session.report.summary.errors;
            let recheck_errors = errors.len().saturating_sub(preview_errors);
            let message = if preview_errors > 0 && recheck_errors > 0 {
                format!(
                    "Подтверждение невозможно: обнаружены критические ошибки ({} в отчёте предварительной проверки, {} при повторной проверке). Исправьте исходные файлы и повторите предварительную проверку.",
                    preview_errors, recheck_errors
                )
            } else if preview_errors > 0 {
                format!(
                    "Подтверждение невозможно: в отчёте предварительной проверки есть критические ошибки ({}). Исправьте исходные файлы и повторите предварительную проверку.",
                    preview_errors
                )
            } else {
                format!(
                    "Подтверждение невозможно: данные не прошли повторную проверку ({} ошибок). Подготовленный набор не сохранён.",
                    errors.len()
                )
            };
            return Err(ServiceError::Blocked {
                id,
                summary: ReportSummary::from_issues(&errors),
                message,
                errors,
            });
        }

        // Атомарное сохранение в основное хранилище.
        let confirmed_at = Utc::now();
        let record = SavedImport {
            import_id: id,
            confirmed_at,
            dataset: session.dataset.clone(),
            report: session.report.clone(),
        };
        if let Err(err) = self.repo.save(&record) {
            // Набор остаётся в статусе ожидания подтверждения; в основном
            // хранилище ничего не записано.
            return Err(ServiceError::SaveFailed {
                id,
                message: err.message,
            });
        }

        session.status = ImportStatus::Confirmed;
        session.confirmed_at = Some(confirmed_at);
        session.updated_at = confirmed_at;
        Ok(ConfirmResponse {
            import_id: id,
            status: ImportStatus::Confirmed,
            saved: true,
            confirmed_at,
            dataset: session.dataset.summary(),
            report: session.report.summary.clone(),
        })
    }

    /// Отмена: удаляет временный набор. Подтверждённый импорт отменить нельзя.
    pub fn cancel(&self, id: Uuid) -> Result<CancelResponse, ServiceError> {
        let mut sessions = self.sessions.lock().expect("sessions mutex poisoned");
        match sessions.get(&id) {
            None => return Err(ServiceError::NotFound(id)),
            Some(session) if session.status == ImportStatus::Confirmed => {
                return Err(ServiceError::CannotCancelConfirmed {
                    id,
                    confirmed_at: session.confirmed_at,
                });
            }
            Some(_) => {}
        }
        sessions.remove(&id);
        Ok(CancelResponse {
            import_id: id,
            status: "cancelled".to_string(),
            cancelled: true,
        })
    }
}
