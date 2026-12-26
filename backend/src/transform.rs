//! Этап 2: преобразование прочитанных листов в нормализованный [`Dataset`].
//!
//! Здесь выполняется только нормализация, объединение и первичные проверки
//! значений. Модуль не паникует на неожиданной структуре: отсутствие листа,
//! столбца, заголовка или некорректное значение превращается в [`Issue`].
//!
//! Порядок обработки (он же определяет детерминированные идентификаторы):
//! 1. дополнительный файл: `Группы` → `Предметы` → `Преподы актуально` → `Кабинеты`;
//! 2. основной файл: листы нагрузки → необязательный лист `нагрузка на 2 сем. 3 курс РПО`
//!    → `Кабинеты 26-27`;
//! 3. межфайловые проверки (покрытие нагрузки, расхождение преподавателей).

use crate::model::*;
use crate::normalize::*;
use crate::reader::SheetData;
use crate::report::{Issue, IssueCode};
use crate::sheet::{clean_cell, find_columns_where, number_cell};
use crate::source::{LoadedWorkbook, ReadStage, SourceRole};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Обязательные листы нагрузки основного файла «Расписание для ГПТ».
pub const MAIN_LOAD_SHEETS: [&str; 5] = [
    "РПО (КБ, ИИ) (2026)",
    "Общеобраз",
    "РПО (КБ, ИИ)",
    "ДИЗ (КГД, Реклама)",
    "Реклама",
];

/// Необязательный лист нагрузки основного файла.
pub const OPTIONAL_LOAD_SHEET: &str = "нагрузка на 2 сем. 3 курс РПО";

/// Лист аудиторий основного файла.
pub const MAIN_ROOM_SHEET: &str = "Кабинеты 26-27";

/// Обязательные листы дополнительного файла.
pub const ADDITIONAL_REQUIRED_SHEETS: [&str; 4] = ["Группы", "Предметы", "Преподы актуально", "Кабинеты"];

/// Результат этапа преобразования.
#[derive(Debug, Clone, Default)]
pub struct TransformOutput {
    pub dataset: Dataset,
    pub issues: Vec<Issue>,
    /// Статистика по файлам и прочитанным строкам (сводка по dataset
    /// подставляется при формировании отчёта).
    pub statistics: ImportStatistics,
}

#[derive(Debug, Clone, Default)]
struct Counters {
    group: usize,
    teacher: usize,
    discipline: usize,
    offering: usize,
    assignment: usize,
    workload: usize,
    room: usize,
}

/// Контекст возникновения проблемы (файл/лист/строка/столбец).
#[derive(Debug, Clone)]
struct Ctx {
    file: String,
    sheet: &'static str,
    row: u32,
    column: &'static str,
}

/// Этап 2 целиком.
pub fn transform(read: &ReadStage) -> TransformOutput {
    let mut builder = Builder::new(read);
    if let Some(wb) = read.sources.additional.as_ref() {
        builder.parse_additional(wb);
    }
    if let Some(wb) = read.sources.main.as_ref() {
        builder.parse_main(wb);
    }
    builder.cross_checks();

    let files = builder.file_statistics(read);
    TransformOutput {
        dataset: builder.dataset,
        issues: builder.issues,
        statistics: ImportStatistics {
            files,
            dataset: DatasetSummary::default(),
            rows_read: builder.rows_read,
        },
    }
}

/// Открывает лист книги; при отсутствии/ошибке чтения добавляет критическую
/// ошибку и возвращает `None`.
fn open_sheet<'a>(
    wb: &'a LoadedWorkbook,
    sheet_name: &str,
    issues: &mut Vec<Issue>,
) -> Option<&'a SheetData> {
    let file = wb.file_name.as_str();
    match wb.workbook.sheet(sheet_name) {
        None => {
            issues.push(Issue::error(
                IssueCode::MissingSheet,
                file,
                Some(sheet_name),
                None::<u32>,
                None::<&str>,
                format!(
                    "В файле «{}» (роль «{}») отсутствует обязательный лист «{}». Ожидаемые листы файла: {}.",
                    file,
                    wb.role.as_str(),
                    sheet_name,
                    wb.workbook.sheet_names().join(", ")
                ),
            ));
            None
        }
        Some(sheet) => match sheet.data() {
            Ok(data) => Some(data),
            Err(message) => {
                issues.push(Issue::error(
                    IssueCode::SheetReadError,
                    file,
                    Some(sheet.name.as_str()),
                    None::<u32>,
                    None::<&str>,
                    format!(
                        "Не удалось прочитать лист «{}» файла «{}»: {}",
                        sheet.name, file, message
                    ),
                ));
                None
            }
        },
    }
}

/// Первая (по возрастанию номера столбца) ячейка заголовка, удовлетворяющая
/// предикату. Возвращает `(строка заголовка, столбец)`; индексы 0-based.
fn first_col(sheet: &SheetData, pred: impl FnMut(&str) -> bool) -> Option<(usize, usize)> {
    find_columns_where(sheet, pred).into_iter().next()
}

/// Предикат столбца «Курс»: подходит и `курс`, и `1 курс`, и `2 курс`.
fn is_course_header(key: &str) -> bool {
    if key == "курс" {
        return true;
    }
    let mut parts = key.split_whitespace();
    let first = parts.next().unwrap_or("");
    let second = parts.next().unwrap_or("");
    let rest = parts.next();
    rest.is_none()
        && second == "курс"
        && !first.is_empty()
        && first.chars().all(|c| c.is_ascii_digit())
}

fn leading_u32(s: &str) -> Option<u32> {
    let t = s.trim_start();
    let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse::<u32>().ok()
    }
}

fn push_unique_source(sources: &mut Vec<SourceRef>, source: SourceRef) {
    if !sources.contains(&source) {
        sources.push(source);
    }
}

fn clean(raw: &str) -> String {
    clean_text(raw)
}

fn ordered_pair(a: &str, b: &str) -> (String, String) {
    if a <= b {
        (a.to_string(), b.to_string())
    } else {
        (b.to_string(), a.to_string())
    }
}

fn tokens_of(s: &str) -> Vec<String> {
    fold(s).split_whitespace().map(|t| t.to_string()).collect()
}

/// Одно имя является префиксом другого по словам, причём короткое имя
/// содержит не более двух слов (фамилия или фамилия+имя). Возвращает
/// `Some(true)`, если длиннее новое имя `a`.
fn prefix_relation(a: &[String], b: &[String]) -> Option<bool> {
    // `a` — новое имя, `b` — уже сохранённое. true, если длиннее новое `a`.
    let (short, long, new_longer) = if a.len() <= b.len() {
        (a, b, false)
    } else {
        (b, a, true)
    };
    if short.is_empty() || short.len() > 2 || long.len() <= short.len() {
        return None;
    }
    if short.iter().zip(long.iter()).all(|(x, y)| x == y) {
        Some(new_longer)
    } else {
        None
    }
}

/// Похожесть ФИО, при которой записи НЕ объединяются, а выдаётся
/// предупреждение о возможном дубликате (описка в фамилии/имени, вариант
/// фамилии через дефис и т.п.).
fn similar_teacher(a: &[String], b_full: &str) -> bool {
    let b_owned = tokens_of(b_full);
    let b: Vec<&str> = b_owned.iter().map(|s| s.as_str()).collect();
    let a: Vec<&str> = a.iter().map(|s| s.as_str()).collect();
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let (sa, sb) = (a[0], b[0]);
    let surname_eq = sa == sb;
    let surname_sim = sa.split('-').any(|p| p == sb)
        || sb.split('-').any(|p| p == sa)
        || levenshtein(sa, sb) <= 1;
    if !(surname_eq || surname_sim) {
        return false;
    }
    if a.len() >= 2 && b.len() >= 2 {
        let (fa, fb) = (a[1], b[1]);
        fa == fb || levenshtein(fa, fb) <= 1
    } else {
        // Односложные варианты (только фамилия): фамилии должны реально
        // различаться, но быть похожими (иначе это точное совпадение ключа).
        surname_sim && !(surname_eq && a.len() == b.len())
    }
}

fn similar_discipline(a: &str, b: &str) -> bool {
    if a == b {
        return false;
    }
    let min_len = a.chars().count().min(b.chars().count());
    let d = levenshtein(a, b);
    (d == 1 && min_len >= 4) || (d == 2 && min_len >= 6)
}

/// Вид учебной нагрузки: по значению столбца «Виды учебной нагрузки», а если
/// он пуст — по названию дисциплины (практики и квалификационный экзамен).
fn classify_workload_kind(kind_raw: &str, discipline: &str) -> (WorkloadKind, bool) {
    let k = name_key(kind_raw);
    let by_kind = match k.as_str() {
        "" => None,
        s if s.starts_with("аудит") => Some(WorkloadKind::AcademicLoad),
        s if s.starts_with("сам") => Some(WorkloadKind::SelfStudy),
        s if s.starts_with("учебная практика") => Some(WorkloadKind::Practice),
        s if s.starts_with("производственная практика") => Some(WorkloadKind::IndustrialPractice),
        s if s.starts_with("экзамен квалификационный") || s.starts_with("квалификационный экзамен") => {
            Some(WorkloadKind::QualificationExam)
        }
        _ => None,
    };
    if let Some(kind) = by_kind {
        return (kind, false);
    }
    if k.is_empty() {
        let d = name_key(discipline);
        let by_name = if d == "учебная практика" || d.ends_with(" учебная практика") {
            Some(WorkloadKind::Practice)
        } else if d == "производственная практика" || d.ends_with(" производственная практика") {
            Some(WorkloadKind::IndustrialPractice)
        } else if d.starts_with("экзамен квалификационный") || d.starts_with("квалификационный экзамен") {
            Some(WorkloadKind::QualificationExam)
        } else {
            None
        };
        if let Some(kind) = by_name {
            return (kind, false);
        }
    }
    (WorkloadKind::Other, true)
}

/// Токены-маркеры отсутствия преподавателя, которые не считаются ошибкой
/// распознавания.
fn is_absence_marker(fragment: &str) -> bool {
    let f = fold(&clean_text(fragment));
    matches!(f.as_str(), "" | "нет" | "н" | "н/д" | "hh" | "доп" | "-" | "?" | "онлайн")
}

#[derive(Default)]
struct TeachersIndex {
    by_key: HashMap<String, usize>,
    warned_similar: HashSet<(String, String)>,
    warned_variant: HashSet<(usize, String)>,
}

#[derive(Default)]
struct DisciplinesIndex {
    by_key: HashMap<String, usize>,
    warned_similar: HashSet<(String, String)>,
}

struct Builder {
    dataset: Dataset,
    issues: Vec<Issue>,
    counters: Counters,
    school: TeachersIndex,
    disciplines: DisciplinesIndex,
    group_by_key: HashMap<String, usize>,
    group_by_compact: HashMap<String, usize>,
    offering_by_key: HashMap<(String, String, Option<u32>), usize>,
    room_by_key: HashMap<String, usize>,
    rows_read: BTreeMap<String, usize>,
    additional_file: Option<String>,
    main_file: Option<String>,
}

impl Builder {
    fn new(read: &ReadStage) -> Self {
        Builder {
            dataset: Dataset::default(),
            issues: Vec::new(),
            counters: Counters::default(),
            school: TeachersIndex::default(),
            disciplines: DisciplinesIndex::default(),
            group_by_key: HashMap::new(),
            group_by_compact: HashMap::new(),
            offering_by_key: HashMap::new(),
            room_by_key: HashMap::new(),
            rows_read: BTreeMap::new(),
            additional_file: read.sources.additional_file().map(|s| s.to_string()),
            main_file: read.sources.main_file().map(|s| s.to_string()),
        }
    }

    fn file_statistics(&self, read: &ReadStage) -> Vec<FileStatistics> {
        let mut out = Vec::new();
        for loaded in [read.sources.main.as_ref(), read.sources.additional.as_ref()]
            .into_iter()
            .flatten()
        {
            out.push(FileStatistics {
                file: loaded.file_name.clone(),
                format: loaded.workbook.format.as_str().to_string(),
                role: loaded.role.as_str().to_string(),
                sheets_read: loaded.workbook.sheet_names(),
                sheets_skipped: loaded.workbook.skipped_sheets.clone(),
            });
        }
        out
    }

    fn bump_rows(&mut self, sheet: &str, rows: usize) {
        *self.rows_read.entry(sheet.to_string()).or_insert(0) += rows;
    }

    fn warn(&mut self, code: IssueCode, ctx: &Ctx, message: impl Into<String>) {
        self.issues.push(Issue::warning(
            code,
            ctx.file.as_str(),
            Some(ctx.sheet),
            Some(ctx.row),
            Some(ctx.column),
            message,
        ));
    }

    fn error(&mut self, code: IssueCode, ctx: &Ctx, message: impl Into<String>) {
        self.issues.push(Issue::error(
            code,
            ctx.file.as_str(),
            Some(ctx.sheet),
            Some(ctx.row),
            Some(ctx.column),
            message,
        ));
    }

