//! Этап 1: чтение загруженных файлов и определение их роли.
//!
//! Роль файла (`main` — «Расписание для ГПТ», `additional` — «ГРАФИК для
//! преподавателей - нагрузка 2026») может быть указана явно при загрузке,
//! иначе определяется по составу листов. Формат (ODS/XLSX) определяется по
//! содержимому ZIP-архива. Запрещённый лист `Преподы хотелки` не читается.

use crate::normalize::fold;
use crate::reader::{read_workbook, ReadOptions, ReaderError, Workbook};
use crate::report::{Issue, IssueCode};
use serde::{Deserialize, Serialize};

pub const MISSING_FILE: &str = "(файл не передан)";
pub const FORBIDDEN_SHEETS: &[&str] = &["Преподы хотелки", "Преподы_хотелки"];

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum SourceRole {
    Main,
    Additional,
}

impl SourceRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            SourceRole::Main => "main",
            SourceRole::Additional => "additional",
        }
    }

    pub fn title_ru(&self) -> &'static str {
        match self {
            SourceRole::Main => "основной файл «Расписание для ГПТ»",
            SourceRole::Additional => "дополнительный файл «ГРАФИК для преподавателей - нагрузка 2026»",
        }
    }
}

/// Файл, поступивший на предварительную проверку.
#[derive(Debug, Clone)]
pub struct UploadedFile {
    pub name: String,
    /// Явно указанная роль (например, из имени поля multipart); `None` — автоопределение.
    pub role: Option<SourceRole>,
    pub bytes: Vec<u8>,
}

/// Прочитанная книга с именем файла и ролью.
#[derive(Debug, Clone)]
pub struct LoadedWorkbook {
    pub file_name: String,
    pub role: SourceRole,
    pub workbook: Workbook,
}

/// Результат этапа чтения: по одному файлу на роль (если они переданы).
#[derive(Debug, Clone, Default)]
pub struct SourceSet {
    pub main: Option<LoadedWorkbook>,
    pub additional: Option<LoadedWorkbook>,
}

impl SourceSet {
    pub fn get(&self, role: SourceRole) -> Option<&LoadedWorkbook> {
        match role {
            SourceRole::Main => self.main.as_ref(),
            SourceRole::Additional => self.additional.as_ref(),
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &LoadedWorkbook> {
        [self.additional.as_ref(), self.main.as_ref()]
            .into_iter()
            .flatten()
    }

    pub fn main_file(&self) -> Option<&str> {
        self.main.as_ref().map(|w| w.file_name.as_str())
    }

    pub fn additional_file(&self) -> Option<&str> {
        self.additional.as_ref().map(|w| w.file_name.as_str())
    }
}

/// Результат чтения всех загруженных файлов.
#[derive(Debug, Clone, Default)]
pub struct ReadStage {
    pub sources: SourceSet,
    pub issues: Vec<Issue>,
}

/// Попытка определить роль книги по названиям листов.
pub fn infer_role(workbook: &Workbook) -> Option<SourceRole> {
    let names: Vec<String> = workbook
        .sheets
        .iter()
        .map(|s| fold(&s.name.replace('_', " ")))
        .collect();
    let has_additional = names.iter().any(|n| {
        n == "группы"
            || n == "предметы"
            || n == "преподы актуально"
    });
    let has_main = names.iter().any(|n| {
        n.contains("общеобраз")
            || n.starts_with("рпо")
            || n.starts_with("диз")
            || n.contains("реклама")
            || n.contains("кабинеты 26")
            || n.contains("нагрузка на")
    });
    match (has_main, has_additional) {
        (true, false) => Some(SourceRole::Main),
        (false, true) => Some(SourceRole::Additional),
        (true, true) => {
            // Книга со справочниками (Группы/Предметы/Преподы) — дополнительная.
            Some(SourceRole::Additional)
        }
        (false, false) => None,
    }
}

fn read_options() -> ReadOptions {
    ReadOptions::skipping(FORBIDDEN_SHEETS)
}

/// Этап 1 целиком: прочитать файлы, определить роли, зафиксировать
/// отсутствующие/повторяющиеся/нечитаемые файлы как критические ошибки.
pub fn read_sources(uploads: &[UploadedFile]) -> ReadStage {
    let mut stage = ReadStage::default();
    let options = read_options();

    if uploads.is_empty() {
        stage.issues.push(missing_role_issue(SourceRole::Main));
        stage.issues.push(missing_role_issue(SourceRole::Additional));
        return stage;
    }

    for upload in uploads {
        let file_name = if upload.name.trim().is_empty() {
            "файл без имени".to_string()
        } else {
            upload.name.clone()
        };

        let workbook = match read_workbook(&upload.bytes, &options) {
            Ok(wb) => wb,
            Err(err) => {
                let issue = match (&upload.role, &err) {
                    (_, ReaderError::InvalidZip(_))
                    | (_, ReaderError::UnsupportedFormat)
                    | (None, _) => Issue::error(
                        IssueCode::UnrecognizedFile,
                        file_name.clone(),
                        None::<String>,
                        None,
                        None::<String>,
                        format!(
                            "Не удалось распознать файл «{}» как книгу ODS или XLSX: {}",
                            file_name, err
                        ),
                    ),
                    (Some(_), _) => Issue::error(
                        IssueCode::FileReadError,
                        file_name.clone(),
                        None::<String>,
                        None,
                        None::<String>,
                        format!("Не удалось прочитать файл «{}»: {}", file_name, err),
                    ),
                };
                stage.issues.push(issue);
                continue;
            }
        };

        let role = match upload.role.or_else(|| infer_role(&workbook)) {
            Some(r) => r,
            None => {
                stage.issues.push(Issue::error(
                    IssueCode::UnrecognizedFile,
                    file_name.clone(),
                    None::<String>,
                    None,
                    None::<String>,
                    format!(
                        "Не удалось определить роль файла «{}»: в нём нет ни листов нагрузки основного файла, ни обязательных листов дополнительного файла (Группы, Предметы, Преподы актуально).",
                        file_name
                    ),
                ));
                continue;
            }
        };

        let slot = match role {
            SourceRole::Main => &mut stage.sources.main,
            SourceRole::Additional => &mut stage.sources.additional,
        };
        if let Some(existing) = slot {
            stage.issues.push(Issue::error(
                IssueCode::DuplicateSourceFile,
                file_name.clone(),
                None::<String>,
                None,
                None::<String>,
                format!(
                    "Файл «{}» повторно передан в роли «{}»; уже используется файл «{}». Повторный файл проигнорирован.",
                    file_name,
                    role.title_ru(),
                    existing.file_name
                ),
            ));
            continue;
        }
        *slot = Some(LoadedWorkbook {
            file_name,
            role,
            workbook,
        });
    }

    if stage.sources.main.is_none() {
        stage.issues.push(missing_role_issue(SourceRole::Main));
    }
    if stage.sources.additional.is_none() {
        stage.issues.push(missing_role_issue(SourceRole::Additional));
    }
    stage
}

fn missing_role_issue(role: SourceRole) -> Issue {
    Issue::error(
        IssueCode::MissingSourceFile,
        MISSING_FILE,
        None::<String>,
        None,
        None::<String>,
        format!(
            "Не передан обязательный исходный файл: {} (роль «{}»).",
            role.title_ru(),
            role.as_str()
        ),
    )
}
