//! Этап 3: повторная проверка уже нормализованного набора данных.
//!
//! Проверки не зависят от исходных файлов и запускаются как при
//! предварительной проверке (для тестов и диагностики), так и перед
//! подтверждением импорта. Ошибки (`Error`) блокируют подтверждение,
//! предупреждения (`Warning`) — нет.
//!
//! Модуль ничего не исправляет и не придумывает: он только фиксирует
//! нарушения инвариантов набора данных.

use crate::model::*;
use crate::normalize::{fold, name_key, specialty_key};
use crate::report::{Issue, IssueCode, Severity};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

const DATASET_FILE: &str = "(набор данных)";

fn issue_for(
    severity: Severity,
    code: IssueCode,
    source: Option<&SourceRef>,
    column: Option<&str>,
    message: impl Into<String>,
) -> Issue {
    match source {
        Some(s) => Issue::new(
            severity,
            code,
            s.file.as_str(),
            Some(s.sheet.as_str()),
            Some(s.row),
            column,
            message,
        ),
        None => Issue::new(
            severity,
            code,
            DATASET_FILE,
            None::<&str>,
            None::<u32>,
            column,
            message,
        ),
    }
}

fn err(code: IssueCode, source: Option<&SourceRef>, column: Option<&str>, message: impl Into<String>) -> Issue {
    issue_for(Severity::Error, code, source, column, message)
}

fn warn(code: IssueCode, source: Option<&SourceRef>, column: Option<&str>, message: impl Into<String>) -> Issue {
    issue_for(Severity::Warning, code, source, column, message)
}