    fn column_missing(&mut self, file: &str, sheet: &str, column: &str, row_hint: Option<u32>) {
        self.issues.push(Issue::error(
            IssueCode::MissingColumn,
            file,
            Some(sheet),
            row_hint,
            Some(column),
            format!(
                "На листе «{}» файла «{}» не найден обязательный столбец «{}» (заголовок искался в первых строках листа).",
                sheet, file, column
            ),
        ));
    }

    fn header_not_found(&mut self, file: &str, sheet: &str, expected: &str) {
        self.issues.push(Issue::error(
            IssueCode::HeaderNotFound,
            file,
            Some(sheet),
            None::<u32>,
            None::<&str>,
            format!(
                "На листе «{}» файла «{}» не найдена строка заголовков: не обнаружены ожидаемые столбцы ({}).",
                sheet, file, expected
            ),
        ));
    }

    // ------------------------------------------------------------------
    // Преподаватели
    // ------------------------------------------------------------------

    fn register_teacher(
        &mut self,
        raw_name: &str,
        in_assignments: bool,
        in_workload: bool,
        ctx: &Ctx,
    ) -> Option<String> {
        let raw = clean(raw_name);
        let key = name_key(&raw);
        if key.is_empty() {
            return None;
        }
        let tokens = tokens_of(&raw);
        let source = SourceRef {
            file: ctx.file.clone(),
            sheet: ctx.sheet.to_string(),
            row: ctx.row,
        };

        if let Some(&idx) = self.school.by_key.get(&key) {
            let id = self.dataset.teachers[idx].id.clone();
            self.note_teacher(idx, &raw, &source, in_assignments, in_workload, ctx, false);
            return Some(id);
        }

        // Поиск «короткого» варианта (только фамилия / фамилия+имя).
        let mut prefix_hits: Vec<(usize, bool)> = Vec::new();
        for (idx, t) in self.dataset.teachers.iter().enumerate() {
            let et = tokens_of(&t.full_name);
            if let Some(new_longer) = prefix_relation(&tokens, &et) {
                prefix_hits.push((idx, new_longer));
            }
        }

        if prefix_hits.len() == 1 {
            let (idx, new_longer) = prefix_hits[0];
            let old_name = self.dataset.teachers[idx].full_name.clone();
            if new_longer && tokens.len() > old_name.split_whitespace().count() {
                self.school.by_key.remove(&name_key(&old_name));
                self.dataset.teachers[idx].full_name = raw.clone();
                self.school.by_key.insert(key.clone(), idx);
            }
            let id = self.dataset.teachers[idx].id.clone();
            self.note_teacher(idx, &raw, &source, in_assignments, in_workload, ctx, true);
            return Some(id);
        }

        let ambiguous: HashSet<usize> = if prefix_hits.len() > 1 {
            let names: Vec<String> = prefix_hits
                .iter()
                .map(|(i, _)| format!("«{}»", self.dataset.teachers[*i].full_name))
                .collect();
            self.error(
                IssueCode::AmbiguousTeacherSurname,
                ctx,
                format!(
                    "Написание преподавателя «{}» неоднозначно: ему соответствуют несколько человек ({}). Запись сохранена отдельно; требуется уточнение в источнике.",
                    raw,
                    names.join(", ")
                ),
            );
            prefix_hits.iter().map(|(i, _)| *i).collect()
        } else {
            HashSet::new()
        };

        // Похожие, но не объединяемые записи (опечатки, варианты фамилии).
        for idx in 0..self.dataset.teachers.len() {
            if ambiguous.contains(&idx) {
                continue;
            }
            let existing_full = self.dataset.teachers[idx].full_name.clone();
            if similar_teacher(&tokens, &existing_full) {
                let existing_key = name_key(&existing_full);
                let pair = ordered_pair(&existing_key, &key);
                if self.school.warned_similar.insert(pair) {
                    let existing_id = self.dataset.teachers[idx].id.clone();
                    self.warn(
                        IssueCode::PossibleDuplicateTeacher,
                        ctx,
                        format!(
                            "Преподаватель «{}» похож на уже добавленного преподавателя «{}» ({}), но написания различаются. Автоматически записи не объединены — проверьте, один ли это человек.",
                            raw, existing_full, existing_id
                        ),
                    );
                }
            }
        }

        let id = format!("teacher-{}", self.counters.teacher + 1);
        self.counters.teacher += 1;
        let idx = self.dataset.teachers.len();
        self.dataset.teachers.push(Teacher {
            id: id.clone(),
            full_name: raw.clone(),
            name_variants: vec![raw],
            in_assignments,
            in_workload,
            sources: vec![source],
        });
        self.school.by_key.insert(key, idx);
        Some(id)
    }

    #[allow(clippy::too_many_arguments)]
    fn note_teacher(
        &mut self,
        idx: usize,
        raw: &str,
        source: &SourceRef,
        in_assignments: bool,
        in_workload: bool,
        ctx: &Ctx,
        merged_prefix: bool,
    ) {
        let key = name_key(raw);
        let teacher = &mut self.dataset.teachers[idx];
        teacher.in_assignments |= in_assignments;
        teacher.in_workload |= in_workload;
        let variant_known = key == name_key(&teacher.full_name)
            || teacher.name_variants.iter().any(|v| name_key(v) == key);
        if !variant_known {
            teacher.name_variants.push(raw.to_string());
        }
        push_unique_source(&mut teacher.sources, source.clone());
        let teacher_name = teacher.full_name.clone();
        let teacher_id = teacher.id.clone();

        if merged_prefix && !variant_known && self.school.warned_variant.insert((idx, key)) {
            self.warn(
                IssueCode::TeacherNameVariant,
                ctx,
                format!(
                    "Написание «{}» объединено с преподавателем «{}» ({}): совпадают фамилия и имя, отличается только полнота или вариант написания ФИО. Исходное написание сохранено в списке вариантов.",
                    raw, teacher_name, teacher_id
                ),
            );
        }
    }

    // ------------------------------------------------------------------
    // Дисциплины
    // ------------------------------------------------------------------

    fn get_or_create_discipline(&mut self, raw_name: &str, ctx: &Ctx) -> Option<String> {
        let raw = clean(raw_name);
        let key = name_key(&raw);
        if key.is_empty() {
            return None;
        }
        let source = SourceRef {
            file: ctx.file.clone(),
            sheet: ctx.sheet.to_string(),
            row: ctx.row,
        };
        if let Some(&idx) = self.disciplines.by_key.get(&key) {
            let d = &mut self.dataset.disciplines[idx];
            if !d.name_variants.iter().any(|v| name_key(v) == key) {
                d.name_variants.push(raw);
            }
            push_unique_source(&mut d.sources, source);
            return Some(d.id.clone());
        }

        // Предупреждения о похожих названиях (без объединения).
        let mut warnings: Vec<(IssueCode, String)> = Vec::new();
        for other in &self.dataset.disciplines {
            let other_key = name_key(&other.name);
            if similar_discipline(&key, &other_key) {
                let pair = ordered_pair(&key, &other_key);
                if self.disciplines.warned_similar.insert(pair) {
                    warnings.push((
                        IssueCode::PossibleDuplicateDiscipline,
                        format!(
                            "Название дисциплины «{}» похоже на уже добавленную дисциплину «{}» ({}), но не совпадает с ней. Автоматически записи не объединены — проверьте, не дубликат ли это.",
                            raw, other.name, other.id
                        ),
                    ));
                }
            }
        }
        for (code, message) in warnings {
            self.warn(code, ctx, message);
        }

        let id = format!("disc-{}", self.counters.discipline + 1);
        self.counters.discipline += 1;
        let idx = self.dataset.disciplines.len();
        self.dataset.disciplines.push(Discipline {
            id: id.clone(),
            name: raw.clone(),
            name_variants: vec![raw],
            has_computer: None,
            pairs_per_week: None,
            pairs_per_week_raw: Vec::new(),
            offering_ids: Vec::new(),
            sources: vec![source],
        });
        self.disciplines.by_key.insert(key, idx);
        Some(id)
    }

    fn discipline_name(&self, discipline_id: &str) -> String {
        self.dataset
            .disciplines
            .iter()
            .find(|d| d.id == discipline_id)
            .map(|d| d.name.clone())
            .unwrap_or_else(|| discipline_id.to_string())
    }

    fn discipline_key(&self, discipline_id: &str) -> String {
        self.dataset
            .disciplines
            .iter()
            .find(|d| d.id == discipline_id)
            .map(|d| name_key(&d.name))
            .unwrap_or_default()
    }

    // ------------------------------------------------------------------
    // Дополнительный файл
    // ------------------------------------------------------------------

    fn parse_additional(&mut self, wb: &LoadedWorkbook) {
        let file = wb.file_name.as_str();
        for name in ADDITIONAL_REQUIRED_SHEETS {
            let sheet = open_sheet(wb, name, &mut self.issues);
            match (name, sheet) {
                ("Группы", Some(sh)) => self.parse_groups(file, sh),
                ("Предметы", Some(sh)) => self.parse_offerings(file, sh),
                ("Преподы актуально", Some(sh)) => self.parse_assignments(file, sh),
                ("Кабинеты", Some(sh)) => self.parse_rooms_additional(file, sh),
                _ => {}
            }
        }
    }

