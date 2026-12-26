//! Согласованные структуры импортируемых данных.
//!
//! Все сущности нормализованы и объединены по стабильным ключам, но при этом
//! сохраняют исходные написания (`*_raw`, `name_variants`, `sources`).
//! Неизвестные характеристики представлены как `None` (в JSON — `null`) и
//! никогда не подменяются нулём или другим «значением по умолчанию».

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Ссылка на исходную ячейку/строку таблицы (номер строки — с единицы).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SourceRef {
    pub file: String,
    pub sheet: String,
    pub row: u32,
}

/// Учебная группа (лист «Группы»).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Group {
    pub id: String,
    /// Оригинальное название группы, например `26/КБ 1`.
    pub name: String,
    /// Номер курса, разобранный из `course_raw` (`1 курс` → 1).
    pub course: Option<u32>,
    pub course_raw: String,
    pub specialty: String,
    pub student_count: Option<u32>,
    pub student_count_raw: Option<String>,
    /// Исходный текст объединения групп на онлайн-обучении.
    pub online_coalescing_raw: Option<String>,
    /// Идентификаторы групп, на которые ссылается объединение.
    pub online_coalescing_group_ids: Vec<String>,
    /// Ссылки на группы, которых нет в справочнике (сохранены как есть).
    pub online_coalescing_unresolved: Vec<String>,
    pub sources: Vec<SourceRef>,
}

/// Преподаватель. Одна запись на человека; варианты написания сохранены.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Teacher {
    pub id: String,
    pub full_name: String,
    pub name_variants: Vec<String>,
    pub in_assignments: bool,
    pub in_workload: bool,
    pub sources: Vec<SourceRef>,
}

/// Дисциплина (объединённая по названию сущность).
///
/// Конкретные предложения дисциплины для специальности и курса хранятся
/// в [`Offering`]. Атрибуты уровня дисциплины заполняются только если все
/// известные значения совпадают; при расхождении атрибут остаётся `None`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Discipline {
    pub id: String,
    pub name: String,
    pub name_variants: Vec<String>,
    pub has_computer: Option<bool>,
    pub pairs_per_week: Option<f64>,
    pub pairs_per_week_raw: Vec<String>,
    pub offering_ids: Vec<String>,
    pub sources: Vec<SourceRef>,
}

/// Строка листа «Предметы»: дисциплина для конкретной специальности и курса.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Offering {
    pub id: String,
    pub discipline_id: String,
    pub specialty: String,
    pub course: Option<u32>,
    pub course_raw: String,
    pub has_computer: Option<bool>,
    pub pairs_per_week: Option<f64>,
    pub pairs_per_week_raw: Option<String>,
    /// Текстовый комментарий из столбца «Количество пар в неделю».
    pub pairs_note: Option<String>,
    /// Значение столбца «ОНЛАЙН» (например, `онлайн`, `онлайн 1 из пар`).
    pub online: Option<String>,
    /// Значение столбца «ДЕНЬ Онлайн».
    pub online_day: Option<String>,
    /// Фамилия преподавателя из листа «Предметы» (как в источнике).
    pub teacher_surname_raw: Option<String>,
    pub source: SourceRef,
}

/// Назначение преподавателя на дисциплину для групп (лист «Преподы актуально»).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Assignment {
    pub id: String,
    pub discipline_id: String,
    /// Сопоставленное предложение из листа «Предметы» (если однозначно найдено).
    pub offering_id: Option<String>,
    pub group_ids: Vec<String>,
    /// Названия групп из исходной ячейки, не найденные в справочнике «Группы».
    pub unresolved_groups: Vec<String>,
    pub teacher_ids: Vec<String>,
    /// Исходная строка преподавателей (через запятую или «или»).
    pub teachers_raw: String,
    /// `true`, если в ячейке был вариант «A или B».
    pub alternative_teachers: bool,
    pub specialty_raw: String,
    pub course_raw: String,
    pub subject_raw: String,
    pub groups_raw: String,
    pub sources: Vec<SourceRef>,
}