/// Полная повторная проверка набора данных.
pub fn validate_dataset(dataset: &Dataset) -> Vec<Issue> {
    let mut issues = Vec::new();

    if dataset.is_empty() {
        issues.push(err(
            IssueCode::MissingRequiredValue,
            None,
            None,
            "Набор данных пуст: в исходных файлах нет ни одной строки данных. Такой импорт не может заменить сохранённый набор.",
        ));
    }

    // ------------------------------------------------------------------
    // Справочники идентификаторов
    // ------------------------------------------------------------------
    let group_ids: HashSet<&str> = dataset.groups.iter().map(|g| g.id.as_str()).collect();
    let teacher_ids: HashSet<&str> = dataset.teachers.iter().map(|t| t.id.as_str()).collect();
    let teacher_names: HashMap<&str, &str> = dataset
        .teachers
        .iter()
        .map(|t| (t.id.as_str(), t.full_name.as_str()))
        .collect();
    let discipline_ids: HashSet<&str> = dataset.disciplines.iter().map(|d| d.id.as_str()).collect();
    let discipline_names: HashMap<&str, &str> = dataset
        .disciplines
        .iter()
        .map(|d| (d.id.as_str(), d.name.as_str()))
        .collect();
    let offering_ids: HashSet<&str> = dataset.offerings.iter().map(|o| o.id.as_str()).collect();

    // ------------------------------------------------------------------
    // Группы
    // ------------------------------------------------------------------
    let mut seen_group_ids: HashSet<&str> = HashSet::new();
    let mut seen_group_keys: HashMap<String, &str> = HashMap::new();
    for g in &dataset.groups {
        let src = g.sources.first();
        if !seen_group_ids.insert(g.id.as_str()) {
            issues.push(err(IssueCode::DuplicateGroup, src, Some("Номер группы"),
                format!("Идентификатор группы «{}» встречается более одного раза.", g.id)));
        }
        if name_key(&g.name).is_empty() {
            issues.push(err(IssueCode::MissingRequiredValue, src, Some("Номер группы"),
                format!("У группы «{}» пустое название.", g.id)));
        } else if let Some(prev) = seen_group_keys.insert(name_key(&g.name), g.id.as_str()) {
            issues.push(err(IssueCode::DuplicateGroup, src, Some("Номер группы"),
                format!("Группа «{}» ({}) повторяет уже существующую группу с тем же названием ({}).", g.name, g.id, prev)));
        }
        match g.course {
            Some(c) if (1..=9).contains(&c) => {}
            Some(c) => issues.push(err(IssueCode::InvalidCourse, src, Some("Курс"),
                format!("У группы «{}» некорректный курс {}.", g.name, c))),
            None => issues.push(err(IssueCode::MissingRequiredValue, src, Some("Курс"),
                format!("У группы «{}» не определён курс.", g.name))),
        }
        if g.specialty.trim().is_empty() {
            issues.push(err(IssueCode::MissingRequiredValue, src, Some("Специальность"),
                format!("У группы «{}» не указана специальность.", g.name)));
        }
        match g.student_count {
            Some(n) if n <= 100_000 => {}
            Some(n) => issues.push(err(IssueCode::InvalidStudentCount, src, Some("Количество студентов"),
                format!("У группы «{}» некорректное количество студентов: {}.", g.name, n))),
            None => issues.push(err(IssueCode::MissingRequiredValue, src, Some("Количество студентов"),
                format!("У группы «{}» не указано количество студентов.", g.name))),
        }
        for gid in &g.online_coalescing_group_ids {
            if !group_ids.contains(gid.as_str()) {
                issues.push(err(IssueCode::UnknownCoalescingGroup, src, Some("Совмещение на онлайн"),
                    format!("Группа «{}» ссылается на несуществующую группу объединения «{}».", g.name, gid)));
            }
        }
    }

    // ------------------------------------------------------------------
    // Преподаватели
    // ------------------------------------------------------------------
    let mut seen_teacher_ids: HashSet<&str> = HashSet::new();
    let mut seen_teacher_keys: HashMap<String, &str> = HashMap::new();
    for t in &dataset.teachers {
        let src = t.sources.first();
        if !seen_teacher_ids.insert(t.id.as_str()) {
            issues.push(err(IssueCode::PossibleDuplicateTeacher, src, None,
                format!("Идентификатор преподавателя «{}» встречается более одного раза.", t.id)));
        }
        let key = name_key(&t.full_name);
        if key.is_empty() {
            issues.push(err(IssueCode::MissingRequiredValue, src, None,
                format!("У преподавателя «{}» пустое ФИО.", t.id)));
        } else if let Some(prev) = seen_teacher_keys.insert(key, t.id.as_str()) {
            issues.push(err(IssueCode::PossibleDuplicateTeacher, src, None,
                format!("Преподаватель «{}» ({}) дублирует запись «{}» с тем же ФИО.", t.full_name, t.id, prev)));
        }
    }

    // ------------------------------------------------------------------
    // Дисциплины и предложения учебного плана
    // ------------------------------------------------------------------
    let mut seen_discipline_ids: HashSet<&str> = HashSet::new();
    let mut seen_discipline_keys: HashMap<String, &str> = HashMap::new();
    for d in &dataset.disciplines {
        let src = d.sources.first();
        if !seen_discipline_ids.insert(d.id.as_str()) {
            issues.push(err(IssueCode::PossibleDuplicateDiscipline, src, None,
                format!("Идентификатор дисциплины «{}» встречается более одного раза.", d.id)));
        }
        if name_key(&d.name).is_empty() {
            issues.push(err(IssueCode::MissingRequiredValue, src, None,
                format!("У дисциплины «{}» пустое название.", d.id)));
        } else if let Some(prev) = seen_discipline_keys.insert(name_key(&d.name), d.id.as_str()) {
            issues.push(err(IssueCode::PossibleDuplicateDiscipline, src, None,
                format!("Дисциплина «{}» ({}) дублирует запись «{}» с тем же названием.", d.name, d.id, prev)));
        }
        for oid in &d.offering_ids {
            if !offering_ids.contains(oid.as_str()) {
                issues.push(err(IssueCode::DuplicateOffering, src, None,
                    format!("Дисциплина «{}» ссылается на несуществующее предложение «{}».", d.name, oid)));
            }
        }
        if let Some(p) = d.pairs_per_week {
            if !p.is_finite() || p < 0.0 || p.fract() != 0.0 {
                issues.push(err(IssueCode::InvalidPairCount, src, None,
                    format!("У дисциплины «{}» некорректное агрегированное количество пар: {}.", d.name, p)));
            }
        }
    }

    let mut seen_offering_ids: HashSet<&str> = HashSet::new();
    let mut seen_offering_keys: HashMap<(String, String, Option<u32>), &str> = HashMap::new();
    for o in &dataset.offerings {
        let src = Some(&o.source);
        if !seen_offering_ids.insert(o.id.as_str()) {
            issues.push(err(IssueCode::DuplicateOffering, src, Some("Предмет"),
                format!("Идентификатор предложения «{}» встречается более одного раза.", o.id)));
        }
        if !discipline_ids.contains(o.discipline_id.as_str()) {
            issues.push(err(IssueCode::MissingRequiredValue, src, Some("Предмет"),
                format!("Предложение «{}» ссылается на несуществующую дисциплину «{}».", o.id, o.discipline_id)));
        }
        if specialty_key(&o.specialty).is_empty() {
            issues.push(err(IssueCode::MissingRequiredValue, src, Some("Специальность"),
                format!("Для предложения «{}» не указана специальность.", o.id)));
        }
        match o.course {
            Some(c) if (1..=9).contains(&c) => {}
            Some(c) => issues.push(err(IssueCode::InvalidCourse, src, Some("1 курс"),
                format!("Для предложения «{}» некорректный курс {}.", o.id, c))),
            None => issues.push(err(IssueCode::MissingRequiredValue, src, Some("1 курс"),
                format!("Для предложения «{}» не указан курс.", o.id))),
        }
        match o.pairs_per_week {
            Some(p) if !p.is_finite() || p < 0.0 || p.fract() != 0.0 => {
                issues.push(err(IssueCode::InvalidPairCount, src, Some("Количество пар в неделю (по КУГу)"),
                    format!("Для предложения «{}» некорректное количество пар в неделю: {}.", o.id, p)));
            }
            Some(0.0) => {
                issues.push(warn(IssueCode::ZeroPairCount, src, Some("Количество пар в неделю (по КУГу)"),
                    format!("Для предложения «{}» указано нулевое количество пар в неделю.", o.id)));
            }
            Some(_) => {}
            None => {
                let raw_known = o
                    .pairs_per_week_raw
                    .as_deref()
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false);
                if !raw_known {
                    issues.push(err(IssueCode::MissingRequiredValue, src, Some("Количество пар в неделю (по КУГу)"),
                        format!("Для предложения «{}» не определено количество пар в неделю.", o.id)));
                }
                // Иначе исходное значение нечисловое (например, «а») — это
                // уже предупреждение UnknownPairCount на этапе преобразования.
            }
        }
        let key = (
            o.discipline_id.clone(),
            specialty_key(&o.specialty),
            o.course,
        );
        if let Some(prev) = seen_offering_keys.insert(key, o.id.as_str()) {
            issues.push(err(IssueCode::DuplicateOffering, src, Some("Предмет"),
                format!("Предложение «{}» дублирует уже существующее «{}» (та же дисциплина, специальность и курс).", o.id, prev)));
        }
    }

    // ------------------------------------------------------------------
    // Назначения
    // ------------------------------------------------------------------
    let mut seen_assignment_ids: HashSet<&str> = HashSet::new();
    let mut seen_assignment_keys: HashSet<(String, Vec<String>, Vec<String>)> = HashSet::new();
    let mut group_teacher_map: BTreeMap<(String, String), (u32, BTreeSet<String>)> = BTreeMap::new();
    for a in &dataset.assignments {
        let src = a.sources.first();
        if !seen_assignment_ids.insert(a.id.as_str()) {
            issues.push(err(IssueCode::DuplicateAssignment, src, Some("Преподаватель"),
                format!("Идентификатор назначения «{}» встречается более одного раза.", a.id)));
        }
        if !discipline_ids.contains(a.discipline_id.as_str()) {
            issues.push(err(IssueCode::MissingRequiredValue, src, Some("Предмет"),
                format!("Назначение «{}» ссылается на несуществующую дисциплину «{}».", a.id, a.discipline_id)));
        }
        if let Some(oid) = &a.offering_id {
            if !offering_ids.contains(oid.as_str()) {
                issues.push(err(IssueCode::OfferingNotFound, src, Some("Предмет"),
                    format!("Назначение «{}» ссылается на несуществующее предложение учебного плана «{}».", a.id, oid)));
            }
        }
        if a.teacher_ids.is_empty() {
            issues.push(err(IssueCode::MissingRequiredValue, src, Some("Преподаватель"),
                format!("В назначении «{}» не указан ни один преподаватель.", a.id)));
        }
        for tid in &a.teacher_ids {
            if !teacher_ids.contains(tid.as_str()) {
                issues.push(err(IssueCode::UnrecognizedTeacher, src, Some("Преподаватель"),
                    format!("Назначение «{}» ссылается на несуществующего преподавателя «{}».", a.id, tid)));
            }
        }
        if a.group_ids.is_empty() && a.unresolved_groups.is_empty() {
            issues.push(err(IssueCode::AssignmentWithoutGroups, src, Some("Группы, которые ведет преподаватель"),
                format!("Назначение «{}» не привязано ни к одной группе.", a.id)));
        }
        for gid in &a.group_ids {
            if !group_ids.contains(gid.as_str()) {
                issues.push(err(IssueCode::UnknownGroupReference, src, Some("Группы, которые ведет преподаватель"),
                    format!("Назначение «{}» ссылается на несуществующую группу «{}».", a.id, gid)));
            }
        }
        let mut sorted_groups = a.group_ids.clone();
        sorted_groups.sort();
        let mut sorted_teachers = a.teacher_ids.clone();
        sorted_teachers.sort();
        let key = (a.discipline_id.clone(), sorted_groups, sorted_teachers);
        if !seen_assignment_keys.insert(key) {
            issues.push(err(IssueCode::DuplicateAssignment, src, Some("Преподаватель"),
                format!("Назначение «{}» полностью повторяет уже существующее назначение.", a.id)));
        }
        let row = src.map(|s| s.row).unwrap_or(0);
        let teacher_set: BTreeSet<String> = a.teacher_ids.iter().cloned().collect();
        for gid in &a.group_ids {
            let ck = (a.discipline_id.clone(), gid.clone());
            match group_teacher_map.get(&ck) {
                Some((prev_row, prev_set)) if prev_set != &teacher_set => {
                    let names = |set: &BTreeSet<String>| {
                        set.iter()
                            .map(|id| teacher_names.get(id.as_str()).copied().unwrap_or(id.as_str()))
                            .collect::<Vec<_>>()
                            .join(", ")
                    };
                    issues.push(err(IssueCode::AssignmentConflict, src, Some("Преподаватель"),
                        format!("Конфликт назначений: для дисциплины «{}» в группе «{}» указаны разные преподаватели (строки {} и {}): «{}» и «{}».",
                            discipline_names.get(a.discipline_id.as_str()).copied().unwrap_or(a.discipline_id.as_str()),
                            gid, prev_row, row, names(prev_set), names(&teacher_set))));
                }
                Some(_) => {}
                None => {
                    group_teacher_map.insert(ck, (row, teacher_set.clone()));
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // Нагрузка
    // ------------------------------------------------------------------
    let mut seen_workload_ids: HashSet<&str> = HashSet::new();
    for w in &dataset.workload {
        let src = Some(&w.source);
        if !seen_workload_ids.insert(w.id.as_str()) {
            issues.push(err(IssueCode::WorkloadWithoutTeacher, src, Some("Компоненты программы"),
                format!("Идентификатор строки нагрузки «{}» встречается более одного раза.", w.id)));
        }
        if name_key(&w.discipline_name).is_empty() {
            issues.push(err(IssueCode::MissingRequiredValue, src, Some("Компоненты программы"),
                format!("В строке нагрузки «{}» пустое название дисциплины.", w.id)));
        }
        if let Some(did) = &w.discipline_id {
            if !discipline_ids.contains(did.as_str()) {
                issues.push(err(IssueCode::MissingRequiredValue, src, Some("Компоненты программы"),
                    format!("Строка нагрузки «{}» ссылается на несуществующую дисциплину «{}».", w.id, did)));
            }
        }
        if let Some(year) = w.year {
            if !(2000..=2100).contains(&year) {
                issues.push(err(IssueCode::InvalidYear, src, Some("Год набора"),
                    format!("В строке нагрузки «{}» некорректный год набора {}.", w.id, year)));
            }
        }
        if let Some(course) = w.course {
            if !(1..=9).contains(&course) {
                issues.push(err(IssueCode::InvalidCourse, src, Some("Курс"),
                    format!("В строке нагрузки «{}» некорректный курс {}.", w.id, course)));
            }
        }
        for tid in &w.teacher_ids {
            if !teacher_ids.contains(tid.as_str()) {
                issues.push(err(IssueCode::UnrecognizedTeacher, src, Some("1 семестр"),
                    format!("Строка нагрузки «{}» ссылается на несуществующего преподавателя «{}».", w.id, tid)));
            }
        }
        if w.kind == WorkloadKind::Other {
            issues.push(warn(IssueCode::UnknownLoadKind, src, Some("Виды учебной нагрузки"),
                format!("В строке нагрузки «{}» вид нагрузки не распознан (значение «{}»).", w.id, w.kind_raw)));
        }
        for (label, value) in [("Всего семестр (час.)", w.hours_sem1), ("Всего семестр (час.)", w.hours_sem2), ("Итого", w.total_hours)] {
            if let Some(v) = value {
                if !v.is_finite() || v < 0.0 {
                    issues.push(err(IssueCode::InvalidPairCount, src, Some(label),
                        format!("В строке нагрузки «{}» некорректное количество часов: {}.", w.id, v)));
                }
            }
        }
    }

    // ------------------------------------------------------------------
    // Аудитории
    // ------------------------------------------------------------------
    let mut seen_room_ids: HashSet<&str> = HashSet::new();
    let mut seen_room_keys: HashMap<String, &str> = HashMap::new();
    for r in &dataset.rooms {
        let src = r.sources.first();
        if !seen_room_ids.insert(r.id.as_str()) {
            issues.push(err(IssueCode::DuplicateRoom, src, Some("Кабинет"),
                format!("Идентификатор аудитории «{}» встречается более одного раза.", r.id)));
        }
        if name_key(&r.name).is_empty() {
            issues.push(err(IssueCode::MissingRequiredValue, src, Some("Кабинет"),
                format!("У аудитории «{}» пустое название.", r.id)));
        } else if let Some(prev) = seen_room_keys.insert(name_key(&r.name), r.id.as_str()) {
            issues.push(err(IssueCode::DuplicateRoom, src, Some("Кабинет"),
                format!("Аудитория «{}» ({}) дублирует запись «{}» с тем же названием.", r.name, r.id, prev)));
        }
        if r.capacity.is_none() {
            issues.push(warn(IssueCode::UnknownRoomCharacteristic, src, Some("Количество мест с компьютерами"),
                format!("У аудитории «{}» неизвестно количество мест с компьютерами.", r.name)));
        }
        if r.computers_power.as_deref().map(|s| s.trim().is_empty()).unwrap_or(true) {
            issues.push(warn(IssueCode::UnknownRoomCharacteristic, src, Some("Мощность компьютеров"),
                format!("У аудитории «{}» неизвестна мощность компьютеров.", r.name)));
        }
    }

    // Устойчивая сортировка: ошибки раньше предупреждений, затем по месту.
    issues.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.sheet.cmp(&b.sheet))
            .then_with(|| a.row.cmp(&b.row))
            .then_with(|| a.code.cmp(&b.code))
            .then_with(|| a.message.cmp(&b.message))
    });
    issues
}