    fn parse_groups(&mut self, file: &str, sheet: &SheetData) {
        const SH: &str = "Группы";
        let course_col = first_col(sheet, |k| k == "курс");
        let name_col = first_col(sheet, |k| k == "номер группы");
        let spec_col = first_col(sheet, |k| k == "специальность");
        let students_col = first_col(sheet, |k| k == "количество студентов");
        let coalescing_col = first_col(sheet, |k| k == "совмещение на онлайн");

        let mut missing = 0usize;
        if course_col.is_none() {
            self.column_missing(file, SH, "Курс", None);
            missing += 1;
        }
        if name_col.is_none() {
            self.column_missing(file, SH, "Номер группы", None);
            missing += 1;
        }
        if spec_col.is_none() {
            self.column_missing(file, SH, "Специальность", None);
            missing += 1;
        }
        if students_col.is_none() {
            self.column_missing(file, SH, "Количество студентов", None);
            missing += 1;
        }
        let (Some((c_course_row, c_course)), Some((c_name_row, c_name)), Some((c_spec_row, c_spec)), Some((c_stud_row, c_stud))) =
            (course_col, name_col, spec_col, students_col)
        else {
            if missing >= 4 {
                self.header_not_found(file, SH, "Курс, Номер группы, Специальность, Количество студентов");
            }
            return;
        };
        let header_row = c_course_row.max(c_name_row).max(c_spec_row).max(c_stud_row);
        let c_coal = coalescing_col.map(|(_, c)| c);

        let mut created_groups: Vec<(String, SourceRef, String)> = Vec::new();
        let mut rows_read = 0usize;
        for row in (header_row + 1)..sheet.row_count() {
            let name = clean_cell(sheet, row, c_name);
            let course_raw = clean_cell(sheet, row, c_course);
            let spec = clean_cell(sheet, row, c_spec);
            let stud_raw = clean_cell(sheet, row, c_stud);
            let coal_raw = c_coal.map(|c| clean_cell(sheet, row, c)).unwrap_or_default();
            if name.is_empty() && course_raw.is_empty() && spec.is_empty() && stud_raw.is_empty() && coal_raw.is_empty() {
                continue; // пустая строка
            }
            rows_read += 1;
            let row_num = row as u32 + 1;
            let base = Ctx {
                file: file.to_string(),
                sheet: SH,
                row: row_num,
                column: "Номер группы",
            };
            if name.is_empty() {
                self.error(
                    IssueCode::MissingRequiredValue,
                    &base,
                    format!("Не заполнено название группы (столбец «Номер группы», строка {}). Строка пропущена.", row_num),
                );
                continue;
            }
            let key = group_key(&name);
            if self.group_by_key.contains_key(&key) {
                let existing_idx = self.group_by_key[&key];
                let existing = self.dataset.groups[existing_idx].clone();
                let same = existing.course_raw == course_raw
                    && existing.specialty == spec
                    && existing.student_count_raw.as_deref() == Some(stud_raw.as_str())
                    && existing.online_coalescing_raw.as_deref().unwrap_or("") == coal_raw;
                if same {
                    let src = SourceRef { file: file.to_string(), sheet: SH.to_string(), row: row_num };
                    push_unique_source(&mut self.dataset.groups[existing_idx].sources, src);
                    self.warn(
                        IssueCode::DuplicateGroup,
                        &base,
                        format!("Группа «{}» повторно указана в строке {} с теми же данными; дубликат объединён с первой записью.", name, row_num),
                    );
                } else {
                    self.error(
                        IssueCode::DuplicateGroup,
                        &base,
                        format!(
                            "Группа «{}» повторно указана в строке {} с отличающимися данными (первая запись — строка {}). Автоматическое объединение невозможно; исправьте источник.",
                            name, row_num, existing.sources.first().map(|s| s.row).unwrap_or(0)
                        ),
                    );
                }
                continue;
            }
            // Курс.
            let course = parse_course(&course_raw);
            if course_raw.is_empty() {
                self.error(
                    IssueCode::MissingRequiredValue,
                    &Ctx { column: "Курс", ..base.clone() },
                    format!("Для группы «{}» (строка {}) не указан курс.", name, row_num),
                );
            } else if course.is_none() {
                self.error(
                    IssueCode::InvalidCourse,
                    &Ctx { column: "Курс", ..base.clone() },
                    format!("Для группы «{}» (строка {}) не удалось распознать курс из значения «{}».", name, row_num, course_raw),
                );
            }
            // Специальность.
            if spec.is_empty() {
                self.error(
                    IssueCode::MissingRequiredValue,
                    &Ctx { column: "Специальность", ..base.clone() },
                    format!("Для группы «{}» (строка {}) не указана специальность.", name, row_num),
                );
            }
            // Количество студентов.
            let mut student_count: Option<u32> = None;
            if stud_raw.is_empty() {
                self.error(
                    IssueCode::MissingRequiredValue,
                    &Ctx { column: "Количество студентов", ..base.clone() },
                    format!("Для группы «{}» (строка {}) не указано количество студентов.", name, row_num),
                );
            } else {
                match parse_number(&stud_raw) {
                    Some(n) if n >= 0.0 && n.fract() == 0.0 && n <= 100_000.0 => {
                        student_count = Some(n as u32);
                    }
                    _ => {
                        self.error(
                            IssueCode::InvalidStudentCount,
                            &Ctx { column: "Количество студентов", ..base.clone() },
                            format!(
                                "Для группы «{}» (строка {}) некорректное количество студентов «{}»: ожидается целое неотрицательное число.",
                                name, row_num, stud_raw
                            ),
                        );
                    }
                }
            }
            let id = format!("group-{}", self.counters.group + 1);
            self.counters.group += 1;
            let src = SourceRef { file: file.to_string(), sheet: SH.to_string(), row: row_num };
            let group = Group {
                id: id.clone(),
                name: name.clone(),
                course,
                course_raw: course_raw.clone(),
                specialty: spec,
                student_count,
                student_count_raw: if stud_raw.is_empty() { None } else { Some(stud_raw) },
                online_coalescing_raw: if coal_raw.is_empty() { None } else { Some(coal_raw.clone()) },
                online_coalescing_group_ids: Vec::new(),
                online_coalescing_unresolved: Vec::new(),
                sources: vec![src.clone()],
            };
            let idx = self.dataset.groups.len();
            self.dataset.groups.push(group);
            self.group_by_key.insert(key, idx);
            self.group_by_compact.insert(group_compact_key(&name), idx);
            created_groups.push((name, src, coal_raw));
        }
        self.bump_rows(SH, rows_read);

        // Разрешение ссылок объединения на онлайн-обучении (после чтения всех групп).
        for (name, src, coal_raw) in created_groups {
            if coal_raw.is_empty() {
                continue;
            }
            let refs = split_group_refs(&coal_raw);
            let mut ids = Vec::new();
            let mut unresolved = Vec::new();
            let mut warns = Vec::new();
            for r in refs {
                if let Some(&idx) = self.group_by_key.get(&group_key(&r)).or_else(|| self.group_by_compact.get(&group_compact_key(&r))) {
                    let gid = self.dataset.groups[idx].id.clone();
                    if !ids.contains(&gid) {
                        ids.push(gid);
                    }
                } else {
                    warns.push(r.clone());
                    if !unresolved.iter().any(|u: &String| group_key(u) == group_key(&r)) {
                        unresolved.push(r);
                    }
                }
            }
            for r in warns {
                self.issues.push(Issue::warning(
                    IssueCode::UnknownCoalescingGroup,
                    file,
                    Some(SH),
                    Some(src.row),
                    Some("Совмещение на онлайн"),
                    format!(
                        "Для группы «{}» (строка {}) в объединении на онлайн указана группа «{}», которой нет в справочнике «Группы». Ссылка сохранена как неразрешённая.",
                        name, src.row, r
                    ),
                ));
            }
            if let Some(&idx) = self.group_by_key.get(&group_key(&name)) {
                let g = &mut self.dataset.groups[idx];
                g.online_coalescing_group_ids = ids;
                g.online_coalescing_unresolved = unresolved;
            }
        }
    }

    fn parse_offerings(&mut self, file: &str, sheet: &SheetData) {
        const SH: &str = "Предметы";
        let spec_col = first_col(sheet, |k| k == "специальность");
        let course_col = first_col(sheet, is_course_header);
        let subject_col = first_col(sheet, |k| k == "предмет");
        let computer_col = first_col(sheet, |k| k == "наличие компьютера");
        let pairs_col = first_col(sheet, |k| k.contains("количество пар в неделю") && k.contains("куг"));
        let note_col = first_col(sheet, |k| k == "количество пар в неделю");
        let online_col = first_col(sheet, |k| k == "онлайн");
        let online_day_col = first_col(sheet, |k| k == "день онлайн");
        let teacher_col = first_col(sheet, |k| k == "фамилия преподавателя");

        let mut missing = 0usize;
        let mut header_rows: Vec<usize> = Vec::new();
        macro_rules! need {
            ($opt:expr, $label:expr) => {
                match $opt {
                    Some((r, c)) => {
                        header_rows.push(r);
                        Some(c)
                    }
                    None => {
                        self.column_missing(file, SH, $label, None);
                        missing += 1;
                        None
                    }
                }
            };
        }
        let c_spec = need!(spec_col, "Специальность");
        let c_course = need!(course_col, "1 курс");
        let c_subject = need!(subject_col, "Предмет");
        let c_computer = need!(computer_col, "Наличие компьютера");
        let c_pairs = need!(pairs_col, "Количество пар в неделю (по КУГу)");
        for opt in [note_col, online_col, online_day_col, teacher_col].into_iter().flatten() {
            header_rows.push(opt.0);
        }
        let (Some(c_spec), Some(c_course), Some(c_subject), Some(c_computer), Some(c_pairs)) =
            (c_spec, c_course, c_subject, c_computer, c_pairs)
        else {
            if missing >= 5 {
                self.header_not_found(file, SH, "Специальность, 1 курс, Предмет, Наличие компьютера, Количество пар в неделю (по КУГу)");
            }
            return;
        };
        let header_row = header_rows.into_iter().max().unwrap_or(0);
        let c_note = note_col.map(|(_, c)| c);
        let c_online = online_col.map(|(_, c)| c);
        let c_online_day = online_day_col.map(|(_, c)| c);
        let c_teacher = teacher_col.map(|(_, c)| c);
        let first_data_row = header_row + 1;
        let header_row_num = header_row as u32 + 1;

        let mut rows_read = 0usize;
        let mut all_cols: Vec<usize> = vec![c_spec, c_course, c_subject, c_computer, c_pairs];
        all_cols.extend([c_note, c_online, c_online_day, c_teacher].into_iter().flatten());

        for row in first_data_row..sheet.row_count() {
            if all_cols.iter().all(|&c| clean_cell(sheet, row, c).is_empty()) {
                continue; // пустая строка
            }
            rows_read += 1;
            let row_num = row as u32 + 1;
            let base = Ctx { file: file.to_string(), sheet: SH, row: row_num, column: "Предмет" };

            let spec_raw = clean_cell(sheet, row, c_spec);
            let course_raw = clean_cell(sheet, row, c_course);
            let subject_raw = clean_cell(sheet, row, c_subject);

            let mut fatal = false;
            if spec_raw.is_empty() {
                self.error(IssueCode::MissingRequiredValue, &Ctx { column: "Специальность", ..base.clone() },
                    format!("В строке {} листа «Предметы» не заполнена специальность. Строка пропущена.", row_num));
                fatal = true;
            }
            let course = parse_course(&course_raw);
            if course_raw.is_empty() {
                self.error(IssueCode::MissingRequiredValue, &Ctx { column: "1 курс", ..base.clone() },
                    format!("В строке {} листа «Предметы» не заполнен курс. Строка пропущена.", row_num));
                fatal = true;
            } else if course.is_none() {
                self.error(IssueCode::InvalidCourse, &Ctx { column: "1 курс", ..base.clone() },
                    format!("В строке {} листа «Предметы» не удалось распознать курс из значения «{}». Строка пропущена.", row_num, course_raw));
                fatal = true;
            }
            if name_key(&subject_raw).is_empty() {
                self.error(IssueCode::MissingRequiredValue, &base,
                    format!("В строке {} листа «Предметы» не заполнено название дисциплины (столбец «Предмет»). Строка пропущена.", row_num));
                fatal = true;
            }
            if fatal {
                continue;
            }
            let (Some(course), Some(disc_id)) = (course, self.get_or_create_discipline(&subject_raw, &base)) else {
                continue;
            };

            // Наличие компьютера.
            let computer_raw = clean_cell(sheet, row, c_computer);
            let has_computer = parse_bool_ru(&computer_raw);
            if has_computer.is_none() {
                let what = if computer_raw.is_empty() {
                    "не указано наличие компьютера".to_string()
                } else {
                    format!("значение «{}» не распознано как «да»/«нет»", computer_raw)
                };
                self.warn(IssueCode::UnknownDisciplineCharacteristic, &Ctx { column: "Наличие компьютера", ..base.clone() },
                    format!("Для дисциплины «{}» (строка {}) {}; характеристика сохранена как неизвестная (null).", subject_raw, row_num, what));
            }

            // Количество пар в неделю.
            let pairs_raw = clean_cell(sheet, row, c_pairs);
            let mut pairs: Option<f64> = None;
            if pairs_raw.is_empty() {
                self.error(IssueCode::MissingRequiredValue, &Ctx { column: "Количество пар в неделю (по КУГу)", ..base.clone() },
                    format!("Для дисциплины «{}» (строка {}) не указано количество пар в неделю.", subject_raw, row_num));
            } else {
                let num = number_cell(sheet, row, c_pairs);
                match num {
                    Some(n) if !n.is_finite() || n < 0.0 || n.fract() != 0.0 => {
                        self.error(IssueCode::InvalidPairCount, &Ctx { column: "Количество пар в неделю (по КУГу)", ..base.clone() },
                            format!("Для дисциплины «{}» (строка {}) некорректное количество пар в неделю «{}»: ожидается целое неотрицательное число.", subject_raw, row_num, pairs_raw));
                    }
                    Some(0.0) => {
                        pairs = Some(0.0);
                        self.warn(IssueCode::ZeroPairCount, &Ctx { column: "Количество пар в неделю (по КУГу)", ..base.clone() },
                            format!("Для дисциплины «{}» (строка {}) указано нулевое количество пар в неделю.", subject_raw, row_num));
                    }
                    Some(n) => {
                        pairs = Some(n);
                    }
                    None => {
                        self.warn(IssueCode::UnknownPairCount, &Ctx { column: "Количество пар в неделю (по КУГу)", ..base.clone() },
                            format!("Для дисциплины «{}» (строка {}) не удалось определить количество пар в неделю из значения «{}»; значение сохранено как исходный текст, количество пар — неизвестно (null).", subject_raw, row_num, pairs_raw));
                    }
                }
            }

            // Дополнительные атрибуты.
            let pairs_note = c_note.map(|c| clean_cell(sheet, row, c)).filter(|s| !s.is_empty());
            let online = c_online.map(|c| clean_cell(sheet, row, c)).filter(|s| !s.is_empty());
            let online_day = c_online_day.map(|c| clean_cell(sheet, row, c)).filter(|s| !s.is_empty());
            let teacher_surname_raw = c_teacher.map(|c| clean_cell(sheet, row, c)).filter(|s| !s.is_empty());

            // Дубликаты предложений (дисциплина + специальность + курс).
            let spec_key = specialty_key(&spec_raw);
            let key = (disc_id.clone(), spec_key, Some(course));
            if let Some(&idx) = self.offering_by_key.get(&key) {
                let existing = self.dataset.offerings[idx].clone();
                let same = existing.has_computer == has_computer
                    && existing.pairs_per_week == pairs
                    && existing.pairs_per_week_raw.as_deref() == Some(pairs_raw.as_str())
                    && existing.pairs_note == pairs_note
                    && existing.online == online
                    && existing.online_day == online_day
                    && existing.teacher_surname_raw == teacher_surname_raw;
                if same {
                    self.warn(IssueCode::DuplicateOffering, &base,
                        format!("Дисциплина «{}» для специальности «{}» и курса {} повторно указана в строке {} с теми же данными; дубликат объединён с первой записью (строка {}).",
                            subject_raw, existing.specialty, course_label(course), row_num, existing.source.row));
                } else {
                    self.error(IssueCode::ConflictingOffering, &base,
                        format!("Дисциплина «{}» для специальности «{}» и курса {} повторно указана в строке {} с другими характеристиками (первая запись — строка {}). Автоматическое объединение невозможно; исправьте источник.",
                            subject_raw, existing.specialty, course_label(course), row_num, existing.source.row));
                }
                continue;
            }

            let id = format!("off-{}", self.counters.offering + 1);
            self.counters.offering += 1;
            let offering = Offering {
                id: id.clone(),
                discipline_id: disc_id.clone(),
                specialty: spec_raw,
                course: Some(course),
                course_raw,
                has_computer,
                pairs_per_week: pairs,
                pairs_per_week_raw: Some(pairs_raw.clone()),
                pairs_note,
                online,
                online_day,
                teacher_surname_raw,
                source: SourceRef { file: file.to_string(), sheet: SH.to_string(), row: row_num },
            };
            let idx = self.dataset.offerings.len();
            self.dataset.offerings.push(offering);
            self.offering_by_key.insert(key, idx);
            if let Some(d) = self.dataset.disciplines.iter_mut().find(|d| d.id == disc_id) {
                d.offering_ids.push(id);
                push_unique_source(&mut d.sources, SourceRef { file: file.to_string(), sheet: SH.to_string(), row: row_num });
            }
        }
        self.bump_rows(SH, rows_read);
        // Если данные есть, но ни одна строка не прочитана из-за ошибок — это уже отражено в issues.
        let _ = header_row_num;

        self.aggregate_disciplines(file);
    }

