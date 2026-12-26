//! Backend-сервис импорта исходных таблиц колледжа.
//!
//! Конвейер импорта разделён на независимые этапы:
//! 1. [`source`] — чтение загруженных файлов (ODS/XLSX) и определение ролей;
//! 2. [`transform`] — нормализация и объединение сущностей;
//! 3. [`validate`] — проверка данных и межфайловых связей;
//! 4. [`service`] — подготовка результата, двухэтапный импорт (preview/confirm/cancel);
//! 5. [`repository`] — интерфейс передачи данных в основное хранилище;
//! 6. [`api`] — HTTP-контракт для Frontend.
//!
//! Подробности контракта — в `docs/api-contract.md`.

pub mod api;
pub mod model;
pub mod normalize;
pub mod reader;
pub mod report;
pub mod repository;
pub mod service;
pub mod sheet;
pub mod source;
pub mod transform;
pub mod validate;