/// Вид учебной нагрузки (нормализованная категория).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WorkloadKind {
    /// `аудит. нагр.` — аудиторная нагрузка.
    AcademicLoad,
    /// `сам.раб` — самостоятельная работа.
    SelfStudy,
    /// `Учебная практика`.
    Practice,
    /// `Производственная практика`.
    IndustrialPractice,
    /// `Экзамен квалификационный`.
    QualificationExam,
    /// Нераспознанный вид нагрузки (сохранён в `kind_raw`).
    Other,
}

/// Строка учебной нагрузки (листы графика/нагрузки основного файла).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WorkloadItem {
    pub id: String,
    pub discipline_id: Option<String>,
    pub discipline_name: String,
    pub teacher_ids: Vec<String>,
    pub teachers_raw: Option<String>,
    pub kind: WorkloadKind,
    pub kind_raw: String,
    /// Индекс/код из столбца «Индекс» (например, `РПО 11`, `СГ.06`).
    pub index_raw: Option<String>,
    /// Год набора из столбца «Год».
    pub year: Option<u32>,
    pub course: Option<u32>,
    pub course_raw: Option<String>,
    pub groups_count: Option<u32>,
    pub groups_count_raw: Option<String>,
    /// Часы за первый семестр (столбец «Всего семестр (час.)» №1).
    pub hours_sem1: Option<f64>,
    /// Часы за второй семестр (столбец «Всего семестр (час.)» №2).
    pub hours_sem2: Option<f64>,
    /// Итоговые часы (столбец «Итого»).
    pub total_hours: Option<f64>,
    pub source: SourceRef,
}

/// Доступность аудитории по дню недели.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RoomDay {
    pub day: String,
    /// `None` — доступность не указана/не распознана (неизвестна).
    pub available: Option<bool>,
}

/// Аудитория (лист «Кабинеты»).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Room {
    pub id: String,
    pub name: String,
    pub building: Option<String>,
    /// «Количество мест с компьютерами»; `None`, если не указано/не распознано.
    pub capacity: Option<u32>,
    pub capacity_raw: Option<String>,
    /// «Мощность компьютеров» (например, `обычные`, `дизайнеры`); `None` — неизвестно.
    pub computers_power: Option<String>,
    pub floor: Option<String>,
    pub shift1_available: Option<bool>,
    pub shift2_available: Option<bool>,
    pub days: Vec<RoomDay>,
    pub sources: Vec<SourceRef>,
}

/// Полный нормализованный набор данных, подготовленный импортом.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Dataset {
    pub groups: Vec<Group>,
    pub teachers: Vec<Teacher>,
    pub disciplines: Vec<Discipline>,
    pub offerings: Vec<Offering>,
    pub rooms: Vec<Room>,
    pub assignments: Vec<Assignment>,
    pub workload: Vec<WorkloadItem>,
}

impl Dataset {
    /// Краткая сводка по количеству сущностей.
    pub fn summary(&self) -> DatasetSummary {
        DatasetSummary {
            groups: self.groups.len(),
            teachers: self.teachers.len(),
            disciplines: self.disciplines.len(),
            offerings: self.offerings.len(),
            rooms: self.rooms.len(),
            assignments: self.assignments.len(),
            workload: self.workload.len(),
        }
    }

    /// Набор не содержит ни одной сущности (например, файлы состояли только
    /// из строк заголовков).
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
            && self.teachers.is_empty()
            && self.disciplines.is_empty()
            && self.offerings.is_empty()
            && self.rooms.is_empty()
            && self.assignments.is_empty()
            && self.workload.is_empty()
    }
}

/// Сводка по составу набора данных (используется в отчёте и ответах API).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct DatasetSummary {
    pub groups: usize,
    pub teachers: usize,
    pub disciplines: usize,
    pub offerings: usize,
    pub rooms: usize,
    pub assignments: usize,
    pub workload: usize,
}

/// Характеристика импортируемого файла для отчёта.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FileStatistics {
    pub file: String,
    /// `xlsx`, `ods` или `unknown`.
    pub format: String,
    /// Роль файла: `main` (основной) или `additional` (дополнительный).
    pub role: String,
    pub sheets_read: Vec<String>,
    pub sheets_skipped: Vec<String>,
}

/// Подробная статистика импорта для отчёта.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct ImportStatistics {
    pub files: Vec<FileStatistics>,
    pub dataset: DatasetSummary,
    /// Количество записей, прочитанных из каждого использованного листа.
    pub rows_read: BTreeMap<String, usize>,
}