    /// Агрегация характеристик дисциплины по всем её предложениям: значение
    /// переносится на уровень дисциплины только при согласии всех известных
    /// значений; иначе остаётся `None` и выдаётся предупреждение.
    fn aggregate_disciplines(&mut self, file: &str) {
        struct Agg {
            idx: usize,
            has_computer: Option<bool>,
            pairs: Option<f64>,
            raw_pairs: Vec<String>,
            conflict_computer_row: Option<u32>,
            conflict_pairs_row: Option<u32>,
            first_row: u32,
        }
        let mut aggs: Vec<Agg> = Vec::new();
        for (di, d) in self.dataset.disciplines.iter().enumerate() {
            if d.offering_ids.is_empty() {
                continue;
            }
            let mut comp_values: Vec<(u32, bool)> = Vec::new();
            let mut pair_values: Vec<(u32, f64)> = Vec::new();
            let mut raw_pairs: Vec<String> = Vec::new();
            let mut first_row = 0u32;
            for oid in &d.offering_ids {
                let Some(o) = self.dataset.offerings.iter().find(|o| &o.id == oid) else { continue };
                if first_row == 0 {
                    first_row = o.source.row;
                }
                if let Some(v) = o.has_computer {
                    comp_values.push((o.source.row, v));
                }
                if let Some(v) = o.pairs_per_week {
                    pair_values.push((o.source.row, v));
                }
                if let Some(r) = &o.pairs_per_week_raw {
                    if !raw_pairs.contains(r) {
                        raw_pairs.push(r.clone());
                    }
                }
            }
            let comp_ok = {
                let mut vals = comp_values.iter().map(|(_, v)| *v);
                match vals.next() {
                    None => (None, None),
                    Some(first) => {
                        let conflict = comp_values.iter().find(|(_, v)| *v != first).map(|(r, _)| *r);
                        if conflict.is_some() {
                            (None, conflict)
                        } else {
                            (Some(first), None)
                        }
                    }
                }
            };
            let pairs_ok = {
                let first = pair_values.first().map(|(_, v)| *v);
                match first {
                    None => (None, None),
                    Some(first) => {
                        let conflict = pair_values.iter().find(|(_, v)| *v != first).map(|(r, _)| *r);
                        if conflict.is_some() {
                            (None, conflict)
                        } else {
                            (Some(first), None)
                        }
                    }
                }
            };
            aggs.push(Agg {
                idx: di,
                has_computer: comp_ok.0,
                pairs: pairs_ok.0,
                raw_pairs,
                conflict_computer_row: comp_ok.1,
                conflict_pairs_row: pairs_ok.1,
                first_row,
            });
        }
        for a in aggs {
            let (name, id) = {
                let d = &mut self.dataset.disciplines[a.idx];
                d.has_computer = a.has_computer;
                d.pairs_per_week = a.pairs;
                d.pairs_per_week_raw = a.raw_pairs;
                (d.name.clone(), d.id.clone())
            };
            if let Some(row) = a.conflict_computer_row {
                self.issues.push(Issue::warning(
                    IssueCode::DisciplineAttributeConflict,
                    file,
                    Some("Предметы"),
                    Some(row),
                    Some("Наличие компьютера"),
                    format!(
                        "Для дисциплины «{}» ({}) в разных предложениях указаны противоречивые значения наличия компьютера; на уровне дисциплины характеристика сохранена как неизвестная (null). Значения в конкретных предложениях сохранены.",
                        name, id
                    ),
                ));
            }
            if let Some(row) = a.conflict_pairs_row {
                self.issues.push(Issue::warning(
                    IssueCode::DisciplineAttributeConflict,
                    file,
                    Some("Предметы"),
                    Some(row),
                    Some("Количество пар в неделю (по КУГу)"),
                    format!(
                        "Для дисциплины «{}» ({}) в разных предложениях указано разное количество пар в неделю; на уровне дисциплины характеристика сохранена как неизвестная (null). Значения в конкретных предложениях сохранены.",
                        name, id
                    ),
                ));
            }
            let _ = a.first_row;
        }
    }

    fn parse_assignments(&mut self, file: &str, sheet: &SheetData) {
        const SH: &str = "Преподы актуально";
        let spec_col = first_col(sheet, |k| k == "специальность");
        let course_col = first_col(sheet, is_course_header);
        let subject_col = first_col(sheet, |k| k == "предмет");
        let teacher_col = first_col(sheet, |k| k == "преподаватель");
        let groups_col = first_col(sheet, |k| k == "группы" || k.starts_with("группы,"));

        let mut missing = 0usize;
        let mut header_rows: Vec<usize> = Vec::new();
        macro_rules! need {
            ($opt:expr, $label:expr) => {
                match $opt {
                    Some((r, c)) => {
                        header_rows.push(r);
                        Some(c)
                    }
                    None => {
                        self.column_missing(file, SH, $label, None);
                        missing += 1;
                        None
                    }
                }
            };
        }
        let c_spec = need!(spec_col, "Специальность");
        let c_course = need!(course_col, "1 курс");
        let c_subject = need!(subject_col, "Предмет");
        let c_teacher = need!(teacher_col, "Преподаватель");
        let c_groups = need!(groups_col, "Группы, которые ведет преподаватель");
        let (Some(c_spec), Some(c_course), Some(c_subject), Some(c_teacher), Some(c_groups)) =
            (c_spec, c_course, c_subject, c_teacher, c_groups)
        else {
            if missing >= 5 {
                self.header_not_found(file, SH, "Специальность, 1 курс, Предмет, Преподаватель, Группы, которые ведет преподаватель");
            }
            return;
        };
        let header_row = header_rows.into_iter().max().unwrap_or(0);
        let cols = [c_spec, c_course, c_subject, c_teacher, c_groups];

        // Уже обработанные назначения для поиска дубликатов и конфликтов.
        // (дисциплина, группа) -> (строка, множество преподавателей)
        let mut seen_per_group: HashMap<(String, String), (u32, BTreeSet<String>)> = HashMap::new();
        let mut seen_rows: HashSet<(String, Vec<String>, Vec<String>)> = HashSet::new();

        let mut rows_read = 0usize;
        for row in (header_row + 1)..sheet.row_count() {
            if cols.iter().all(|&c| clean_cell(sheet, row, c).is_empty()) {
                continue; // пустая строка
            }
            rows_read += 1;
            let row_num = row as u32 + 1;
            let src = SourceRef { file: file.to_string(), sheet: SH.to_string(), row: row_num };
            let base = Ctx { file: file.to_string(), sheet: SH, row: row_num, column: "Предмет" };

            let spec_raw = clean_cell(sheet, row, c_spec);
            let course_raw = clean_cell(sheet, row, c_course);
            let subject_raw = clean_cell(sheet, row, c_subject);
            let teacher_raw = clean_cell(sheet, row, c_teacher);
            let groups_raw = clean_cell(sheet, row, c_groups);

            let mut fatal = false;
            // Курс.
            let course = parse_course(&course_raw);
            if course_raw.is_empty() {
                self.error(IssueCode::MissingRequiredValue, &Ctx { column: "1 курс", ..base.clone() },
                    format!("В строке {} листа «Преподы актуально» не заполнен курс.", row_num));
            } else if course.is_none() {
                self.error(IssueCode::InvalidCourse, &Ctx { column: "1 курс", ..base.clone() },
                    format!("В строке {} листа «Преподы актуально» не удалось распознать курс из значения «{}».", row_num, course_raw));
            }
            // Специальность (может отсутствовать — предупреждение).
            let spec_key = specialty_key(&spec_raw);
            if spec_key.is_empty() {
                self.warn(IssueCode::SpecialtyMissing, &Ctx { column: "Специальность", ..base.clone() },
                    format!("В строке {} листа «Преподы актуально» не указана специальность; предложение учебного плана будет искаться по дисциплине и курсу.", row_num));
            }
            // Предмет.
            if name_key(&subject_raw).is_empty() {
                self.error(IssueCode::MissingRequiredValue, &Ctx { column: "Предмет", ..base.clone() },
                    format!("В строке {} листа «Преподы актуально» не заполнена дисциплина (столбец «Предмет»). Строка пропущена.", row_num));
                fatal = true;
            }
            // Преподаватель.
            let parsed_teachers = parse_assignment_teachers(&teacher_raw);
            if teacher_raw.is_empty() {
                self.error(IssueCode::MissingRequiredValue, &Ctx { column: "Преподаватель", ..base.clone() },
                    format!("В строке {} листа «Преподы актуально» не заполнен преподаватель. Строка пропущена.", row_num));
                fatal = true;
            } else if parsed_teachers.names.is_empty() {
                self.error(IssueCode::MissingRequiredValue, &Ctx { column: "Преподаватель", ..base.clone() },
                    format!("В строке {} листа «Преподы актуально» не удалось распознать ни одного преподавателя из значения «{}». Строка пропущена.", row_num, teacher_raw));
                fatal = true;
            }
            if fatal {
                continue;
            }
            for fragment in &parsed_teachers.unparsed {
                if is_absence_marker(fragment) {
                    continue;
                }
                self.warn(IssueCode::UnrecognizedTeacher, &Ctx { column: "Преподаватель", ..base.clone() },
                    format!("В строке {} листа «Преподы актуально» фрагмент «{}» не распознан как ФИО преподавателя и не учтён.", row_num, fragment));
            }
            if teacher_raw.contains('?') && !parsed_teachers.names.is_empty() {
                self.warn(IssueCode::TeacherNameVariant, &Ctx { column: "Преподаватель", ..base.clone() },
                    format!("В строке {} листа «Преподы актуально» из значения «{}» удалён знак вопроса; преподаватель учтён как «{}».", row_num, teacher_raw, parsed_teachers.names.join(", ")));
            }

            let Some(disc_id) = self.get_or_create_discipline(&subject_raw, &base) else {
                continue;
            };

            // Регистрация преподавателей.
            let mut teacher_ids: Vec<String> = Vec::new();
            for name in &parsed_teachers.names {
                if let Some(tid) = self.register_teacher(name, true, false, &Ctx { column: "Преподаватель", ..base.clone() }) {
                    if !teacher_ids.contains(&tid) {
                        teacher_ids.push(tid);
                    }
                }
            }
            if teacher_ids.is_empty() {
                self.error(IssueCode::MissingRequiredValue, &Ctx { column: "Преподаватель", ..base.clone() },
                    format!("В строке {} листа «Преподы актуально» не удалось зарегистрировать преподавателя. Строка пропущена.", row_num));
                continue;
            }
            if teacher_ids.len() > 1 {
                let names = parsed_teachers.names.join(", ");
                if parsed_teachers.has_alternative {
                    self.error(IssueCode::AmbiguousTeacherChoice, &Ctx { column: "Преподаватель", ..base.clone() },
                        format!("В строке {} листа «Преподы актуально» указаны альтернативные преподаватели «{}» (через «или»). Сохранены оба варианта; требуется выбрать одного.", row_num, names));
                } else {
                    self.warn(IssueCode::MultipleTeachers, &Ctx { column: "Преподаватель", ..base.clone() },
                        format!("В строке {} листа «Преподы актуально» указано несколько преподавателей: «{}». Все они сохранены в назначении.", row_num, names));
                }
            }

            // Группы.
            let group_refs = split_group_refs(&groups_raw);
            let mut group_ids: Vec<String> = Vec::new();
            let mut unresolved_groups: Vec<String> = Vec::new();
            for g in &group_refs {
                let found = self
                    .group_by_key
                    .get(&group_key(g))
                    .or_else(|| self.group_by_compact.get(&group_compact_key(g)))
                    .copied();
                match found {
                    Some(idx) => {
                        let gid = self.dataset.groups[idx].id.clone();
                        if !group_ids.contains(&gid) {
                            group_ids.push(gid);
                        }
                    }
                    None => {
                        if !unresolved_groups.iter().any(|u| group_key(u) == group_key(g)) {
                            unresolved_groups.push(g.clone());
                        }
                    }
                }
            }
            if group_refs.is_empty() {
                self.error(IssueCode::AssignmentWithoutGroups, &Ctx { column: "Группы, которые ведет преподаватель", ..base.clone() },
                    format!("В строке {} листа «Преподы актуально» для дисциплины «{}» не указаны учебные группы.", row_num, subject_raw));
            } else if group_ids.is_empty() {
                // Ни одна ссылка не разрешилась — критическая ошибка + пояснения.
                self.error(IssueCode::UnknownGroupReference, &Ctx { column: "Группы, которые ведет преподаватель", ..base.clone() },
                    format!("В строке {} листа «Преподы актуально» ни одна из групп «{}» не найдена в справочнике «Группы». Назначение не привязано к группам.", row_num, unresolved_groups.join(", ")));
            } else {
                for g in &unresolved_groups {
                    self.warn(IssueCode::UnknownGroupReference, &Ctx { column: "Группы, которые ведет преподаватель", ..base.clone() },
                        format!("В строке {} листа «Преподы актуально» группа «{}» не найдена в справочнике «Группы»; ссылка сохранена как неразрешённая.", row_num, g));
                }
            }

            // Сопоставление с предложением учебного плана («Предметы»).
            let resolved = self.resolve_offering(&base, &subject_raw, &spec_raw, &spec_key, course);
            let offering_id = resolved.offering_id;
            let discipline_id = match (&offering_id, &resolved.offering_discipline_id) {
                (Some(_), Some(did)) => did.clone(),
                _ => disc_id.clone(),
            };
            for (code, column, message) in resolved.warnings {
                if matches!(
                    code,
                    IssueCode::AssignmentSpecialtyMismatch | IssueCode::AssignmentCourseMismatch
                ) {
                    self.error(code, &Ctx { column, ..base.clone() }, message);
                } else {
                    self.warn(code, &Ctx { column, ..base.clone() }, message);
                }
            }
            if let Some((code, column, message)) = resolved.error {
                self.error(code, &Ctx { column, ..base.clone() }, message);
            }

            // Курс назначения против курса групп в справочнике.
            if let Some(c) = course {
                let mut bad_groups: Vec<String> = Vec::new();
                for gid in &group_ids {
                    if let Some(g) = self.dataset.groups.iter().find(|g| &g.id == gid) {
                        if let Some(gc) = g.course {
                            if gc != c {
                                bad_groups.push(format!("«{}» — {} в справочнике", g.name, course_label(gc)));
                            }
                        }
                    }
                }
                if !bad_groups.is_empty() {
                    self.error(IssueCode::AssignmentCourseMismatch, &Ctx { column: "Группы, которые ведет преподаватель", ..base.clone() },
                        format!("В строке {} листа «Преподы актуально» указан {}, но группы относятся к другому курсу: {}. Назначение сохранено как в источнике.", row_num, course_label(c), bad_groups.join("; ")));
                }
            }

            // Дубликаты и конфликты назначений.
            let dup_key = (
                discipline_id.clone(),
                {
                    let mut g = group_ids.clone();
                    g.sort();
                    g
                },
                {
                    let mut t = teacher_ids.clone();
                    t.sort();
                    t
                },
            );
            if !seen_rows.insert(dup_key) {
                self.warn(IssueCode::DuplicateAssignment, &base,
                    format!("В строке {} листа «Преподы актуально» повторяется назначение с теми же дисциплиной, группами и преподавателями; дубликат пропущен.", row_num));
                continue;
            }
            let teacher_set: BTreeSet<String> = teacher_ids.iter().cloned().collect();
            let mut conflict_reported = false;
            for gid in &group_ids {
                let ck = (discipline_id.clone(), gid.clone());
                match seen_per_group.get(&ck) {
                    Some((prev_row, prev_set)) if prev_set != &teacher_set => {
                        if !conflict_reported {
                            let gname = self.dataset.groups.iter().find(|g| &g.id == gid).map(|g| g.name.clone()).unwrap_or_else(|| gid.clone());
                            let prev_names = self.teacher_names(prev_set);
                            let cur_names = self.teacher_names(&teacher_set);
                            self.error(IssueCode::AssignmentConflict, &Ctx { column: "Преподаватель", ..base.clone() },
                                format!("Конфликт назначений: для дисциплины «{}» в группе «{}» указаны разные преподаватели — «{}» (строка {}) и «{}» (строка {}). Требуется устранить противоречие в источнике.",
                                    self.discipline_name(&discipline_id), gname, prev_names, prev_row, cur_names, row_num));
                            conflict_reported = true;
                        }
                    }
                    Some(_) => {}
                    None => {
                        seen_per_group.insert(ck, (row_num, teacher_set.clone()));
                    }
                }
            }

            let id = format!("assign-{}", self.counters.assignment + 1);
            self.counters.assignment += 1;
            self.dataset.assignments.push(Assignment {
                id,
                discipline_id,
                offering_id,
                group_ids,
                unresolved_groups,
                teacher_ids,
                teachers_raw: teacher_raw,
                alternative_teachers: parsed_teachers.has_alternative,
                specialty_raw: spec_raw,
                course_raw,
                subject_raw,
                groups_raw,
                sources: vec![src],
            });
        }
        self.bump_rows(SH, rows_read);

        // Предложения без преподавателя (в назначениях).
        self.offerings_without_teacher(file);
    }

