//! Этап 5: передача подготовленных данных в основное хранилище.
//!
//! Хранилище скрыто за трейтом [`ImportRepository`], чтобы текущая реализация
//! (в памяти) могла быть заменена на БД без изменения сервиса импорта.
//! Требование атомарности: [`ImportRepository::save`] либо сохраняет весь
//! набор целиком, либо не сохраняет ничего.

use crate::model::Dataset;
use crate::report::ImportReport;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::Mutex;
use uuid::Uuid;

/// Полностью подготовленный и подтверждённый импорт.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SavedImport {
    pub import_id: Uuid,
    pub confirmed_at: DateTime<Utc>,
    pub dataset: Dataset,
    /// Отчёт, с которым импорт был подтверждён (включая предупреждения).
    pub report: ImportReport,
}

/// Ошибка сохранения в основное хранилище.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RepositoryError {
    pub message: String,
}

impl RepositoryError {
    pub fn new(message: impl Into<String>) -> Self {
        RepositoryError {
            message: message.into(),
        }
    }
}

impl fmt::Display for RepositoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for RepositoryError {}

/// Интерфейс основного хранилища импортированных данных.
///
/// Реализация обязана быть атомарной: при ошибке ранее сохранённые данные
/// не должны меняться (никаких частично записанных сущностей).
pub trait ImportRepository: Send + Sync {
    /// Атомарно сохранить подтверждённый импорт.
    fn save(&self, record: &SavedImport) -> Result<(), RepositoryError>;

    /// Текущий сохранённый импорт (для проверки/диагностики).
    fn current(&self) -> Option<SavedImport>;
}

/// Хранилище в памяти: один активный сохранённый импорт.
///
/// Замена выполняется под мьютексом и только после успешной проверки
/// возможности сохранения, поэтому частичной записи не возникает.
pub struct InMemoryRepository {
    state: Mutex<Option<SavedImport>>,
    /// Искусственная ошибка сохранения (для тестов и демонстрации отказа).
    failure: Mutex<Option<String>>,
}

impl InMemoryRepository {
    pub fn new() -> Self {
        InMemoryRepository {
            state: Mutex::new(None),
            failure: Mutex::new(None),
        }
    }

    /// Хранилище, которое будет отклонять сохранение с указанной причиной.
    pub fn with_save_failure(message: impl Into<String>) -> Self {
        let repo = Self::new();
        repo.set_save_failure(Some(message.into()));
        repo
    }

    /// Включить/выключить искусственную ошибку сохранения.
    pub fn set_save_failure(&self, message: Option<String>) {
        *self.failure.lock().expect("failure mutex poisoned") = message;
    }

    /// Снимок текущего сохранённого импорта.
    pub fn snapshot(&self) -> Option<SavedImport> {
        self.state.lock().expect("state mutex poisoned").clone()
    }

    pub fn is_empty(&self) -> bool {
        self.snapshot().is_none()
    }
}

impl Default for InMemoryRepository {
    fn default() -> Self {
        Self::new()
    }
}

impl ImportRepository for InMemoryRepository {
    fn save(&self, record: &SavedImport) -> Result<(), RepositoryError> {
        if let Some(message) = self.failure.lock().expect("failure mutex poisoned").clone() {
            return Err(RepositoryError::new(message));
        }
        // Пустой импорт (файлы без строк данных) не должен затирать ранее
        // сохранённый набор.
        if record.dataset.is_empty() {
            return Err(RepositoryError::new(
                "Набор данных пуст: импорт не содержит ни одной сущности и не может заменить сохранённые данные.",
            ));
        }
        let mut guard = self.state.lock().expect("state mutex poisoned");
        // Единственная точка записи: либо весь набор, либо ничего.
        *guard = Some(record.clone());
        Ok(())
    }

    fn current(&self) -> Option<SavedImport> {
        self.snapshot()
    }
}
