//! Система ошибок и предупреждений, отчёт о проверке импорта.

use crate::model::{DatasetSummary, ImportStatistics};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Критическая ошибка (`Error`) блокирует подтверждение импорта;
/// предупреждение (`Warning`) — не блокирует.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
}

impl Severity {
    pub fn as_str(&self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
        }
    }
}

/// Машиночитаемый тип проблемы.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum IssueCode {
    // Структура файлов и листов
    FileReadError,
    MissingSourceFile,
    UnrecognizedFile,
    DuplicateSourceFile,
    MissingSheet,
    SheetReadError,
    MissingColumn,
    HeaderNotFound,
    // Обязательные значения и форматы
    MissingRequiredValue,
    InvalidYear,
    InvalidCourse,
    InvalidStudentCount,
    InvalidPairCount,
    UnknownPairCount,
    ZeroPairCount,
    InvalidGroupsCount,
    UnknownLoadKind,
    // Группы
    DuplicateGroup,
    UnknownGroupReference,
    UnknownCoalescingGroup,
    // Дисциплины и учебный план
    DuplicateOffering,
    ConflictingOffering,
    UnknownDisciplineCharacteristic,
    DisciplineAttributeConflict,
    PossibleDuplicateDiscipline,
    DisciplineMissingInCurriculum,
    DisciplineNameMismatch,
    // Назначения
    DuplicateAssignment,
    AmbiguousOffering,
    AssignmentConflict,
    MultipleTeachers,
    AmbiguousTeacherChoice,
    OfferingWithoutTeacher,
    OfferingNotFound,
    AssignmentCourseMismatch,
    AssignmentSpecialtyMismatch,
    SpecialtyMissing,
    AssignmentWithoutGroups,
    // Преподаватели
    TeacherNameVariant,
    PossibleDuplicateTeacher,
    UnrecognizedTeacher,
    AmbiguousTeacherSurname,
    // Аудитории
    DuplicateRoom,
    RoomConflict,
    UnknownRoomCharacteristic,
    // Нагрузка и межфайловые связи
    WorkloadWithoutTeacher,
    WorkloadMissingForOffering,
    TeacherMismatchBetweenFiles,
}

impl IssueCode {
    /// Человекочитаемый тип проблемы (на русском языке).
    pub fn title_ru(&self) -> &'static str {
        use IssueCode::*;
        match self {
            FileReadError => "Ошибка чтения файла",
            MissingSourceFile => "Не передан обязательный исходный файл",
            UnrecognizedFile => "Неизвестная структура файла",
            DuplicateSourceFile => "Повторно передан файл той же роли",
            MissingSheet => "Отсутствует обязательный лист",
            SheetReadError => "Не удалось прочитать лист",
            MissingColumn => "Отсутствует обязательный столбец",
            HeaderNotFound => "Не найдена строка заголовков",
            MissingRequiredValue => "Не заполнено обязательное значение",
            InvalidYear => "Некорректный год набора",
            InvalidCourse => "Некорректный курс",
            InvalidStudentCount => "Некорректное количество студентов",
            InvalidPairCount => "Некорректное количество пар",
            UnknownPairCount => "Не удалось определить количество пар",
            ZeroPairCount => "Нулевое количество пар",
            InvalidGroupsCount => "Некорректное количество групп",
            UnknownLoadKind => "Неизвестный вид нагрузки",
            DuplicateGroup => "Повторяющаяся учебная группа",
            UnknownGroupReference => "Группа не найдена в справочнике",
            UnknownCoalescingGroup => "Группа объединения не найдена в справочнике",
            DuplicateOffering => "Повторяющаяся запись дисциплины",
            ConflictingOffering => "Противоречивые повторяющиеся записи дисциплины",
            UnknownDisciplineCharacteristic => "Не указана характеристика дисциплины",
            DisciplineAttributeConflict => "Противоречивые характеристики дисциплины",
            PossibleDuplicateDiscipline => "Возможный дубликат дисциплины",
            DisciplineMissingInCurriculum => "Дисциплина отсутствует в учебном плане",
            DisciplineNameMismatch => "Название дисциплины отличается от учебного плана",
            AssignmentConflict => "Противоречивое назначение преподавателя",
            DuplicateAssignment => "Повторяющаяся строка назначения",
            AmbiguousOffering => "Неоднозначное сопоставление с учебным планом",
            MultipleTeachers => "Указано несколько преподавателей",
            AmbiguousTeacherChoice => "Неоднозначный выбор преподавателя",
            OfferingWithoutTeacher => "У дисциплины не указан преподаватель",
            OfferingNotFound => "Дисциплина назначения не найдена в учебном плане",
            AssignmentCourseMismatch => "Курс в назначении не совпадает со справочником групп",
            AssignmentSpecialtyMismatch => "Специальность в назначении не совпадает с учебным планом",
            SpecialtyMissing => "Не указана специальность в назначении",
            AssignmentWithoutGroups => "Назначение не привязано ни к одной группе",
            TeacherNameVariant => "Вариант написания преподавателя",
            PossibleDuplicateTeacher => "Возможный дубликат преподавателя",
            UnrecognizedTeacher => "Не удалось распознать преподавателя",
            AmbiguousTeacherSurname => "Неоднозначная фамилия преподавателя",
            DuplicateRoom => "Повторяющаяся запись аудитории",
            RoomConflict => "Противоречивые характеристики аудитории",
            UnknownRoomCharacteristic => "Не указана характеристика аудитории",
            WorkloadWithoutTeacher => "Нагрузка без преподавателя",
            WorkloadMissingForOffering => "Не найдена нагрузка для дисциплины",
            TeacherMismatchBetweenFiles => "Расхождение преподавателей между файлами",
        }
    }
}