    fn teacher_names(&self, ids: &BTreeSet<String>) -> String {
        ids.iter()
            .filter_map(|id| self.dataset.teachers.iter().find(|t| &t.id == id).map(|t| t.full_name.clone()))
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn offerings_without_teacher(&mut self, file: &str) {
        let referenced: HashSet<String> = self
            .dataset
            .assignments
            .iter()
            .filter_map(|a| a.offering_id.clone())
            .collect();
        let mut warns: Vec<Issue> = Vec::new();
        for o in &self.dataset.offerings {
            if referenced.contains(&o.id) {
                continue;
            }
            let dname = self.discipline_name(&o.discipline_id);
            let course = o.course.map(course_label).unwrap_or_else(|| "—".to_string());
            warns.push(Issue::warning(
                IssueCode::OfferingWithoutTeacher,
                file,
                Some("Предметы"),
                Some(o.source.row),
                Some("Предмет"),
                format!(
                    "Для дисциплины «{}» (специальность «{}», {}) в листе «Преподы актуально» не указан преподаватель.",
                    dname, o.specialty, course
                ),
            ));
        }
        self.issues.extend(warns);
    }

    /// Сопоставление назначения с предложением учебного плана.
    ///
    /// 1. Точное совпадение (дисциплина, специальность, курс).
    /// 2. Если специальность и курс заданы — единственное вхождение названия
    ///    дисциплины в название предложения (или наоборот) среди предложений
    ///    той же специальности и курса → предупреждение `DisciplineNameMismatch`.
    /// 3. Единственное предложение с той же дисциплиной (без учёта
    ///    специальности/курса) → предупреждения о расхождениях.
    /// Иначе — критическая ошибка неразрешимой неоднозначности/отсутствия.
    fn resolve_offering(
        &self,
        base: &Ctx,
        subject_raw: &str,
        spec_raw: &str,
        spec_key: &str,
        course: Option<u32>,
    ) -> OfferingResolution {
        let mut result = OfferingResolution::default();
        let subj_key = name_key(subject_raw);
        let row_num = base.row;

        // Индексы предложений с их ключами.
        let entries: Vec<(usize, String, String, Option<u32>)> = self
            .dataset
            .offerings
            .iter()
            .enumerate()
            .map(|(i, o)| {
                (
                    i,
                    self.discipline_key(&o.discipline_id),
                    specialty_key(&o.specialty),
                    o.course,
                )
            })
            .collect();

        let exact: Vec<usize> = entries
            .iter()
            .filter(|(_, dk, sk, c)| *dk == subj_key && *sk == spec_key && !spec_key.is_empty() && *c == course && course.is_some())
            .map(|(i, _, _, _)| *i)
            .collect();
        if exact.len() == 1 {
            let o = &self.dataset.offerings[exact[0]];
            result.offering_id = Some(o.id.clone());
            result.offering_discipline_id = Some(o.discipline_id.clone());
            return result;
        }
        if exact.len() > 1 {
            let names: Vec<String> = exact
                .iter()
                .map(|&i| format!("строка {}", self.dataset.offerings[i].source.row))
                .collect();
            result.error = Some((
                IssueCode::AmbiguousOffering,
                "Предмет",
                format!(
                    "Для дисциплины «{}» (специальность «{}», курс {}) найдено несколько одинаково подходящих предложений учебного плана ({}). Автоматический выбор невозможен.",
                    subject_raw, spec_raw, course.map(course_label).unwrap_or_else(|| "—".into()), names.join(", ")
                ),
            ));
            return result;
        }

        // Шаг 2: уникальное вхождение по словам в пределах специальности и курса.
        if let (Some(c), false) = (course, spec_key.is_empty()) {
            let contained: Vec<usize> = entries
                .iter()
                .filter(|(_, dk, sk, ec)| *sk == spec_key && *ec == Some(c) && keys_related_by_containment(&subj_key, dk))
                .map(|(i, _, _, _)| *i)
                .collect();
            if contained.len() == 1 {
                let idx = contained[0];
                let o = self.dataset.offerings[idx].clone();
                let off_disc_name = self.discipline_name(&o.discipline_id);
                result.offering_id = Some(o.id.clone());
                result.offering_discipline_id = Some(o.discipline_id.clone());
                result.warnings.push((
                    IssueCode::DisciplineNameMismatch,
                    "Предмет",
                    format!(
                        "В строке {} листа «Преподы актуально» дисциплина названа «{}», а в учебном плане (лист «Предметы», строка {}) ей соответствует дисциплина «{}» для специальности «{}» и {}. Сопоставление выполнено по вхождению названия.",
                        row_num, subject_raw, o.source.row, off_disc_name, o.specialty, course_label(c)
                    ),
                ));
                return result;
            }
            if contained.len() > 1 {
                let names: Vec<String> = contained
                    .iter()
                    .map(|&i| format!("«{}» (строка {})", self.discipline_name(&self.dataset.offerings[i].discipline_id), self.dataset.offerings[i].source.row))
                    .collect();
                result.error = Some((
                    IssueCode::AmbiguousOffering,
                    "Предмет",
                    format!(
                        "Для дисциплины «{}» (специальность «{}», {}) найдено несколько предложений учебного плана с похожими названиями ({}). Автоматический выбор невозможен; уточните название в источнике.",
                        subject_raw, spec_raw, course_label(c), names.join(", ")
                    ),
                ));
                return result;
            }
        }

        // Шаг 3: единственное предложение с той же дисциплиной.
        let same_disc: Vec<usize> = entries
            .iter()
            .filter(|(_, dk, _, _)| *dk == subj_key)
            .map(|(i, _, _, _)| *i)
            .collect();
        match same_disc.len() {
            0 => {
                result.error = Some((
                    IssueCode::OfferingNotFound,
                    "Предмет",
                    format!(
                        "Для дисциплины «{}» (специальность «{}», курс {}) не найдено предложение в учебном плане (лист «Предметы»). Назначение сохранено без привязки к учебному плану.",
                        subject_raw,
                        if spec_raw.is_empty() { "—" } else { spec_raw },
                        course.map(course_label).unwrap_or_else(|| "—".into())
                    ),
                ));
            }
            1 => {
                let idx = same_disc[0];
                let o = self.dataset.offerings[idx].clone();
                let off_disc_name = self.discipline_name(&o.discipline_id);
                let off_course = o.course.map(course_label).unwrap_or_else(|| "—".to_string());
                result.offering_id = Some(o.id.clone());
                result.offering_discipline_id = Some(o.discipline_id.clone());
                if spec_raw.is_empty() {
                    result.warnings.push((
                        IssueCode::SpecialtyMissing,
                        "Специальность",
                        format!(
                            "В строке {} листа «Преподы актуально» не указана специальность; дисциплина «{}» сопоставлена с единственным предложением учебного плана (лист «Предметы», строка {}: специальность «{}», {}).",
                            row_num, subject_raw, o.source.row, o.specialty, off_course
                        ),
                    ));
                } else if specialty_key(&o.specialty) != spec_key {
                    result.warnings.push((
                        IssueCode::AssignmentSpecialtyMismatch,
                        "Специальность",
                        format!(
                            "В строке {} листа «Преподы актуально» указана специальность «{}», а единственное предложение дисциплины «{}» в учебном плане (строка {}) относится к специальности «{}». Назначение сопоставлено с этим предложением.",
                            row_num, spec_raw, subject_raw, o.source.row, o.specialty
                        ),
                    ));
                }
                if course.is_some() && o.course != course {
                    result.warnings.push((
                        IssueCode::AssignmentCourseMismatch,
                        "1 курс",
                        format!(
                            "В строке {} листа «Преподы актуально» указан {}, а единственное предложение дисциплины «{}» в учебном плане (строка {}) относится к курсу {}. Назначение сопоставлено с этим предложением.",
                            row_num,
                            course.map(course_label).unwrap_or_default(),
                            subject_raw,
                            o.source.row,
                            off_course
                        ),
                    ));
                }
                let _ = off_disc_name;
            }
            _ => {
                let names: Vec<String> = same_disc
                    .iter()
                    .map(|&i| format!("«{}» (строка {})", self.dataset.offerings[i].specialty, self.dataset.offerings[i].source.row))
                    .collect();
                result.error = Some((
                    IssueCode::AmbiguousOffering,
                    "Предмет",
                    format!(
                        "Дисциплина «{}» встречается в учебном плане несколько раз ({}), а специальность/курс в назначении (строка {}) не позволяют однозначно выбрать предложение. Автоматический выбор невозможен.",
                        subject_raw, names.join(", "), row_num
                    ),
                ));
            }
        }
        result
    }

    // ------------------------------------------------------------------
    // Аудитории дополнительного файла
    // ------------------------------------------------------------------

    fn parse_rooms_additional(&mut self, file: &str, sheet: &SheetData) {
        const SH: &str = "Кабинеты";
        let room_col = first_col(sheet, |k| k == "кабинет");
        let cap_col = first_col(sheet, |k| k.starts_with("количество мест"));
        let power_col = first_col(sheet, |k| k.starts_with("мощность"));
        let shift1_col = first_col(sheet, |k| k.starts_with("1 смена") && k.contains("пара"))
            .or_else(|| first_col(sheet, |k| k.starts_with("1 смена")));
        let shift2_col = first_col(sheet, |k| k.starts_with("2 смена") && k.contains("пара"))
            .or_else(|| first_col(sheet, |k| k.starts_with("2 смена")));
        let day_defs: [(&str, &str); 5] = [
            ("понедельник", "Понедельник"),
            ("вторник", "Вторник"),
            ("среда", "Среда"),
            ("четверг", "Четверг"),
            ("пятница", "Пятница"),
        ];
        let day_cols: Vec<Option<(usize, usize)>> = day_defs
            .iter()
            .map(|(label, _)| first_col(sheet, |k| k == *label))
            .collect();

        let mut header_rows: Vec<usize> = Vec::new();
        let mut missing = 0usize;
        macro_rules! need {
            ($opt:expr, $label:expr) => {
                match $opt {
                    Some((r, c)) => {
                        header_rows.push(r);
                        Some(c)
                    }
                    None => {
                        self.column_missing(file, SH, $label, None);
                        missing += 1;
                        None
                    }
                }
            };
        }
        let c_room = need!(room_col, "Кабинет");
        let c_cap = need!(cap_col, "Количество мест с компьютерами");
        let c_power = need!(power_col, "Мощность компьютеров");
        let c_shift1 = need!(shift1_col, "1 смена (1-3 пара)");
        let c_shift2 = need!(shift2_col, "2 смена (4-7 пара)");
        let mut day_columns: Vec<usize> = Vec::new();
        for ((label, title), found) in day_defs.iter().zip(day_cols.iter()) {
            match found {
                Some((r, c)) => {
                    header_rows.push(*r);
                    day_columns.push(*c);
                }
                None => {
                    self.column_missing(file, SH, title, None);
                    missing += 1;
                }
            }
            let _ = label;
        }
        let (Some(c_room), Some(c_cap), Some(c_power), Some(c_shift1), Some(c_shift2)) =
            (c_room, c_cap, c_power, c_shift1, c_shift2)
        else {
            return;
        };
        if missing > 0 {
            // Структура листа изменена — не пытаемся угадывать недостающие столбцы.
            return;
        }
        let header_row = header_rows.into_iter().max().unwrap_or(0);
        let first_data_row = header_row + 1;

        // Столбцы «этаж» и «корпус» не имеют заголовков — определяем по данным.
        let max_col = (first_col(sheet, |_| false).map(|_| 0).unwrap_or(0))
            .max(c_room.max(c_cap).max(c_power).max(c_shift1).max(c_shift2))
            .max(day_columns.iter().copied().max().unwrap_or(0))
            + 1;
        // Реально просматриваем все столбцы листа.
        let max_col = sheet.rows.iter().map(|r| r.len()).max().unwrap_or(0).max(max_col);
        let mut floor_col: Option<usize> = None;
        let mut floor_hits = 0usize;
        let mut building_col: Option<usize> = None;
        let mut building_hits = 0usize;
        for col in 0..max_col {
            if col == c_room || col == c_cap || col == c_power || col == c_shift1 || col == c_shift2 || day_columns.contains(&col) {
                continue;
            }
            let mut floors = 0usize;
            let mut buildings = 0usize;
            for row in first_data_row..sheet.row_count() {
                if clean_cell(sheet, row, c_room).is_empty() {
                    continue;
                }
                let v = clean_cell(sheet, row, col);
                let vf = fold(&v);
                if vf.ends_with("этаж") && v.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false) {
                    floors += 1;
                }
                if vf.contains("корпус") {
                    buildings += 1;
                }
            }
            if floors > floor_hits {
                floor_hits = floors;
                floor_col = Some(col);
            }
            if buildings > building_hits {
                building_hits = buildings;
                building_col = Some(col);
            }
        }
        let floor_col = if floor_hits > 0 { floor_col } else { None };
        let building_col = if building_hits > 0 { building_col } else { None };

        let mapped: Vec<usize> = [
            Some(c_room),
            Some(c_cap),
            Some(c_power),
            Some(c_shift1),
            Some(c_shift2),
            floor_col,
            building_col,
        ]
        .into_iter()
        .flatten()
        .chain(day_columns.iter().copied())
        .collect();

        let mut rows_read = 0usize;
        for row in first_data_row..sheet.row_count() {
            if mapped.iter().all(|&c| clean_cell(sheet, row, c).is_empty()) {
                continue; // пустая строка
            }
            rows_read += 1;
            let row_num = row as u32 + 1;
            let base = Ctx { file: file.to_string(), sheet: SH, row: row_num, column: "Кабинет" };
            let name = clean_cell(sheet, row, c_room);
            if name.is_empty() {
                self.error(IssueCode::MissingRequiredValue, &base,
                    format!("В строке {} листа «Кабинеты» не заполнено название аудитории (столбец «Кабинет»). Строка пропущена.", row_num));
                continue;
            }

            // Количество мест с компьютерами.
            let cap_raw = clean_cell(sheet, row, c_cap);
            let mut capacity: Option<u32> = None;
            if cap_raw.is_empty() {
                self.warn(IssueCode::UnknownRoomCharacteristic, &Ctx { column: "Количество мест с компьютерами", ..base.clone() },
                    format!("Для аудитории «{}» (строка {}) не указано количество мест с компьютерами; характеристика сохранена как неизвестная (null).", name, row_num));
            } else if let Some(n) = leading_u32(&cap_raw) {
                capacity = Some(n);
            } else {
                self.warn(IssueCode::UnknownRoomCharacteristic, &Ctx { column: "Количество мест с компьютерами", ..base.clone() },
                    format!("Для аудитории «{}» (строка {}) не удалось распознать количество мест с компьютерами из значения «{}»; характеристика сохранена как неизвестная (null).", name, row_num, cap_raw));
            }
            // Мощность компьютеров.
            let power_raw = clean_cell(sheet, row, c_power);
            let computers_power = if power_raw.is_empty() {
                self.warn(IssueCode::UnknownRoomCharacteristic, &Ctx { column: "Мощность компьютеров", ..base.clone() },
                    format!("Для аудитории «{}» (строка {}) не указана мощность компьютеров; характеристика сохранена как неизвестная (null).", name, row_num));
                None
            } else {
                Some(power_raw)
            };
            let floor = floor_col.map(|c| clean_cell(sheet, row, c)).filter(|s| !s.is_empty());
            let building = building_col.map(|c| clean_cell(sheet, row, c)).filter(|s| !s.is_empty());
            let shift1_available = parse_bool_ru(&clean_cell(sheet, row, c_shift1));
            let shift2_available = parse_bool_ru(&clean_cell(sheet, row, c_shift2));
            let days: Vec<RoomDay> = day_defs
                .iter()
                .zip(day_columns.iter())
                .map(|((_, title), &c)| RoomDay {
                    day: title.to_lowercase(),
                    available: parse_bool_ru(&clean_cell(sheet, row, c)),
                })
                .collect();
            let room = Room {
                id: String::new(),
                name: name.clone(),
                building,
                capacity,
                capacity_raw: if cap_raw.is_empty() { None } else { Some(cap_raw) },
                computers_power,
                floor,
                shift1_available,
                shift2_available,
                days,
                sources: vec![SourceRef { file: file.to_string(), sheet: SH.to_string(), row: row_num }],
            };
            self.add_room(room, &base);
        }
        self.bump_rows(SH, rows_read);
    }

