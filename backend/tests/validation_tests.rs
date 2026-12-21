mod common;

use common::*;
use import_backend::model::{Dataset, Teacher, WorkloadKind};
use import_backend::report::{Issue, IssueCode, Severity};
use import_backend::validate::validate_dataset;

fn staged_base() -> Dataset {
    let (service, response) = preview_base();
    assert_eq!(response.report.summary.errors, 0);
    service.data(response.import_id).unwrap().dataset
}

fn errors(ds: &Dataset, code: IssueCode) -> Vec<Issue> {
    validate_dataset(ds)
        .into_iter()
        .filter(|i| i.severity == Severity::Error && i.code == code)
        .collect()
}

fn warnings(ds: &Dataset, code: IssueCode) -> Vec<Issue> {
    validate_dataset(ds)
        .into_iter()
        .filter(|i| i.severity == Severity::Warning && i.code == code)
        .collect()
}

#[test]
fn valid_dataset_passes_validation() {
    let ds = staged_base();
    let issues = validate_dataset(&ds);
    assert!(
        issues.iter().all(|i| i.severity != Severity::Error),
        "неожиданные ошибки: {:?}",
        issues
            .iter()
            .filter(|i| i.severity == Severity::Error)
            .collect::<Vec<_>>()
    );
    assert!(import_backend::validate::dataset_is_populated(&ds));
    let fp = import_backend::validate::dataset_fingerprint(&ds);
    assert!(fp.contains("groups=1"));
    assert!(fp.contains("rooms=2"));
    assert_eq!(import_backend::validate::fold_name("Ёлка"), "елка");
}

#[test]
fn validation_checks_groups_and_coalescing_links() {
    let base = staged_base();

    let mut ds = base.clone();
    ds.groups.push(ds.groups[0].clone());
    assert!(!errors(&ds, IssueCode::DuplicateGroup).is_empty());

    let mut ds = base.clone();
    ds.groups[0].student_count = None;
    assert!(!errors(&ds, IssueCode::MissingRequiredValue).is_empty());

    let mut ds = base.clone();
    ds.groups[0].student_count = Some(100_001);
    assert!(!errors(&ds, IssueCode::InvalidStudentCount).is_empty());

    let mut ds = base.clone();
    ds.groups[0].course = Some(0);
    assert!(!errors(&ds, IssueCode::InvalidCourse).is_empty());
    ds.groups[0].course = None;
    assert!(!errors(&ds, IssueCode::MissingRequiredValue).is_empty());

    let mut ds = base.clone();
    ds.groups[0].name = "   ".into();
    assert!(!errors(&ds, IssueCode::MissingRequiredValue).is_empty());

    let mut ds = base.clone();
    ds.groups[0].online_coalescing_group_ids = vec!["group-999".into()];
    let issues = errors(&ds, IssueCode::UnknownCoalescingGroup);
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].sheet.as_deref(), Some("Группы"));
    assert_eq!(issues[0].column.as_deref(), Some("Совмещение на онлайн"));
}

#[test]
fn validation_checks_teachers_and_duplicates() {
    let base = staged_base();

    let mut ds = base.clone();
    assert_eq!(ds.teachers.len(), 1);
    let mut dup = ds.teachers[0].clone();
    dup.id = "teacher-999".into();
    ds.teachers.push(dup);
    let issues = errors(&ds, IssueCode::PossibleDuplicateTeacher);
    assert_eq!(issues.len(), 1);
    assert!(issues[0].message.contains("Иванов Иван"));

    let mut ds = base.clone();
    ds.teachers[0].full_name = "".into();
    assert!(!errors(&ds, IssueCode::MissingRequiredValue).is_empty());
}

#[test]
fn validation_checks_offerings_and_discipline_attributes() {
    let base = staged_base();

    // Отрицательное/дробное число пар — ошибка; ноль — предупреждение.
    let mut ds = base.clone();
    ds.offerings[0].pairs_per_week = Some(1.5);
    assert_eq!(errors(&ds, IssueCode::InvalidPairCount).len(), 1);

    let mut ds = base.clone();
    ds.offerings[0].pairs_per_week = Some(0.0);
    assert_eq!(warnings(&ds, IssueCode::ZeroPairCount).len(), 1);
    assert!(errors(&ds, IssueCode::InvalidPairCount).is_empty());

    // Пустое значение и отсутствие исходного текста — ошибка.
    let mut ds = base.clone();
    ds.offerings[0].pairs_per_week = None;
    ds.offerings[0].pairs_per_week_raw = None;
    assert_eq!(errors(&ds, IssueCode::MissingRequiredValue).len(), 1);

    // Нечисловое исходное значение («а») уже отмечено на этапе преобразования,
    // повторная проверка не считает его отсутствием значения.
    let mut ds = base.clone();
    ds.offerings[0].pairs_per_week = None;
    ds.offerings[0].pairs_per_week_raw = Some("а".into());
    assert!(errors(&ds, IssueCode::MissingRequiredValue).is_empty());

    // Специальность и привязка к дисциплине.
    let mut ds = base.clone();
    ds.offerings[0].specialty = " ".into();
    assert!(!errors(&ds, IssueCode::MissingRequiredValue).is_empty());
    let mut ds = base.clone();
    ds.offerings[0].discipline_id = "disc-999".into();
    assert!(!errors(&ds, IssueCode::MissingRequiredValue).is_empty());

    // Дубликат предложения (та же дисциплина, специальность, курс).
    let mut ds = base.clone();
    let mut copy = ds.offerings[0].clone();
    copy.id = "off-dup".into();
    ds.offerings.push(copy);
    assert_eq!(errors(&ds, IssueCode::DuplicateOffering).len(), 1);

    // Агрегированные характеристики дисциплины.
    let mut ds = base.clone();
    ds.disciplines[0].pairs_per_week = Some(-1.0);
    assert!(!errors(&ds, IssueCode::InvalidPairCount).is_empty());

    let mut ds = base.clone();
    let mut dup = ds.disciplines[0].clone();
    dup.id = "disc-999".into();
    dup.name = ds.disciplines[0].name.to_uppercase();
    ds.disciplines.push(dup);
    assert_eq!(errors(&ds, IssueCode::PossibleDuplicateDiscipline).len(), 1);

    let mut ds = base.clone();
    ds.disciplines[0].offering_ids.push("off-999".into());
    assert!(!errors(&ds, IssueCode::DuplicateOffering).is_empty());
}