/// Одна найденная проблема импорта.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Issue {
    pub severity: Severity,
    pub code: IssueCode,
    /// Тип проблемы (человекочитаемое название).
    #[serde(rename = "type")]
    pub problem_type: String,
    pub file: String,
    pub sheet: Option<String>,
    pub row: Option<u32>,
    pub column: Option<String>,
    pub message: String,
}

impl Issue {
    pub fn new(
        severity: Severity,
        code: IssueCode,
        file: impl Into<String>,
        sheet: Option<impl Into<String>>,
        row: Option<u32>,
        column: Option<impl Into<String>>,
        message: impl Into<String>,
    ) -> Self {
        Issue {
            severity,
            code,
            problem_type: code.title_ru().to_string(),
            file: file.into(),
            sheet: sheet.map(Into::into),
            row,
            column: column.map(Into::into),
            message: message.into(),
        }
    }

    pub fn error(
        code: IssueCode,
        file: impl Into<String>,
        sheet: Option<impl Into<String>>,
        row: Option<u32>,
        column: Option<impl Into<String>>,
        message: impl Into<String>,
    ) -> Self {
        Issue::new(Severity::Error, code, file, sheet, row, column, message)
    }

    pub fn warning(
        code: IssueCode,
        file: impl Into<String>,
        sheet: Option<impl Into<String>>,
        row: Option<u32>,
        column: Option<impl Into<String>>,
        message: impl Into<String>,
    ) -> Self {
        Issue::new(Severity::Warning, code, file, sheet, row, column, message)
    }
}

/// Состояние готовности импорта к подтверждению.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReportSummary {
    pub total: usize,
    pub errors: usize,
    pub warnings: usize,
    /// `true`, только если критических ошибок нет.
    pub can_confirm: bool,
}

impl ReportSummary {
    pub fn from_issues(issues: &[Issue]) -> Self {
        let errors = issues.iter().filter(|i| i.severity == Severity::Error).count();
        let warnings = issues.iter().filter(|i| i.severity == Severity::Warning).count();
        ReportSummary {
            total: issues.len(),
            errors,
            warnings,
            can_confirm: errors == 0,
        }
    }
}

/// Подробный отчёт о предварительной проверке импорта.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ImportReport {
    pub summary: ReportSummary,
    pub statistics: ImportStatistics,
    pub issues: Vec<Issue>,
}

impl ImportReport {
    /// Строит отчёт: критические ошибки идут первыми, затем предупреждения.
    pub fn new(mut issues: Vec<Issue>, statistics: ImportStatistics, dataset: &DatasetSummary) -> Self {
        issues.sort_by(|a, b| {
            a.severity
                .cmp(&b.severity)
                .then_with(|| a.file.cmp(&b.file))
                .then_with(|| a.sheet.cmp(&b.sheet))
                .then_with(|| a.row.cmp(&b.row))
                .then_with(|| a.code.cmp(&b.code))
                .then_with(|| a.message.cmp(&b.message))
        });
        let summary = ReportSummary::from_issues(&issues);
        let mut statistics = statistics;
        statistics.dataset = *dataset;
        ImportReport {
            summary,
            statistics,
            issues,
        }
    }

    pub fn errors(&self) -> impl Iterator<Item = &Issue> {
        self.issues.iter().filter(|i| i.severity == Severity::Error)
    }

    pub fn warnings(&self) -> impl Iterator<Item = &Issue> {
        self.issues.iter().filter(|i| i.severity == Severity::Warning)
    }

    /// Количество проблем по кодам (для краткой сводки).
    pub fn counts_by_code(&self) -> BTreeMap<String, usize> {
        let mut map = BTreeMap::new();
        for issue in &self.issues {
            if let Ok(key) = serde_json::to_value(issue.code) {
                if let Some(s) = key.as_str() {
                    *map.entry(s.to_string()).or_insert(0) += 1;
                }
            }
        }
        map
    }
}