    /// Добавление аудитории с проверкой дубликатов.
    fn add_room(&mut self, mut room: Room, ctx: &Ctx) {
        let key = name_key(&room.name);
        if let Some(&idx) = self.room_by_key.get(&key) {
            let existing = self.dataset.rooms[idx].clone();
            let same = existing.building == room.building
                && existing.capacity == room.capacity
                && existing.computers_power == room.computers_power
                && existing.floor == room.floor
                && existing.shift1_available == room.shift1_available
                && existing.shift2_available == room.shift2_available
                && existing.days == room.days;
            if same {
                let src = room.sources.remove(0);
                push_unique_source(&mut self.dataset.rooms[idx].sources, src);
                self.warn(IssueCode::DuplicateRoom, ctx,
                    format!("Аудитория «{}» повторно указана в строке {} с теми же характеристиками; дубликат объединён с первой записью.", room.name, ctx.row));
            } else {
                self.error(IssueCode::RoomConflict, ctx,
                    format!("Аудитория «{}» повторно указана в строке {} с отличающимися характеристиками (первая запись — строка {}). Автоматическое объединение невозможно; исправьте источник.",
                        room.name, ctx.row, existing.sources.first().map(|s| s.row).unwrap_or(0)));
            }
            return;
        }
        let id = format!("room-{}", self.counters.room + 1);
        self.counters.room += 1;
        room.id = id;
        let idx = self.dataset.rooms.len();
        self.dataset.rooms.push(room);
        self.room_by_key.insert(key, idx);
    }

    // ------------------------------------------------------------------
    // Основной файл
    // ------------------------------------------------------------------

    fn parse_main(&mut self, wb: &LoadedWorkbook) {
        let file = wb.file_name.as_str();
        for name in MAIN_LOAD_SHEETS {
            if let Some(sh) = open_sheet(wb, name, &mut self.issues) {
                self.parse_load_sheet(file, name, sh, false);
            }
        }
        // Необязательный лист: ошибка чтения, если лист есть, но повреждён; отсутствие — норма.
        if wb.workbook.has_sheet(OPTIONAL_LOAD_SHEET) {
            if let Some(sh) = open_sheet(wb, OPTIONAL_LOAD_SHEET, &mut self.issues) {
                self.parse_load_sheet(file, OPTIONAL_LOAD_SHEET, sh, true);
            }
        }
        if let Some(sh) = open_sheet(wb, MAIN_ROOM_SHEET, &mut self.issues) {
            self.parse_rooms_main(file, sh);
        }
    }