#[test]
fn validation_checks_assignments_conflicts_and_references() {
    let base = staged_base();
    assert_eq!(base.assignments.len(), 1);
    assert_eq!(base.assignments[0].teacher_ids.len(), 1);

    let mut ds = base.clone();
    ds.assignments[0].offering_id = Some("off-999".into());
    let issues = errors(&ds, IssueCode::OfferingNotFound);
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].sheet.as_deref(), Some("Преподы актуально"));

    let mut ds = base.clone();
    ds.assignments[0].teacher_ids.clear();
    assert!(!errors(&ds, IssueCode::MissingRequiredValue).is_empty());

    let mut ds = base.clone();
    ds.assignments[0].teacher_ids = vec!["teacher-999".into()];
    assert!(!errors(&ds, IssueCode::UnrecognizedTeacher).is_empty());

    let mut ds = base.clone();
    ds.assignments[0].group_ids.clear();
    ds.assignments[0].unresolved_groups.clear();
    assert_eq!(errors(&ds, IssueCode::AssignmentWithoutGroups).len(), 1);

    let mut ds = base.clone();
    ds.assignments[0].group_ids = vec!["group-999".into()];
    assert!(!errors(&ds, IssueCode::UnknownGroupReference).is_empty());

    let mut ds = base.clone();
    ds.assignments[0].discipline_id = "disc-999".into();
    assert!(!errors(&ds, IssueCode::MissingRequiredValue).is_empty());

    // Полный дубликат назначения.
    let mut ds = base.clone();
    let mut copy = ds.assignments[0].clone();
    copy.id = "assign-dup".into();
    ds.assignments.push(copy);
    assert_eq!(errors(&ds, IssueCode::DuplicateAssignment).len(), 1);

    // Конфликт: та же дисциплина и группа, другой преподаватель.
    let mut ds = base.clone();
    ds.teachers.push(Teacher {
        id: "teacher-999".into(),
        full_name: "Петров Пётр".into(),
        name_variants: vec!["Петров Пётр".into()],
        in_assignments: true,
        in_workload: false,
        sources: vec![],
    });
    let mut second = ds.assignments[0].clone();
    second.id = "assign-2".into();
    second.teacher_ids = vec!["teacher-999".into()];
    ds.assignments.push(second);
    let conflicts = errors(&ds, IssueCode::AssignmentConflict);
    assert_eq!(conflicts.len(), 1);
    assert!(conflicts[0].message.contains("Иванов Иван"));
    assert!(conflicts[0].message.contains("Петров Пётр"));
}

#[test]
fn validation_checks_workload_and_rooms() {
    let base = staged_base();

    let mut ds = base.clone();
    ds.workload[0].kind = WorkloadKind::Other;
    assert_eq!(warnings(&ds, IssueCode::UnknownLoadKind).len(), 1);

    let mut ds = base.clone();
    ds.workload[0].hours_sem1 = Some(-4.0);
    assert_eq!(errors(&ds, IssueCode::InvalidPairCount).len(), 1);

    let mut ds = base.clone();
    ds.workload[0].discipline_name = " ".into();
    assert!(!errors(&ds, IssueCode::MissingRequiredValue).is_empty());

    let mut ds = base.clone();
    ds.workload[0].teacher_ids = vec!["teacher-999".into()];
    assert!(!errors(&ds, IssueCode::UnrecognizedTeacher).is_empty());

    let mut ds = base.clone();
    ds.workload[0].discipline_id = Some("disc-999".into());
    assert!(!errors(&ds, IssueCode::MissingRequiredValue).is_empty());

    // Аудитории: неизвестные характеристики — предупреждения, не ошибки.
    let mut ds = base.clone();
    for room in &mut ds.rooms {
        room.capacity = None;
        room.capacity_raw = None;
        room.computers_power = None;
    }
    let warns = warnings(&ds, IssueCode::UnknownRoomCharacteristic);
    assert_eq!(warns.len(), 4);
    assert!(errors(&ds, IssueCode::UnknownRoomCharacteristic).is_empty());

    // Дубликат названия аудитории.
    let mut ds = base.clone();
    let mut dup = ds.rooms[0].clone();
    dup.id = "room-999".into();
    ds.rooms.push(dup);
    assert_eq!(errors(&ds, IssueCode::DuplicateRoom).len(), 1);
}