/// Только критические ошибки повторной проверки (для подтверждения).
pub fn validation_errors(dataset: &Dataset) -> Vec<Issue> {
    validate_dataset(dataset)
        .into_iter()
        .filter(|i| i.severity == Severity::Error)
        .collect()
}

/// Вспомогательная проверка: есть ли в наборе данные по всем основным
/// сущностям (используется в тестах и диагностике).
pub fn dataset_is_populated(dataset: &Dataset) -> bool {
    !dataset.groups.is_empty()
        && !dataset.teachers.is_empty()
        && !dataset.disciplines.is_empty()
        && !dataset.offerings.is_empty()
        && !dataset.assignments.is_empty()
        && !dataset.workload.is_empty()
        && !dataset.rooms.is_empty()
}

/// Нормализованная подпись набора (для отладочных сообщений).
pub fn dataset_fingerprint(dataset: &Dataset) -> String {
    let s = dataset.summary();
    format!(
        "groups={}, teachers={}, disciplines={}, offerings={}, rooms={}, assignments={}, workload={}",
        s.groups, s.teachers, s.disciplines, s.offerings, s.rooms, s.assignments, s.workload
    )
}

/// Строка из набора данных (для проверки непустых значений в тестах).
pub fn fold_name(s: &str) -> String {
    fold(s)
}