    /// Чтение листа нагрузки (основные листы и необязательный лист 3 курса).
    fn parse_load_sheet(&mut self, file: &str, sheet_name: &'static str, sheet: &SheetData, optional_sheet: bool) {
        let header_cols_labels: &[&str] = if optional_sheet {
            &["Компоненты программы", "Виды учебной нагрузки"]
        } else {
            &["Индекс", "Компоненты программы", "Виды учебной нагрузки"]
        };
        let _ = header_cols_labels;

        // Заголовки столбцов.
        let idx_col = if optional_sheet { None } else { first_col(sheet, |k| k == "индекс") };
        let disc_col = first_col(sheet, |k| k == "компоненты программы");
        let kind_col = first_col(sheet, |k| k == "виды учебной нагрузки");

        let mut ok = true;
        let mut header_rows: Vec<usize> = Vec::new();
        let c_disc = match disc_col {
            Some((r, c)) => {
                header_rows.push(r);
                Some(c)
            }
            None => {
                self.column_missing(file, sheet_name, "Компоненты программы", None);
                ok = false;
                None
            }
        };
        let c_kind = match kind_col {
            Some((r, c)) => {
                header_rows.push(r);
                Some(c)
            }
            None => {
                self.column_missing(file, sheet_name, "Виды учебной нагрузки", None);
                ok = false;
                None
            }
        };
        let c_idx = if optional_sheet {
            None
        } else {
            match idx_col {
                Some((r, c)) => {
                    header_rows.push(r);
                    Some(c)
                }
                None => {
                    self.column_missing(file, sheet_name, "Индекс", None);
                    ok = false;
                    None
                }
            }
        };

        let sem1_col = first_col(sheet, |k| k == "1 семестр");
        let sem2_col = first_col(sheet, |k| k == "2 семестр");
        let mut teacher_cols: Vec<(Option<usize>, &'static str)> = Vec::new(); // (col, label)
        if optional_sheet {
            // В необязательном листе столбец преподавателя без заголовка — B.
            teacher_cols.push((Some(1), "2 семестр"));
        } else {
            match (sem1_col, sem2_col) {
                (None, None) => {
                    self.column_missing(file, sheet_name, "1 семестр / 2 семестр", None);
                    ok = false;
                }
                _ => {
                    if let Some((r, c)) = sem1_col {
                        header_rows.push(r);
                        teacher_cols.push((Some(c), "1 семестр"));
                    }
                    if let Some((r, c)) = sem2_col {
                        header_rows.push(r);
                        teacher_cols.push((Some(c), "2 семестр"));
                    }
                }
            }
        }
        if !ok {
            if header_rows.is_empty() {
                self.header_not_found(file, sheet_name, "Индекс, Компоненты программы, Виды учебной нагрузки");
            }
            return;
        }
        let (Some(c_disc), Some(c_kind)) = (c_disc, c_kind) else { return };

        // Позиционные/подписанные столбцы основного листа.
        let course_found = if optional_sheet { None } else { first_col(sheet, |k| k == "курс") };
        let groups_found = if optional_sheet { None } else { first_col(sheet, |k| k == "кол-во групп") };
        let year_found = if optional_sheet { None } else { first_col(sheet, |k| k == "год набора") };
        for f in [course_found, groups_found, year_found].into_iter().flatten() {
            header_rows.push(f.0);
        }
        let c_course = course_found.map(|(_, c)| c).or(if optional_sheet { None } else { Some(3) });
        let c_groups = groups_found.map(|(_, c)| c).or(if optional_sheet { None } else { Some(4) });
        let c_year = year_found.map(|(_, c)| c).or(if optional_sheet { None } else { Some(2) });
        let header_row = header_rows.into_iter().max().unwrap_or(0);

        // Итоговые столбцы: «Всего ... семестр (час.)» (первый и второй) и «Итого».
        let total_cols = find_columns_where(sheet, |k| k.contains("всего") && k.contains("семестр"));
        let c_total1 = total_cols.first().map(|(_, c)| *c);
        let c_total2 = total_cols.get(1).map(|(_, c)| *c);
        let c_itogo = first_col(sheet, |k| k == "итого").map(|(_, c)| c);

        // Если заголовок растянут по вертикали (объединённые ячейки, как
        // C1:C7/D1:D7 в листе 3 курса), данные начинаются после объединения.
        let mut first_data_row = header_row + 1;
        for m in &sheet.merges {
            if m.start_row <= header_row && m.end_row >= header_row && (m.start_col == c_disc || m.start_col == c_kind) {
                first_data_row = first_data_row.max(m.end_row + 1);
            }
        }

        let mut rows_read = 0usize;
        let shifted_cols = if optional_sheet {
            None
        } else {
            match (c_year, c_course, c_groups, c_idx) {
                (Some(cy), Some(cc), Some(cg), Some(ci)) => {
                    Some((cy + 2, cc + 2, cg + 2, ci + 2, c_disc + 2))
                }
                _ => None,
            }
        };
        for row in first_data_row..sheet.row_count() {
            let normal_year_raw = c_year.map(|c| clean_cell(sheet, row, c)).unwrap_or_default();
            let normal_course_raw = c_course.map(|c| clean_cell(sheet, row, c)).unwrap_or_default();
            let normal_groups_raw = c_groups.map(|c| clean_cell(sheet, row, c)).unwrap_or_default();
            let normal_index_raw = c_idx.map(|c| clean_cell(sheet, row, c)).unwrap_or_default();
            let normal_kind_raw = clean_cell(sheet, row, c_kind);
            let normal_discipline_raw = clean_cell(sheet, row, c_disc);
            let is_numeric_label = |s: &str| {
                !s.is_empty()
                    && s.chars()
                        .all(|ch| ch.is_ascii_digit() || ch == '.' || ch == ',' || ch.is_whitespace())
            };
            let total_marker = [c_total1, c_total2, c_itogo]
                .into_iter()
                .flatten()
                .any(|c| number_cell(sheet, row, c).is_some());
            let normal_has_marker = !normal_year_raw.is_empty()
                || !normal_course_raw.is_empty()
                || !normal_groups_raw.is_empty()
                || !normal_index_raw.is_empty()
                || !normal_kind_raw.is_empty()
                || total_marker;
            let normal_candidate = !normal_discipline_raw.is_empty()
                && !is_numeric_label(&normal_discipline_raw)
                && normal_has_marker;
            let shifted_candidate = shifted_cols
                .map(|(sy, sc, sg, si, sd)| {
                    let year_raw = clean_cell(sheet, row, sy);
                    let course_raw = clean_cell(sheet, row, sc);
                    let groups_raw = clean_cell(sheet, row, sg);
                    let index_raw = clean_cell(sheet, row, si);
                    let discipline_raw = clean_cell(sheet, row, sd);
                    !discipline_raw.is_empty()
                        && !is_numeric_label(&discipline_raw)
                        && !index_raw.is_empty()
                        && (!year_raw.is_empty()
                            || !course_raw.is_empty()
                            || !groups_raw.is_empty())
                        && (parse_course(&course_raw).is_some()
                            || parse_year(&year_raw).is_some())
                })
                .unwrap_or(false);

            let (eff_year, eff_course, eff_groups, eff_idx, eff_disc, is_shifted) =
                if optional_sheet {
                    (None, None, None, None, c_disc, false)
                } else if shifted_candidate {
                    let (sy, sc, sg, si, sd) = shifted_cols.expect("shifted columns");
                    (Some(sy), Some(sc), Some(sg), Some(si), sd, true)
                } else if normal_candidate {
                    (c_year, c_course, c_groups, c_idx, c_disc, false)
                } else {
                    continue;
                };

            let year_raw = eff_year.map(|c| clean_cell(sheet, row, c)).unwrap_or_default();
            let course_raw = eff_course.map(|c| clean_cell(sheet, row, c)).unwrap_or_default();
            let groups_raw = eff_groups.map(|c| clean_cell(sheet, row, c)).unwrap_or_default();
            let index_raw = eff_idx.map(|c| clean_cell(sheet, row, c)).unwrap_or_default();
            let discipline_raw = clean_cell(sheet, row, eff_disc);
            let year = parse_year(&year_raw);
            let course = parse_course(&course_raw);
            if optional_sheet {
                // Необязательный лист не имеет столбцов года/курса/индекса;
                // отбрасываем только пустые строки и строку итогов.
                let dk = name_key(&discipline_raw);
                if dk.is_empty() || dk.starts_with("всего часов") || dk.starts_with("итого") {
                    continue;
                }
            }
            rows_read += 1;
            let row_num = row as u32 + 1;
            let base = Ctx { file: file.to_string(), sheet: sheet_name, row: row_num, column: "Компоненты программы" };

            // Не теряем строку нагрузки молча: некорректные/пустые
            // обязательные значения сохраняются в отчёте и блокируют импорт,
            // а сама строка остаётся в наборе с неизвестными полями (None).
            if !optional_sheet {
                if year_raw.is_empty() {
                    self.error(IssueCode::MissingRequiredValue,
                        &Ctx { column: "Год набора", ..base.clone() },
                        format!("В строке {} листа «{}» для дисциплины «{}» не указан год набора.", row_num, sheet_name, discipline_raw));
                } else if year.is_none() {
                    self.error(IssueCode::InvalidYear,
                        &Ctx { column: "Год набора", ..base.clone() },
                        format!("В строке {} листа «{}» для дисциплины «{}» не удалось распознать год набора из значения «{}»; год сохранён как неизвестный (null).", row_num, sheet_name, discipline_raw, year_raw));
                }
                if course_raw.is_empty() {
                    self.error(IssueCode::MissingRequiredValue,
                        &Ctx { column: "Курс", ..base.clone() },
                        format!("В строке {} листа «{}» для дисциплины «{}» не указан курс.", row_num, sheet_name, discipline_raw));
                } else if course.is_none() {
                    self.error(IssueCode::InvalidCourse,
                        &Ctx { column: "Курс", ..base.clone() },
                        format!("В строке {} листа «{}» для дисциплины «{}» не удалось распознать курс из значения «{}»; курс сохранён как неизвестный (null).", row_num, sheet_name, discipline_raw, course_raw));
                }
                if index_raw.is_empty() {
                    self.error(IssueCode::MissingRequiredValue,
                        &Ctx { column: "Индекс", ..base.clone() },
                        format!("В строке {} листа «{}» для дисциплины «{}» не указан индекс.", row_num, sheet_name, discipline_raw));
                }
            }

            let Some(disc_id) = self.get_or_create_discipline(&discipline_raw, &base) else { continue };

            // Вид нагрузки.
            let kind_raw = if is_shifted {
                String::new()
            } else {
                clean_cell(sheet, row, c_kind)
            };
            let (kind, unknown_kind) = classify_workload_kind(&kind_raw, &discipline_raw);
            if unknown_kind {
                let what = if kind_raw.is_empty() {
                    "не указан вид учебной нагрузки".to_string()
                } else {
                    format!("значение «{}» не распознано", kind_raw)
                };
                self.warn(IssueCode::UnknownLoadKind, &Ctx { column: "Виды учебной нагрузки", ..base.clone() },
                    format!("Для дисциплины «{}» (строка {}) {}; вид нагрузки сохранён как «other» (нераспознанный), исходное значение — «{}».", discipline_raw, row_num, what, kind_raw));
            }

            // Преподаватели.
            let row_teacher_cols: Vec<(Option<usize>, &'static str)> = if is_shifted {
                let mut cols = Vec::new();
                if let Some(c) = c_year {
                    cols.push((Some(c), "1 семестр"));
                }
                if let Some(c) = c_course {
                    cols.push((Some(c), "2 семестр"));
                }
                cols
            } else {
                teacher_cols.clone()
            };
            let mut teacher_ids: Vec<String> = Vec::new();
            let mut raw_parts: Vec<String> = Vec::new();
            for (col_opt, label) in &row_teacher_cols {
                let Some(col) = *col_opt else { continue };
                let raw_t = clean_cell(sheet, row, col);
                if raw_t.is_empty() {
                    continue;
                }
                raw_parts.push(raw_t.clone());
                let parsed = parse_workload_teachers(&raw_t);
                for fragment in &parsed.unparsed {
                    if is_absence_marker(fragment) {
                        continue;
                    }
                    self.warn(IssueCode::UnrecognizedTeacher, &Ctx { column: *label, ..base.clone() },
                        format!("В строке {} листа «{}» фрагмент «{}» не распознан как ФИО преподавателя и не учтён.", row_num, sheet_name, fragment));
                }
                if parsed.has_alternative && !parsed.names.is_empty() {
                    self.warn(IssueCode::AmbiguousTeacherChoice, &Ctx { column: *label, ..base.clone() },
                        format!("В строке {} листа «{}» для дисциплины «{}» указаны альтернативные преподаватели «{}»; сохранены все варианты — требуется выбрать одного.", row_num, sheet_name, discipline_raw, raw_t));
                }
                for name in &parsed.names {
                    if let Some(tid) = self.register_teacher(name, false, true, &Ctx { column: *label, ..base.clone() }) {
                        if !teacher_ids.contains(&tid) {
                            teacher_ids.push(tid);
                        }
                    }
                }
            }
            let teachers_raw = if raw_parts.is_empty() { None } else { Some(raw_parts.join(" | ")) };
            if teacher_ids.is_empty() {
                let col_label = row_teacher_cols.first().map(|(_, l)| *l).unwrap_or("1 семестр");
                let shown = teachers_raw.as_deref().unwrap_or("(пусто)");
                self.warn(IssueCode::WorkloadWithoutTeacher, &Ctx { column: col_label, ..base.clone() },
                    format!("В строке {} листа «{}» для дисциплины «{}» не указан преподаватель (в источнике: «{}»).", row_num, sheet_name, discipline_raw, shown));
            }

            // Количество групп.
            let mut groups_count: Option<u32> = None;
            if !groups_raw.is_empty() {
                match leading_u32(&groups_raw) {
                    Some(n) => groups_count = Some(n),
                    None => {
                        self.warn(IssueCode::InvalidGroupsCount, &Ctx { column: "Кол-во групп", ..base.clone() },
                            format!("В строке {} листа «{}» не удалось распознать количество групп из значения «{}»; значение сохранено как исходный текст, количество — неизвестно (null).", row_num, sheet_name, groups_raw));
                    }
                }
            }

            let value_or_none = |c: Option<usize>| c.and_then(|c| number_cell(sheet, row, c));
            let id = format!("workload-{}", self.counters.workload + 1);
            self.counters.workload += 1;
            self.dataset.workload.push(WorkloadItem {
                id,
                discipline_id: Some(disc_id),
                discipline_name: discipline_raw,
                teacher_ids,
                teachers_raw,
                kind,
                kind_raw,
                index_raw: if index_raw.is_empty() { None } else { Some(index_raw) },
                year,
                course,
                course_raw: if course_raw.is_empty() { None } else { Some(course_raw) },
                groups_count,
                groups_count_raw: if groups_raw.is_empty() { None } else { Some(groups_raw) },
                hours_sem1: value_or_none(c_total1),
                hours_sem2: value_or_none(c_total2),
                total_hours: value_or_none(c_itogo),
                source: SourceRef { file: file.to_string(), sheet: sheet_name.to_string(), row: row_num },
            });
        }
        self.bump_rows(sheet_name, rows_read);
    }

    /// Лист «Кабинеты 26-27» основного файла: название в столбце A,
    /// вместимость — в столбцах «Кол-во мест», строки-разделы задают корпус.
    fn parse_rooms_main(&mut self, file: &str, sheet: &SheetData) {
        const SH: &str = "Кабинеты 26-27";
        let cap_cols: Vec<usize> = find_columns_where(sheet, |k| k.starts_with("кол-во мест"))
            .into_iter()
            .map(|(_, c)| c)
            .collect();
        if cap_cols.is_empty() {
            self.column_missing(file, SH, "Кол-во мест", None);
            return;
        }
        let header_row = find_columns_where(sheet, |k| k.starts_with("кол-во мест"))
            .into_iter()
            .map(|(r, _)| r)
            .max()
            .unwrap_or(0);

        let mut current_building: Option<String> = None;
        let mut rows_read = 0usize;
        for row in (header_row + 1)..sheet.row_count() {
            let name = clean_cell(sheet, row, 0);
            if name.is_empty() {
                continue;
            }
            let row_num = row as u32 + 1;
            let cap_raws: Vec<String> = cap_cols.iter().map(|&c| clean_cell(sheet, row, c)).filter(|s| !s.is_empty()).collect();
            let row_len = sheet.rows.get(row).map(|r| r.len()).unwrap_or(0);
            let has_other_data = (1..row_len).any(|c| !clean_cell(sheet, row, c).is_empty());
            let lower_name = fold(&name);
            let looks_like_room = lower_name.starts_with("ауд")
                || lower_name.starts_with("каб")
                || name.chars().any(|c| c.is_ascii_digit());
            if cap_raws.is_empty() && !has_other_data && !looks_like_room {
                // Строка-раздел (например, «Московская», «Цветной бульвар»):
                // в ней заполнено только название корпуса.
                current_building = Some(name);
                continue;
            }
            let mut capacity: Option<u32> = None;
            let mut nonnumeric = false;
            for raw in &cap_raws {
                match leading_u32(raw) {
                    Some(n) => capacity = Some(capacity.unwrap_or(0).saturating_add(n)),
                    None => nonnumeric = true,
                }
            }
            if nonnumeric {
                capacity = None;
            }
            rows_read += 1;
            let ctx = Ctx { file: file.to_string(), sheet: SH, row: row_num, column: "Кол-во мест" };
            if capacity.is_none() {
                let message = if cap_raws.is_empty() {
                    format!("Для аудитории «{}» (строка {}) не указано количество мест; характеристика сохранена как неизвестная (null).", name, row_num)
                } else {
                    format!("Для аудитории «{}» (строка {}) не удалось распознать количество мест из значения «{}»; характеристика сохранена как неизвестная (null).", name, row_num, cap_raws.join(" / "))
                };
                self.warn(IssueCode::UnknownRoomCharacteristic, &ctx, message);
            }
            let capacity_raw = if cap_raws.is_empty() { None } else { Some(cap_raws.join(" / ")) };
            let room = Room {
                id: String::new(),
                name: name.clone(),
                building: current_building.clone(),
                capacity,
                capacity_raw,
                computers_power: None,
                floor: None,
                shift1_available: None,
                shift2_available: None,
                days: Vec::new(),
                sources: vec![SourceRef { file: file.to_string(), sheet: SH.to_string(), row: row_num }],
            };
            self.add_room(room, &ctx);
        }
        self.bump_rows(SH, rows_read);
    }

    // ------------------------------------------------------------------
    // Межфайловые проверки
    // ------------------------------------------------------------------

    fn cross_checks(&mut self) {
        let (Some(add_file), Some(main_file)) = (self.additional_file.clone(), self.main_file.clone()) else {
            return;
        };
        let _ = main_file;

        // 1. Покрытие предложений учебного плана нагрузкой основного файла.
        // Учитываем не только дисциплину и курс, но и специальность строки
        // нагрузки (если её можно определить по индексу/коду группы).
        let mut warns: Vec<Issue> = Vec::new();
        for o in &self.dataset.offerings {
            if self.discipline_key(&o.discipline_id).is_empty() {
                continue;
            }
            let covered = self.dataset.workload.iter().any(|w| {
                w.discipline_id.as_deref() == Some(o.discipline_id.as_str())
                    && (o.course.is_none() || w.course.is_none() || w.course == o.course)
                    && self.workload_specialty_compatible(o, w)
            });
            if !covered {
                let dname = self.discipline_name(&o.discipline_id);
                let course = o.course.map(course_label).unwrap_or_else(|| "—".to_string());
                warns.push(Issue::warning(
                    IssueCode::WorkloadMissingForOffering,
                    add_file.as_str(),
                    Some("Предметы"),
                    Some(o.source.row),
                    Some("Предмет"),
                    format!(
                        "Для дисциплины «{}» (специальность «{}», {}) не найдено строки учебной нагрузки в листах нагрузки основного файла. Проверьте, что нагрузка по дисциплине внесена в основной файл.",
                        dname, o.specialty, course
                    ),
                ));
            }
        }
        self.issues.extend(warns);

        // 2. Расхождение преподавателей между файлами.
        // Сравниваем полные идентификаторы преподавателей: совпадение только
        // фамилии или частичное пересечение списков не считается совпадением.
        let mut warns: Vec<Issue> = Vec::new();
        for a in &self.dataset.assignments {
            let Some(oid) = a.offering_id.as_deref() else { continue };
            let Some(o) = self.dataset.offerings.iter().find(|o| o.id == oid) else { continue };
            let Some(course) = o.course else { continue };
            let rows: Vec<&WorkloadItem> = self
                .dataset
                .workload
                .iter()
                .filter(|w| {
                    w.discipline_id.as_deref() == Some(o.discipline_id.as_str())
                        && w.course == Some(course)
                        && self.workload_specialty_compatible(o, w)
                })
                .collect();
            if rows.is_empty() {
                continue;
            }
            let wl_ids: BTreeSet<String> = rows
                .iter()
                .flat_map(|w| w.teacher_ids.iter().cloned())
                .collect();
            let as_ids: BTreeSet<String> = a.teacher_ids.iter().cloned().collect();
            if wl_ids.is_empty() || as_ids.is_empty() || wl_ids == as_ids {
                continue;
            }
            let dname = self.discipline_name(&o.discipline_id);
            let row_num = a.sources.first().map(|s| s.row).unwrap_or(0);
            warns.push(Issue::warning(
                IssueCode::TeacherMismatchBetweenFiles,
                add_file.as_str(),
                Some("Преподы актуально"),
                Some(row_num),
                Some("Преподаватель"),
                format!(
                    "Расхождение преподавателей: в листе «Преподы актуально» (строка {}) для дисциплины «{}» ({}) указаны: {}; в листах нагрузки основного файла для неё указаны: {}. Назначение и нагрузка сохранены как в источниках.",
                    row_num,
                    dname,
                    course_label(course),
                    self.teacher_names_for_ids(&as_ids),
                    self.teacher_names_for_ids(&wl_ids)
                ),
            ));
        }
        self.issues.extend(warns);
    }

    fn teacher_names_for_ids(&self, ids: &BTreeSet<String>) -> String {
        let mut names: Vec<String> = ids
            .iter()
            .map(|id| {
                self.dataset
                    .teachers
                    .iter()
                    .find(|t| &t.id == id)
                    .map(|t| t.full_name.clone())
                    .unwrap_or_else(|| id.clone())
            })
            .collect();
        names.sort();
        names.join(", ")
    }

    /// Коды/названия специальности, которые могут встречаться в «Индексе»
    /// строки нагрузки (например, «КБ/ИИ», «РПО», «КГД», «ИМ»).
    fn offering_specialty_tokens(&self, specialty: &str) -> BTreeSet<String> {
        let spec_key = specialty_key(specialty);
        if spec_key.is_empty() {
            return BTreeSet::new();
        }
        let mut tokens = specialty_alias_tokens(&spec_key);
        for g in &self.dataset.groups {
            if specialty_key(&g.specialty) == spec_key {
                if let Some(code) = group_code_from_name(&g.name) {
                    tokens.insert(code);
                }
            }
        }
        tokens
    }

    fn known_specialty_tokens(&self) -> BTreeSet<String> {
        let mut known = BTreeSet::new();
        for g in &self.dataset.groups {
            if let Some(code) = group_code_from_name(&g.name) {
                known.insert(code);
            }
            known.extend(specialty_alias_tokens(&specialty_key(&g.specialty)));
        }
        for o in &self.dataset.offerings {
            known.extend(specialty_alias_tokens(&specialty_key(&o.specialty)));
        }
        known
    }

    /// Совместима ли строка нагрузки с предложением по специальности.
    /// Если специальность строки надёжно определить нельзя (например,
    /// «Индекс 1» или «ОП.09»), строка не отбрасывается.
    fn workload_specialty_compatible(&self, o: &Offering, w: &WorkloadItem) -> bool {
        let expected = self.offering_specialty_tokens(&o.specialty);
        if expected.is_empty() {
            return true;
        }
        let tokens = workload_index_tokens(w.index_raw.as_deref());
        if tokens.is_empty() {
            return true;
        }
        let known = self.known_specialty_tokens();
        let recognized: Vec<&String> = tokens
            .iter()
            .filter(|t| known.contains(*t) || is_specialty_code_token(t) || is_specialty_name_token(t))
            .collect();
        if recognized.is_empty() {
            return true;
        }
        recognized.iter().any(|t| expected.contains(*t))
    }
}

/// Код группы из названия вида `26/КБ 1` → `кб`.
fn group_code_from_name(name: &str) -> Option<String> {
    let (_, rest) = name.split_once('/')?;
    let token = rest.split_whitespace().next()?;
    let code: String = fold(token)
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect();
    if code.is_empty() {
        None
    } else {
        Some(code)
    }
}

/// Токены специальности для сопоставления с кодами групп/индексами нагрузки.
fn specialty_alias_tokens(spec_key: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    if spec_key.is_empty() {
        return out;
    }
    out.insert(spec_key.to_string());
    if spec_key.contains("кибербез") {
        out.insert("кб".to_string());
    }
    if spec_key.contains("искусствен") || spec_key.contains("искуствен") {
        out.insert("ии".to_string());
    }
    if spec_key.contains("дизайн") {
        out.insert("кгд".to_string());
    }
    if spec_key.contains("реклам") {
        out.insert("им".to_string());
    }
    if spec_key.contains("юрист") {
        out.insert("цю".to_string());
    }
    if spec_key.starts_with("рпо") || spec_key.contains("программ") {
        out.insert("рпо".to_string());
    }
    out
}

/// Короткий буквенный код специальности (например, `КБ`, `ИИ`, `КГД`, `ИМ`).
fn is_specialty_code_token(token: &str) -> bool {
    let count = token.chars().count();
    (2..=4).contains(&count)
        && token.chars().all(|c| c.is_alphabetic())
        && !matches!(token, "да" | "нет")
}

/// Название специальности (полное или основа слова), даже если её нет
/// в справочнике групп/предложений конкретного набора.
fn is_specialty_name_token(token: &str) -> bool {
    ["программ", "дизайн", "реклам", "юрист", "кибербез", "искусствен", "искуствен"]
        .iter()
        .any(|root| token.contains(root))
}

/// Токены столбца «Индекс» строки нагрузки: `РПО`, `КБ/ИИ`, `ИМ 1 к` и т.п.
fn workload_index_tokens(index_raw: Option<&str>) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let Some(raw) = index_raw else { return out };
    let text = fold(&clean_text(raw));
    if text.is_empty() {
        return out;
    }
    out.insert(text.clone());
    for part in text.split(|c: char| matches!(c, '/' | '\\' | ',' | ';')) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        out.insert(part.to_string());
        if let Some(first) = part.split_whitespace().next() {
            let token: String = first.chars().filter(|c| c.is_alphanumeric()).collect();
            if !token.is_empty() {
                out.insert(token);
            }
        }
    }
    out
}

/// Результат сопоставления назначения с предложением.
#[derive(Default)]
struct OfferingResolution {
    offering_id: Option<String>,
    offering_discipline_id: Option<String>,
    warnings: Vec<(IssueCode, &'static str, String)>,
    error: Option<(IssueCode, &'static str, String)>,
}

/// Связаны ли названия дисциплин отношением «одно входит в другое по словам».
fn keys_related_by_containment(a: &str, b: &str) -> bool {
    if a.is_empty() || b.is_empty() || a == b {
        return false;
    }
    let contains = |hay: &str, needle: &str| -> bool {
        hay.starts_with(&format!("{} ", needle))
            || hay.starts_with(&format!("{}(", needle))
            || hay.starts_with(&format!("{}+", needle))
            || hay.ends_with(&format!(" {}", needle))
            || hay.contains(&format!(" {} ", needle))
            || hay.contains(&format!(" {}", needle))
    };
    contains(b, a) || contains(a, b)
}

/// Значение роли в виде строки (для отчётов/тестов).
pub fn role_title(role: SourceRole) -> &'static str {
    role.title_ru()
}
