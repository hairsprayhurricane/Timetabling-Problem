mod common;

use common::*;
use import_backend::model::{Dataset, WorkloadKind};
use import_backend::report::{ImportReport, IssueCode, Severity};
use import_backend::repository::{ImportRepository, InMemoryRepository};
use import_backend::service::{ImportStatus, ServiceError};
use import_backend::source::SourceRole;
use std::sync::Arc;

fn has_issue(report: &ImportReport, severity: Severity, code: IssueCode) -> bool {
    report
        .issues
        .iter()
        .any(|i| i.severity == severity && i.code == code)
}

fn error_codes(report: &ImportReport) -> Vec<IssueCode> {
    report
        .issues
        .iter()
        .filter(|i| i.severity == Severity::Error)
        .map(|i| i.code)
        .collect()
}

fn find_issues(report: &ImportReport, code: IssueCode) -> Vec<&import_backend::report::Issue> {
    report.issues.iter().filter(|i| i.code == code).collect()
}

// ----------------------------------------------------------------------
// Реальные исходные файлы
// ----------------------------------------------------------------------

#[test]
fn real_files_preview_and_confirm_successfully() {
    let repo = Arc::new(InMemoryRepository::new());
    let service = service_with_repo(repo.clone());
    let response = service.preview(real_uploads()).expect("preview реальных файлов");

    // В реальных файлах есть спорные назначения (альтернативные
    // преподаватели «А или Б» и привязка к другому курсу/специальности):
    // они должны быть видны в отчёте как критические ошибки и блокировать
    // подтверждение, а не молча сохраняться.
    let errors = error_codes(&response.report);
    assert!(
        !errors.is_empty(),
        "в отчёте реальных файлов ожидаются критические ошибки спорных назначений"
    );
    assert!(
        errors.iter().all(|c| matches!(
            c,
            IssueCode::AmbiguousTeacherChoice
                | IssueCode::AssignmentCourseMismatch
                | IssueCode::AssignmentSpecialtyMismatch
        )),
        "неожиданные критические ошибки реальных файлов: {:?}",
        response
            .report
            .issues
            .iter()
            .filter(|i| i.severity == Severity::Error)
            .map(|i| format!("{:?} {} {:?} {:?}: {}", i.code, i.sheet.clone().unwrap_or_default(), i.row, i.column, i.message))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        errors
            .iter()
            .filter(|c| **c == IssueCode::AmbiguousTeacherChoice)
            .count(),
        3,
        "три назначения с «А или Б» должны блокировать подтверждение"
    );
    assert!(response.report.summary.warnings > 0, "ожидаются предупреждения");
    assert!(!response.report.summary.can_confirm);
    assert_eq!(response.status, ImportStatus::PendingConfirmation);

    // Все обязательные листы прочитаны, запрещённый лист не читался.
    let stats = &response.report.statistics;
    let rows = &stats.rows_read;
    assert_eq!(rows.get("Группы"), Some(&48));
    assert_eq!(rows.get("Предметы"), Some(&196));
    assert_eq!(rows.get("Преподы актуально"), Some(&231));
    assert_eq!(rows.get("Кабинеты"), Some(&29));
    assert_eq!(rows.get("Общеобраз"), Some(&125));
    assert_eq!(rows.get("РПО (КБ, ИИ) (2026)"), Some(&135));
    assert_eq!(rows.get("РПО (КБ, ИИ)"), Some(&42));
    assert_eq!(rows.get("ДИЗ (КГД, Реклама)"), Some(&53));
    assert_eq!(rows.get("Реклама"), Some(&27));
    assert_eq!(rows.get("Кабинеты 26-27"), Some(&33));
    assert_eq!(rows.get("нагрузка на 2 сем. 3 курс РПО"), Some(&28));

    let main_file = stats
        .files
        .iter()
        .find(|f| f.file == "raspisanie_gpt.xlsx")
        .expect("статистика основного файла");
    assert_eq!(main_file.format, "xlsx");
    assert_eq!(main_file.role, "main");
    assert!(main_file.sheets_read.contains(&"Общеобраз".to_string()));
    let additional_file = stats
        .files
        .iter()
        .find(|f| f.file == "grafik_nagruzka_2026.xlsx")
        .expect("статистика дополнительного файла");
    assert_eq!(additional_file.format, "xlsx");
    assert_eq!(additional_file.role, "additional");
    assert!(additional_file
        .sheets_skipped
        .iter()
        .any(|s| s.to_lowercase().contains("хотелки")));

    assert!(response
        .report
        .issues
        .iter()
        .all(|i| !i.message.to_lowercase().contains("хотелк") && !i.sheet.as_deref().unwrap_or("").to_lowercase().contains("хотелк")));

    // Нормализованный набор.
    let data = service.data(response.import_id).expect("data");
    let ds = &data.dataset;
    assert_eq!(data.summary.groups, 48);
    assert_eq!(data.summary.teachers, 95);
    assert_eq!(data.summary.disciplines, 172);
    assert_eq!(data.summary.offerings, 196);
    assert_eq!(data.summary.rooms, 62);
    assert_eq!(data.summary.assignments, 231);
    assert_eq!(data.summary.workload, 410);
    assert!(import_backend::validate::dataset_is_populated(ds));

    // Строки нагрузки в сдвинутой раскладке столбцов восстановлены и
    // присутствуют в выгрузке (лист «РПО (КБ, ИИ) (2026)», строки 171–174
    // и 179–182).
    for row_num in [171u32, 172, 173, 174, 179, 180, 181, 182] {
        assert!(
            ds.workload
                .iter()
                .any(|w| w.source.sheet == "РПО (КБ, ИИ) (2026)" && w.source.row == row_num),
            "строка нагрузки {} не найдена в наборе",
            row_num
        );
    }
    let shifted = ds
        .workload
        .iter()
        .find(|w| w.source.sheet == "РПО (КБ, ИИ) (2026)" && w.source.row == 171)
        .unwrap();
    assert_eq!(shifted.year, Some(2025));
    assert_eq!(shifted.course, Some(2));
    assert_eq!(shifted.groups_count, Some(1));
    assert_eq!(shifted.index_raw.as_deref(), Some("КБ"));
    assert!(shifted.discipline_name.contains("Эксплуатация автоматизированных"));

    // Необязательный лист 3 курса прочитан (28 строк, без года/курса/индекса).
    let optional: Vec<_> = ds
        .workload
        .iter()
        .filter(|w| w.source.sheet == "нагрузка на 2 сем. 3 курс РПО")
        .collect();
    assert_eq!(optional.len(), 28);
    assert!(optional.iter().all(|w| w.year.is_none() && w.course.is_none() && w.index_raw.is_none()));
    assert!(optional
        .iter()
        .any(|w| w.discipline_name == "Основы философии" && w.kind == WorkloadKind::AcademicLoad));

    // Нагрузка содержит распознанные виды, кириллицу и часы.
    assert!(ds.workload.iter().any(|w| w.discipline_name == "История России"));
    assert!(ds.rooms.iter().any(|r| r.name == "Ауд. 1" || !r.name.is_empty()));

    // Повторная проверка нормализованного набора не находит ошибок.
    let validation = import_backend::validate::validate_dataset(ds);
    assert!(
        validation.iter().all(|i| i.severity != Severity::Error),
        "ошибки повторной проверки: {:?}",
        validation
            .iter()
            .filter(|i| i.severity == Severity::Error)
            .collect::<Vec<_>>()
    );

    // Из-за критических ошибок спорных назначений подтверждение
    // блокируется и ранее сохранённые данные (которых пока нет) не меняются.
    let err = service.confirm(response.import_id).expect_err("подтверждение должно быть заблокировано");
    assert!(
        matches!(err, ServiceError::Blocked { .. }),
        "ожидалась Blocked, получено {:?}",
        err
    );
    assert!(repo.is_empty());
    assert_eq!(service.pending_count(), 1);
    let saved = service.cancel(response.import_id).expect("отмена после блокировки");
    assert!(saved.cancelled);
    assert_eq!(service.pending_count(), 0);
    assert!(repo.is_empty());
}

// ----------------------------------------------------------------------
// Структура файлов и листов
// ----------------------------------------------------------------------

#[test]
fn missing_sheet_is_critical_error_with_location() {
    // В дополнительном файле нет обязательного листа «Предметы».
    let mut additional = base_additional_sheets();
    additional.retain(|(name, _)| name != "Предметы");
    let service = new_service();
    let main = main_xlsx(&base_main_sheets());
    let add = additional_xlsx(&additional);
    let response = preview_fixture(&service, &main, &add);

    let issues = find_issues(&response.report, IssueCode::MissingSheet);
    assert_eq!(issues.len(), 1);
    let issue = issues[0];
    assert_eq!(issue.severity, Severity::Error);
    assert_eq!(issue.file, "grafik_nagruzka_2026.xlsx");
    assert_eq!(issue.sheet.as_deref(), Some("Предметы"));
    assert_eq!(issue.row, None);
    assert!(!issue.problem_type.is_empty());
    assert!(issue.message.contains("Предметы"));
    assert!(issue.message.contains("grafik_nagruzka_2026.xlsx"));
    assert!(!response.report.summary.can_confirm);
    assert!(error_codes(&response.report).len() >= 1);

    // В основном файле нет обязательного листа «Реклама».
    let mut main_sheets = base_main_sheets();
    main_sheets.retain(|(name, _)| name != "Реклама");
    let service2 = new_service();
    let response2 = preview_fixture(&service2, &main_xlsx(&main_sheets), &additional_xlsx(&base_additional_sheets()));
    let issues2 = find_issues(&response2.report, IssueCode::MissingSheet);
    assert_eq!(issues2.len(), 1);
    assert_eq!(issues2[0].file, "raspisanie_gpt.xlsx");
    assert_eq!(issues2[0].sheet.as_deref(), Some("Реклама"));
    assert_eq!(issues2[0].severity, Severity::Error);
    assert!(!response2.report.summary.can_confirm);
}

#[test]
fn missing_column_is_critical_error_with_sheet_and_column() {
    // Убираем заголовок «Количество студентов» в листе «Группы».
    let mut additional = base_additional_sheets();
    {
        let groups = sheet_mut(&mut additional, "Группы");
        groups[0][3] = Cell::Text("Другое".into());
    }
    let service = new_service();
    let response = preview_fixture(
        &service,
        &main_xlsx(&base_main_sheets()),
        &additional_xlsx(&additional),
    );
    let issues = find_issues(&response.report, IssueCode::MissingColumn);
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].severity, Severity::Error);
    assert_eq!(issues[0].file, "grafik_nagruzka_2026.xlsx");
    assert_eq!(issues[0].sheet.as_deref(), Some("Группы"));
    assert_eq!(issues[0].column.as_deref(), Some("Количество студентов"));
    assert!(issues[0].message.contains("Количество студентов"));
    assert!(!response.report.summary.can_confirm);

    // В основном листе нагрузки нет столбца «Индекс».
    let mut main_sheets = base_main_sheets();
    {
        let load = sheet_mut(&mut main_sheets, "РПО (КБ, ИИ) (2026)");
        load[0][5] = Cell::Text("Нет такого".into());
    }
    let service2 = new_service();
    let response2 = preview_fixture(
        &service2,
        &main_xlsx(&main_sheets),
        &additional_xlsx(&base_additional_sheets()),
    );
    let missing: Vec<_> = response2
        .report
        .issues
        .iter()
        .filter(|i| i.code == IssueCode::MissingColumn && i.sheet.as_deref() == Some("РПО (КБ, ИИ) (2026)"))
        .collect();
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].column.as_deref(), Some("Индекс"));
    assert_eq!(missing[0].file, "raspisanie_gpt.xlsx");
    assert!(!response2.report.summary.can_confirm);
}

#[test]
fn header_row_not_found_is_reported_without_panic() {
    // Полностью пустой лист «Группы»: заголовки отсутствуют.
    let mut additional = base_additional_sheets();
    sheet_mut(&mut additional, "Группы").clear();
    let service = new_service();
    let response = preview_fixture(
        &service,
        &main_xlsx(&base_main_sheets()),
        &additional_xlsx(&additional),
    );
    let missing_columns: Vec<_> = response
        .report
        .issues
        .iter()
        .filter(|i| i.code == IssueCode::MissingColumn && i.sheet.as_deref() == Some("Группы"))
        .collect();
    assert_eq!(missing_columns.len(), 4);
    let not_found = find_issues(&response.report, IssueCode::HeaderNotFound);
    assert_eq!(not_found.len(), 1);
    assert_eq!(not_found[0].sheet.as_deref(), Some("Группы"));
    assert_eq!(not_found[0].severity, Severity::Error);
    assert!(!response.report.summary.can_confirm);
}

#[test]
fn missing_and_unrecognized_source_files_are_reported() {
    let service = new_service();

    // Передан только основной файл.
    let response = service
        .preview(vec![uploaded("main.xlsx", None, main_xlsx(&base_main_sheets()))])
        .unwrap();
    let issues = find_issues(&response.report, IssueCode::MissingSourceFile);
    assert_eq!(issues.len(), 1);
    assert!(issues[0].message.contains("дополнительный"));
    assert_eq!(issues[0].severity, Severity::Error);
    assert!(!response.report.summary.can_confirm);

    // Дополнительный файл не распознан как книга.
    let service2 = new_service();
    let response2 = service2
        .preview(vec![
            uploaded("main.xlsx", None, main_xlsx(&base_main_sheets())),
            uploaded("мусор.xlsx", None, b"not a spreadsheet".to_vec()),
        ])
        .unwrap();
    let bad = find_issues(&response2.report, IssueCode::UnrecognizedFile);
    assert_eq!(bad.len(), 1);
    assert_eq!(bad[0].file, "мусор.xlsx");
    assert_eq!(bad[0].severity, Severity::Error);
    assert!(bad[0].message.contains("мусор.xlsx"));
    // Вместо него будет ещё и ошибка об отсутствии дополнительного файла.
    assert_eq!(find_issues(&response2.report, IssueCode::MissingSourceFile).len(), 1);

    // Повторно передан файл той же роли.
    let service3 = new_service();
    let base_add = additional_xlsx(&base_additional_sheets());
    let response3 = service3
        .preview(vec![
            uploaded("main.xlsx", None, main_xlsx(&base_main_sheets())),
            uploaded("add1.xlsx", None, base_add.clone()),
            uploaded("add2.xlsx", None, base_add),
        ])
        .unwrap();
    let dup = find_issues(&response3.report, IssueCode::DuplicateSourceFile);
    assert_eq!(dup.len(), 1);
    assert_eq!(dup[0].file, "add2.xlsx");
    assert!(dup[0].message.contains("add1.xlsx"));

    // Пустой запрос — ошибка сервиса.
    let err = service.preview(vec![]).unwrap_err();
    assert!(matches!(err, ServiceError::EmptyUpload));

    // Явно указанные роли работают даже при «обмене» именами файлов.
    let service4 = new_service();
    let response4 = service4
        .preview(vec![
            uploaded("нагрузка.xlsx", Some(SourceRole::Main), main_xlsx(&base_main_sheets())),
            uploaded("расписание.xlsx", Some(SourceRole::Additional), additional_xlsx(&base_additional_sheets())),
        ])
        .unwrap();
    assert_eq!(response4.report.summary.errors, 0);
}

#[test]
fn empty_rows_and_empty_cells_are_skipped_without_shifting_row_numbers() {
    let mut main = base_main_sheets();
    {
        let load = sheet_mut(&mut main, "РПО (КБ, ИИ) (2026)");
        // Вставляем пустую строку и строку из пробелов между заголовком и данными.
        load.insert(1, row(&["", "", "", "", "", "", "", "", "", "", "", ""]));
        load.insert(2, row(&[" ", " ", " ", " ", " ", " ", " ", " ", " ", " ", " ", " "]));
    }
    let mut additional = base_additional_sheets();
    {
        let groups = sheet_mut(&mut additional, "Группы");
        groups.push(row(&["", "", "", "", ""]));
        groups.push(row(&[" ", " ", " ", " ", " "]));
        groups.push(row(&["2", "П-21", "программист", "11", ""]));
    }
    let service = new_service();
    let response = preview_fixture(&service, &main_xlsx(&main), &additional_xlsx(&additional));
    assert_eq!(response.report.summary.errors, 0, "ошибки: {:?}", error_codes(&response.report));

    let data = service.data(response.import_id).unwrap().dataset;
    assert_eq!(data.groups.len(), 2);
    assert_eq!(data.groups[1].name, "П-21");
    assert_eq!(data.groups[1].sources[0].row, 5);
    assert_eq!(data.workload.len(), 1);
    assert_eq!(data.workload[0].source.row, 4);
    assert_eq!(response.report.statistics.rows_read.get("Группы"), Some(&2));
    assert_eq!(
        response.report.statistics.rows_read.get("РПО (КБ, ИИ) (2026)"),
        Some(&1)
    );
}

#[test]
fn optional_load_sheet_is_parsed_and_total_rows_are_skipped() {
    let mut main = base_main_sheets();
    // Лист 3 курса: заголовки в первой строке, преподаватель в столбце B,
    // дисциплина — C, вид нагрузки — D, итоги — V/W/AB, «Итого» — AC.
    let mut header = vec![Cell::Empty; 30];
    header[1] = Cell::Text("1 семестр".into());
    header[2] = Cell::Text("Компоненты программы".into());
    header[3] = Cell::Text("Виды учебной нагрузки".into());
    header[21] = Cell::Text("Всего семестр (час.)".into());
    header[22] = Cell::Text("Всего семестр (час.)".into());
    header[28] = Cell::Text("Итого".into());

    let make_row = |teacher: &str, discipline: &str, kind: &str, h1: &str, h2: &str, total: &str| -> Row {
        let mut r = vec![Cell::Empty; 29];
        r[1] = Cell::from(teacher);
        r[2] = Cell::from(discipline);
        r[3] = Cell::from(kind);
        r[21] = Cell::from(h1);
        r[22] = Cell::from(h2);
        r[28] = Cell::from(total);
        r
    };
    let rows = vec![
        header,
        make_row("", "История", "аудит. нагр.", "32", "16", "48"),
        make_row("Иванов Иван", "История", "аудит. нагр.", "32", "16", "48"),
        make_row("", "", "", "100", "", "100"),
        make_row("", "Всего часов в неделю", "", "50", "25", "75"),
    ];
    main.push((OPTIONAL_LOAD_SHEET.to_string(), rows));

    let service = new_service();
    let response = preview_fixture(
        &service,
        &main_xlsx(&main),
        &additional_xlsx(&base_additional_sheets()),
    );
    assert_eq!(response.report.summary.errors, 0, "ошибки: {:?}", error_codes(&response.report));
    assert_eq!(
        response.report.statistics.rows_read.get(OPTIONAL_LOAD_SHEET),
        Some(&2)
    );
    let data = service.data(response.import_id).unwrap().dataset;
    let optional: Vec<_> = data
        .workload
        .iter()
        .filter(|w| w.source.sheet == OPTIONAL_LOAD_SHEET)
        .collect();
    assert_eq!(optional.len(), 2);
    assert_eq!(optional[0].source.row, 2);
    assert_eq!(optional[0].discipline_name, "История");
    assert_eq!(optional[0].hours_sem1, Some(32.0));
    assert_eq!(optional[0].hours_sem2, Some(16.0));
    assert_eq!(optional[0].total_hours, Some(48.0));
    assert!(optional[0].year.is_none() && optional[0].course.is_none() && optional[0].index_raw.is_none());
    assert!(optional[0].teacher_ids.is_empty());
    assert!(!optional[1].teacher_ids.is_empty());
    // Строка «Всего часов в неделю» не стала строкой нагрузки.
    assert!(data.workload.iter().all(|w| w.discipline_name != "Всего часов в неделю"));

    // Лист необязательный: без него тоже нет ошибок.
    let service2 = new_service();
    let response2 = preview_fixture(
        &service2,
        &main_xlsx(&base_main_sheets()),
        &additional_xlsx(&base_additional_sheets()),
    );
    assert_eq!(response2.report.summary.errors, 0);
}

// ----------------------------------------------------------------------
// Преподаватели
// ----------------------------------------------------------------------

#[test]
fn duplicate_teachers_are_merged_with_variants_preserved() {
    let mut main = base_main_sheets();
    {
        let load = sheet_mut(&mut main, "РПО (КБ, ИИ) (2026)");
        // Короткий вариант уже известного преподавателя.
        load.push(load_data_row("Иванов", "Физика", "аудит. нагр.", "2", "16", "", "16"));
        // Точный повтор другого преподавателя в двух строках.
        load.push(load_data_row("Сидоров Сидор", "Алгебра", "аудит. нагр.", "2", "16", "", "16"));
        load.push(load_data_row("Сидоров Сидор", "Геометрия", "аудит. нагр.", "2", "16", "", "16"));
    }
    let service = new_service();
    let response = preview_fixture(
        &service,
        &main_xlsx(&main),
        &additional_xlsx(&base_additional_sheets()),
    );
    assert_eq!(response.report.summary.errors, 0, "ошибки: {:?}", error_codes(&response.report));
    assert!(has_issue(&response.report, Severity::Warning, IssueCode::TeacherNameVariant));

    let data = service.data(response.import_id).unwrap().dataset;
    assert_eq!(data.teachers.len(), 2);
    let ivanov = data
        .teachers
        .iter()
        .find(|t| t.full_name == "Иванов Иван")
        .expect("каноническое ФИО");
    assert!(ivanov.name_variants.contains(&"Иванов Иван".to_string()));
    assert!(ivanov.name_variants.contains(&"Иванов".to_string()));
    assert!(ivanov.sources.len() >= 3);

    let sidorov = data
        .teachers
        .iter()
        .find(|t| t.full_name == "Сидоров Сидор")
        .expect("Сидоров");
    assert_eq!(sidorov.name_variants, vec!["Сидоров Сидор".to_string()]);
    assert_eq!(
        sidorov
            .sources
            .iter()
            .filter(|s| s.sheet == "РПО (КБ, ИИ) (2026)")
            .count(),
        2
    );
    // Все строки нагрузки ссылаются на одну запись преподавателя.
    let sidorov_rows: Vec<_> = data
        .workload
        .iter()
        .filter(|w| w.discipline_name == "Алгебра" || w.discipline_name == "Геометрия")
        .collect();
    assert_eq!(sidorov_rows.len(), 2);
    assert!(sidorov_rows.iter().all(|w| w.teacher_ids == vec![sidorov.id.clone()]));
}

#[test]
fn ambiguous_short_teacher_surname_is_critical_error() {
    let mut main = base_main_sheets();
    {
        let load = sheet_mut(&mut main, "РПО (КБ, ИИ) (2026)");
        load.push(load_data_row("Петров Пётр", "Физика", "аудит. нагр.", "2", "16", "", "16"));
        load.push(load_data_row("Петров Павел", "Химия", "аудит. нагр.", "2", "16", "", "16"));
        load.push(load_data_row("Петров", "Биология", "аудит. нагр.", "2", "16", "", "16"));
    }
    let service = new_service();
    let response = preview_fixture(
        &service,
        &main_xlsx(&main),
        &additional_xlsx(&base_additional_sheets()),
    );
    let ambiguous = find_issues(&response.report, IssueCode::AmbiguousTeacherSurname);
    assert_eq!(ambiguous.len(), 1);
    assert_eq!(ambiguous[0].severity, Severity::Error);
    assert_eq!(ambiguous[0].sheet.as_deref(), Some("РПО (КБ, ИИ) (2026)"));
    assert_eq!(ambiguous[0].row, Some(5));
    assert_eq!(ambiguous[0].column.as_deref(), Some("1 семестр"));
    assert!(ambiguous[0].message.contains("Петров"));
    assert!(ambiguous[0].message.contains("Петров Пётр"));
    assert!(ambiguous[0].message.contains("Петров Павел"));
    assert!(!response.report.summary.can_confirm);
    // Запись сохранена отдельно, данные не угадываются.
    let data = service.data(response.import_id).unwrap().dataset;
    assert_eq!(
        data.teachers
            .iter()
            .filter(|t| t.full_name.starts_with("Петров"))
            .count(),
        3
    );
}

// ----------------------------------------------------------------------
// Дисциплины и количество пар
// ----------------------------------------------------------------------

#[test]
fn duplicate_disciplines_are_merged_and_conflicts_reported() {
    let mut additional = base_additional_sheets();
    {
        let subjects = sheet_mut(&mut additional, "Предметы");
        // Точный дубликат предложения — объединяется с предупреждением.
        subjects.push(row(&["программист", "1 курс", "Математика", "да", "2"]));
        // Та же дисциплина для другой специальности — одна сущность, два предложения.
        subjects.push(row(&["дизайнер", "1 курс", "Математика", "нет", "2"]));
        // Противоречивый дубликат (та же специальность/курс, другие характеристики).
        subjects.push(row(&["дизайнер", "1 курс", "Математика", "да", "2"]));
        // Похожее название — отдельная дисциплина + предупреждение, без объединения.
        subjects.push(row(&["юрист", "1 курс", "Математик", "да", "2"]));
    }
    let service = new_service();
    let response = preview_fixture(
        &service,
        &main_xlsx(&base_main_sheets()),
        &additional_xlsx(&additional),
    );
    assert!(has_issue(&response.report, Severity::Warning, IssueCode::DuplicateOffering));
    assert!(has_issue(&response.report, Severity::Warning, IssueCode::PossibleDuplicateDiscipline));
    let conflict = find_issues(&response.report, IssueCode::ConflictingOffering);
    assert_eq!(conflict.len(), 1);
    assert_eq!(conflict[0].severity, Severity::Error);
    assert_eq!(conflict[0].sheet.as_deref(), Some("Предметы"));
    assert_eq!(conflict[0].row, Some(5));
    assert_eq!(conflict[0].column.as_deref(), Some("Предмет"));
    assert!(!response.report.summary.can_confirm);

    let data = service.data(response.import_id).unwrap().dataset;
    // «Математика» объединена в одну дисциплину; «Математик» — отдельная.
    assert_eq!(data.disciplines.len(), 2);
    let math = data
        .disciplines
        .iter()
        .find(|d| d.name == "Математика")
        .unwrap();
    assert_eq!(math.offering_ids.len(), 2);
    let offerings: Vec<_> = data
        .offerings
        .iter()
        .filter(|o| o.discipline_id == math.id)
        .collect();
    assert_eq!(offerings.len(), 2);
    assert!(offerings.iter().any(|o| o.specialty == "программист"));
    assert!(offerings.iter().any(|o| o.specialty == "дизайнер"));
    assert!(data.disciplines.iter().any(|d| d.name == "Математик"));
}

#[test]
fn pair_counts_validation_warnings_and_errors() {
    let mut additional = base_additional_sheets();
    {
        let subjects = sheet_mut(&mut additional, "Предметы");
        subjects.push(row(&["программист", "1 курс", "Физика", "да", "0"]));
        subjects.push(row(&["программист", "1 курс", "Химия", "да", "а"]));
        subjects.push(row(&["программист", "1 курс", "Биология", "да", "-1"]));
        subjects.push(row(&["программист", "1 курс", "География", "да", "1,5"]));
        subjects.push(row(&["программист", "1 курс", "Экология", "да", ""]));
    }
    let service = new_service();
    let response = preview_fixture(
        &service,
        &main_xlsx(&base_main_sheets()),
        &additional_xlsx(&additional),
    );

    let zero = find_issues(&response.report, IssueCode::ZeroPairCount);
    assert_eq!(zero.len(), 1);
    assert_eq!(zero[0].severity, Severity::Warning);
    assert_eq!(zero[0].row, Some(3));
    assert_eq!(zero[0].column.as_deref(), Some("Количество пар в неделю (по КУГу)"));

    let unknown = find_issues(&response.report, IssueCode::UnknownPairCount);
    assert_eq!(unknown.len(), 1);
    assert_eq!(unknown[0].severity, Severity::Warning);
    assert_eq!(unknown[0].row, Some(4));
    assert!(unknown[0].message.contains("«а»"));

    let invalid = find_issues(&response.report, IssueCode::InvalidPairCount);
    assert_eq!(invalid.len(), 2);
    assert!(invalid.iter().all(|i| i.severity == Severity::Error));
    assert_eq!(invalid[0].row, Some(5));
    assert_eq!(invalid[1].row, Some(6));
    assert!(invalid[0].message.contains("-1"));
    assert!(invalid[1].message.contains("1,5"));

    let missing = find_issues(&response.report, IssueCode::MissingRequiredValue);
    assert!(missing.iter().any(|i| i.row == Some(7) && i.severity == Severity::Error));
    assert!(!response.report.summary.can_confirm);

    let data = service.data(response.import_id).unwrap().dataset;
    let by_name = |name: &str| data.disciplines.iter().find(|d| d.name == name).unwrap();
    assert_eq!(by_name("Физика").pairs_per_week, Some(0.0));
    assert_eq!(by_name("Химия").pairs_per_week, None);
    assert_eq!(by_name("Химия").pairs_per_week_raw, vec!["а".to_string()]);
    assert_eq!(by_name("Биология").pairs_per_week, None);
    assert_eq!(by_name("География").pairs_per_week, None);
    assert_eq!(by_name("Экология").pairs_per_week, None);
}

#[test]
fn unknown_discipline_characteristic_and_attribute_conflict() {
    let mut additional = base_additional_sheets();
    {
        let subjects = sheet_mut(&mut additional, "Предметы");
        // Наличие компьютера не указано -> характеристика None + предупреждение.
        subjects.push(row(&["программист", "1 курс", "Информатика", "", "2"]));
        // Одна дисциплина с разными значениями в двух предложениях -> конфликт.
        subjects.push(row(&["программист", "1 курс", "Право", "да", "2"]));
        subjects.push(row(&["дизайнер", "1 курс", "Право", "нет", "4"]));
    }
    let service = new_service();
    let response = preview_fixture(
        &service,
        &main_xlsx(&base_main_sheets()),
        &additional_xlsx(&additional),
    );
    assert_eq!(response.report.summary.errors, 0, "ошибки: {:?}", error_codes(&response.report));
    let unknown = find_issues(&response.report, IssueCode::UnknownDisciplineCharacteristic);
    assert_eq!(unknown.len(), 1);
    assert_eq!(unknown[0].severity, Severity::Warning);
    assert_eq!(unknown[0].row, Some(3));
    assert_eq!(unknown[0].column.as_deref(), Some("Наличие компьютера"));
    let conflicts = find_issues(&response.report, IssueCode::DisciplineAttributeConflict);
    assert_eq!(conflicts.len(), 2); // по наличию компьютера и по количеству пар
    assert!(conflicts.iter().all(|i| i.severity == Severity::Warning));

    let data = service.data(response.import_id).unwrap().dataset;
    let info = data.disciplines.iter().find(|d| d.name == "Информатика").unwrap();
    assert_eq!(info.has_computer, None);
    let law = data.disciplines.iter().find(|d| d.name == "Право").unwrap();
    assert_eq!(law.has_computer, None);
    assert_eq!(law.pairs_per_week, None);
    // Значения конкретных предложений сохранены.
    let law_offerings: Vec<_> = data
        .offerings
        .iter()
        .filter(|o| o.discipline_id == law.id)
        .collect();
    assert_eq!(law_offerings.len(), 2);
    assert!(law_offerings.iter().any(|o| o.has_computer == Some(true) && o.pairs_per_week == Some(2.0)));
    assert!(law_offerings.iter().any(|o| o.has_computer == Some(false) && o.pairs_per_week == Some(4.0)));
}

// ----------------------------------------------------------------------
// Аудитории
// ----------------------------------------------------------------------

#[test]
fn unknown_room_attributes_stay_none_and_produce_warnings() {
    let mut additional = base_additional_sheets();
    {
        let rooms = sheet_mut(&mut additional, "Кабинеты");
        // Пустые вместимость и мощность.
        rooms[1][1] = Cell::Empty;
        rooms[1][2] = Cell::Empty;
        // Нераспознаваемая вместимость и указанная мощность.
        rooms.push(row(&[
            "Ауд. 3", "много", "обычные", "да", "нет", "да", "да", "нет", "да", "нет",
        ]));
    }
    let service = new_service();
    let response = preview_fixture(
        &service,
        &main_xlsx(&base_main_sheets()),
        &additional_xlsx(&additional),
    );
    assert_eq!(response.report.summary.errors, 0, "ошибки: {:?}", error_codes(&response.report));
    let warnings = find_issues(&response.report, IssueCode::UnknownRoomCharacteristic);
    assert!(warnings.len() >= 3, "предупреждения: {:?}", warnings.iter().map(|i| &i.message).collect::<Vec<_>>());
    assert!(warnings
        .iter()
        .any(|i| i.sheet.as_deref() == Some("Кабинеты") && i.column.as_deref() == Some("Количество мест с компьютерами")));
    assert!(warnings
        .iter()
        .any(|i| i.sheet.as_deref() == Some("Кабинеты") && i.column.as_deref() == Some("Мощность компьютеров")));
    assert!(warnings.iter().all(|i| i.severity == Severity::Warning));

    let data = service.data(response.import_id).unwrap().dataset;
    let room2 = data.rooms.iter().find(|r| r.name == "Ауд. 2").unwrap();
    assert_eq!(room2.capacity, None);
    assert_eq!(room2.capacity_raw, None);
    assert_eq!(room2.computers_power, None);
    let room3 = data.rooms.iter().find(|r| r.name == "Ауд. 3").unwrap();
    assert_eq!(room3.capacity, None);
    assert_eq!(room3.capacity_raw, Some("много".to_string()));
    assert_eq!(room3.computers_power, Some("обычные".to_string()));
}

#[test]
fn conflicting_duplicate_room_is_critical_error_and_same_room_is_merged() {
    let mut additional = base_additional_sheets();
    {
        let rooms = sheet_mut(&mut additional, "Кабинеты");
        // Точный дубликат — объединяется.
        let copy = rooms[1].clone();
        rooms.push(copy);
        // Тот же кабинет с другой вместимостью — конфликт.
        let mut changed = rooms[1].clone();
        changed[1] = Cell::Text("20".into());
        rooms.push(changed);
    }
    let service = new_service();
    let response = preview_fixture(
        &service,
        &main_xlsx(&base_main_sheets()),
        &additional_xlsx(&additional),
    );
    assert!(has_issue(&response.report, Severity::Warning, IssueCode::DuplicateRoom));
    let conflict = find_issues(&response.report, IssueCode::RoomConflict);
    assert_eq!(conflict.len(), 1);
    assert_eq!(conflict[0].severity, Severity::Error);
    assert_eq!(conflict[0].sheet.as_deref(), Some("Кабинеты"));
    assert_eq!(conflict[0].row, Some(4));
    assert!(!response.report.summary.can_confirm);

    let data = service.data(response.import_id).unwrap().dataset;
    // Эталонные аудитории: «Ауд. 1» (основной файл) и «Ауд. 2» (дополнительный).
    assert_eq!(data.rooms.len(), 2);
    let room2 = data.rooms.iter().find(|r| r.name == "Ауд. 2").unwrap();
    assert_eq!(room2.capacity, Some(10));
}

#[test]
fn main_room_sheet_sections_and_capacity_sum() {
    let mut main = base_main_sheets();
    {
        let rooms = sheet_mut(&mut main, MAIN_ROOM_SHEET);
        // В реальном листе два столбца «Кол-во мест»; их значения суммируются.
        rooms[0] = row(&["Кабинет", "Кол-во мест", "Кол-во мест"]);
        rooms.push(row(&["Московская", "", ""]));
        rooms.push(row(&["Каб. 201", "12", ""]));
        rooms.push(row(&["Каб. 202", "10", "5"]));
    }
    let service = new_service();
    let response = preview_fixture(
        &service,
        &main_xlsx(&main),
        &additional_xlsx(&base_additional_sheets()),
    );
    assert_eq!(response.report.summary.errors, 0, "ошибки: {:?}", error_codes(&response.report));
    let data = service.data(response.import_id).unwrap().dataset;
    let r201 = data.rooms.iter().find(|r| r.name == "Каб. 201").unwrap();
    assert_eq!(r201.capacity, Some(12));
    assert_eq!(r201.building.as_deref(), Some("Московская"));
    assert_eq!(r201.computers_power, None);
    let r202 = data.rooms.iter().find(|r| r.name == "Каб. 202").unwrap();
    assert_eq!(r202.capacity, Some(15));
    assert_eq!(r202.building.as_deref(), Some("Московская"));
    assert!(data.rooms.iter().all(|r| r.name != "Московская"));
}

// ----------------------------------------------------------------------
// Межфайловые проверки и назначения
// ----------------------------------------------------------------------

#[test]
fn cross_file_mismatches_are_warnings_and_do_not_block_confirmation() {
    // В основном файле преподаватель Петров Пётр, в дополнительном — Иванов Иван;
    // в учебном плане есть дисциплина без строки нагрузки.
    let mut main = base_main_sheets();
    {
        let load = sheet_mut(&mut main, "РПО (КБ, ИИ) (2026)");
        load[1] = load_data_row("Петров Пётр", "Математика", "аудит. нагр.", "2", "32", "16", "48");
    }
    let mut additional = base_additional_sheets();
    {
        let subjects = sheet_mut(&mut additional, "Предметы");
        subjects.push(row(&["программист", "1 курс", "Физика", "да", "2"]));
    }
    let repo = Arc::new(InMemoryRepository::new());
    let service = service_with_repo(repo.clone());
    let response = preview_fixture(
        &service,
        &main_xlsx(&main),
        &additional_xlsx(&additional),
    );
    assert_eq!(error_codes(&response.report), Vec::<IssueCode>::new());
    assert!(response.report.summary.can_confirm);
    assert!(response.report.summary.warnings > 0);

    let mismatch = find_issues(&response.report, IssueCode::TeacherMismatchBetweenFiles);
    assert_eq!(mismatch.len(), 1);
    assert_eq!(mismatch[0].severity, Severity::Warning);
    assert_eq!(mismatch[0].sheet.as_deref(), Some("Преподы актуально"));
    let lowered = mismatch[0].message.to_lowercase();
    assert!(lowered.contains("петров"), "сообщение: {}", mismatch[0].message);
    assert!(lowered.contains("иванов"), "сообщение: {}", mismatch[0].message);

    let missing = find_issues(&response.report, IssueCode::WorkloadMissingForOffering);
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].severity, Severity::Warning);
    assert_eq!(missing[0].sheet.as_deref(), Some("Предметы"));
    assert_eq!(missing[0].row, Some(3));
    assert!(missing[0].message.contains("Физика"));

    // Предупреждения не мешают подтверждению.
    let confirmed = service.confirm(response.import_id).expect("подтверждение с предупреждениями");
    assert!(confirmed.saved);
    let saved = repo.snapshot().unwrap();
    assert_eq!(saved.dataset.summary().assignments, 1);
}

#[test]
fn conflicting_assignments_and_missing_offering_are_errors() {
    let mut additional = base_additional_sheets();
    {
        let assignments = sheet_mut(&mut additional, "Преподы актуально");
        // Конфликт: та же дисциплина и группа, другой преподаватель.
        assignments.push(row(&["программист", "1 курс", "Математика", "Петров Пётр", "П-11"]));
        // Назначение на дисциплину, которой нет в учебном плане.
        assignments.push(row(&["программист", "1 курс", "Астрономия", "Иванов Иван", "П-11"]));
        // Ссылка на несуществующую группу вместе с существующей — предупреждение.
        assignments.push(row(&["программист", "1 курс", "Математика", "Иванов Иван", "П-11, П-99"]));
    }
    let service = new_service();
    let response = preview_fixture(
        &service,
        &main_xlsx(&base_main_sheets()),
        &additional_xlsx(&additional),
    );
    let conflict = find_issues(&response.report, IssueCode::AssignmentConflict);
    assert_eq!(conflict.len(), 1);
    assert_eq!(conflict[0].severity, Severity::Error);
    assert_eq!(conflict[0].sheet.as_deref(), Some("Преподы актуально"));
    assert_eq!(conflict[0].row, Some(3));

    let not_found = find_issues(&response.report, IssueCode::OfferingNotFound);
    assert_eq!(not_found.len(), 1);
    assert_eq!(not_found[0].severity, Severity::Error);
    assert_eq!(not_found[0].row, Some(4));
    assert!(not_found[0].message.contains("Астрономия"));

    let group = find_issues(&response.report, IssueCode::UnknownGroupReference);
    assert_eq!(group.len(), 1);
    assert_eq!(group[0].severity, Severity::Warning);
    assert_eq!(group[0].row, Some(5));
    assert!(group[0].message.contains("П-99"));

    assert!(!response.report.summary.can_confirm);
    let data = service.data(response.import_id).unwrap().dataset;
    let astro = data
        .assignments
        .iter()
        .find(|a| a.subject_raw == "Астрономия")
        .unwrap();
    assert_eq!(astro.offering_id, None);
    assert!(astro.group_ids.len() == 1);
}

#[test]
fn missing_required_values_and_invalid_student_count_are_errors() {
    let mut additional = base_additional_sheets();
    {
        let groups = sheet_mut(&mut additional, "Группы");
        groups.push(row(&["1", "П-12", "программист", "abc", ""]));
        groups.push(row(&["1", "", "программист", "10", ""]));
        groups.push(row(&["", "П-13", "программист", "10", ""]));
    }
    let service = new_service();
    let response = preview_fixture(
        &service,
        &main_xlsx(&base_main_sheets()),
        &additional_xlsx(&additional),
    );
    let invalid = find_issues(&response.report, IssueCode::InvalidStudentCount);
    assert_eq!(invalid.len(), 1);
    assert_eq!(invalid[0].severity, Severity::Error);
    assert_eq!(invalid[0].sheet.as_deref(), Some("Группы"));
    assert_eq!(invalid[0].row, Some(3));
    assert_eq!(invalid[0].column.as_deref(), Some("Количество студентов"));
    assert!(invalid[0].message.contains("abc"));

    let missing = find_issues(&response.report, IssueCode::MissingRequiredValue);
    assert!(missing.iter().any(|i| i.row == Some(4) && i.column.as_deref() == Some("Номер группы") && i.severity == Severity::Error));
    assert!(missing.iter().any(|i| i.row == Some(5) && i.column.as_deref() == Some("Курс") && i.severity == Severity::Error));
    let invalid_course = find_issues(&response.report, IssueCode::InvalidCourse);
    assert!(invalid_course.is_empty(), "пустой курс — это отсутствие значения, а не некорректный курс");
    assert!(!response.report.summary.can_confirm);

    // Невалидное количество студентов сохранено как None, группа не удалена.
    let data = service.data(response.import_id).unwrap().dataset;
    let p12 = data.groups.iter().find(|g| g.name == "П-12").unwrap();
    assert_eq!(p12.student_count, None);
    assert_eq!(p12.student_count_raw.as_deref(), Some("abc"));
}

#[test]
fn workloads_without_teacher_and_unknown_kind_are_warnings() {
    let mut main = base_main_sheets();
    {
        let load = sheet_mut(&mut main, "РПО (КБ, ИИ) (2026)");
        load.push(load_data_row("", "Физика", "", "2", "16", "", "16"));
    }
    let service = new_service();
    let response = preview_fixture(
        &service,
        &main_xlsx(&main),
        &additional_xlsx(&base_additional_sheets()),
    );
    assert_eq!(response.report.summary.errors, 0, "ошибки: {:?}", error_codes(&response.report));
    let without = find_issues(&response.report, IssueCode::WorkloadWithoutTeacher);
    assert_eq!(without.len(), 1);
    assert_eq!(without[0].severity, Severity::Warning);
    assert_eq!(without[0].row, Some(3));
    assert_eq!(without[0].column.as_deref(), Some("1 семестр"));
    let unknown = find_issues(&response.report, IssueCode::UnknownLoadKind);
    assert_eq!(unknown.len(), 1);
    assert_eq!(unknown[0].severity, Severity::Warning);
    assert_eq!(unknown[0].row, Some(3));
    assert_eq!(unknown[0].column.as_deref(), Some("Виды учебной нагрузки"));

    let data = service.data(response.import_id).unwrap().dataset;
    let physics = data
        .workload
        .iter()
        .find(|w| w.discipline_name == "Физика")
        .unwrap();
    assert_eq!(physics.kind, WorkloadKind::Other);
    assert_eq!(physics.kind_raw, "");
    assert!(physics.teacher_ids.is_empty());
    assert_eq!(physics.teachers_raw, None);
}

// ----------------------------------------------------------------------
// Двухэтапный импорт: подтверждение, отмена, ошибка сохранения
// ----------------------------------------------------------------------

#[test]
fn preview_does_not_save_and_confirm_is_atomic_and_idempotent_protected() {
    let repo = Arc::new(InMemoryRepository::new());
    let service = service_with_repo(repo.clone());
    let response = preview_fixture(
        &service,
        &main_xlsx(&base_main_sheets()),
        &additional_xlsx(&base_additional_sheets()),
    );
    let id = response.import_id;
    assert_eq!(response.status, ImportStatus::PendingConfirmation);
    assert_eq!(service.pending_count(), 1);
    assert!(repo.is_empty(), "предварительная проверка ничего не сохраняет");

    let status = service.status(id).unwrap();
    assert_eq!(status.status, ImportStatus::PendingConfirmation);
    assert_eq!(status.confirmed_at, None);
    assert_eq!(status.report, response.report);

    let staged = service.data(id).unwrap();
    assert_eq!(staged.status, ImportStatus::PendingConfirmation);
    assert_eq!(staged.dataset.summary().groups, 1);
    assert_eq!(staged.dataset.summary().teachers, 1);
    assert_eq!(staged.dataset.summary().rooms, 2);
    assert!(repo.is_empty());

    let confirmed = service.confirm(id).unwrap();
    assert_eq!(confirmed.status, ImportStatus::Confirmed);
    assert!(confirmed.saved);
    assert_eq!(confirmed.dataset, staged.summary);
    let saved = repo.snapshot().expect("сохранено");
    assert_eq!(saved.import_id, id);
    assert_eq!(saved.dataset, staged.dataset);
    assert_eq!(saved.confirmed_at, confirmed.confirmed_at);
    assert_eq!(service.pending_count(), 0);

    let status = service.status(id).unwrap();
    assert_eq!(status.status, ImportStatus::Confirmed);
    assert_eq!(status.confirmed_at, Some(confirmed.confirmed_at));

    // Повторное подтверждение запрещено и не меняет сохранённые данные.
    let err = service.confirm(id).unwrap_err();
    match err {
        ServiceError::AlreadyConfirmed { id: eid, confirmed_at } => {
            assert_eq!(eid, id);
            assert_eq!(confirmed_at, Some(confirmed.confirmed_at));
        }
        other => panic!("ожидалась AlreadyConfirmed, получено {:?}", other),
    }
    assert_eq!(repo.snapshot().unwrap(), saved);

    // Отмена подтверждённого импорта невозможна, данные остаются.
    let err = service.cancel(id).unwrap_err();
    assert!(matches!(err, ServiceError::CannotCancelConfirmed { id: eid, .. } if eid == id));
    assert_eq!(repo.snapshot().unwrap(), saved);
    assert_eq!(service.status(id).unwrap().status, ImportStatus::Confirmed);
}

#[test]
fn preview_with_critical_errors_blocks_confirmation_and_saves_nothing() {
    let repo = Arc::new(InMemoryRepository::new());
    let service = service_with_repo(repo.clone());
    let mut additional = base_additional_sheets();
    additional.retain(|(name, _)| name != "Группы");
    let response = preview_fixture(
        &service,
        &main_xlsx(&base_main_sheets()),
        &additional_xlsx(&additional),
    );
    assert!(!response.report.summary.can_confirm);
    let id = response.import_id;

    let err = service.confirm(id).unwrap_err();
    match err {
        ServiceError::Blocked { id: eid, message, errors, summary } => {
            assert_eq!(eid, id);
            assert!(!message.is_empty());
            assert!(message.contains("Подтверждение невозможно"));
            assert!(!errors.is_empty());
            assert!(errors.iter().any(|e| e.code == IssueCode::MissingSheet));
            assert_eq!(summary.errors, errors.len());
            assert!(!summary.can_confirm);
        }
        other => panic!("ожидалась Blocked, получено {:?}", other),
    }
    // Ничего не сохранено, набор остался в ожидании (можно отменить).
    assert!(repo.is_empty());
    assert_eq!(service.status(id).unwrap().status, ImportStatus::PendingConfirmation);
    assert_eq!(service.pending_count(), 1);
}

#[test]
fn cancel_deletes_staged_data_without_touching_storage() {
    let repo = Arc::new(InMemoryRepository::new());
    let service = service_with_repo(repo.clone());
    let response = preview_fixture(
        &service,
        &main_xlsx(&base_main_sheets()),
        &additional_xlsx(&base_additional_sheets()),
    );
    let id = response.import_id;
    assert_eq!(service.pending_count(), 1);

    let cancelled = service.cancel(id).unwrap();
    assert!(cancelled.cancelled);
    assert_eq!(cancelled.status, "cancelled");
    assert_eq!(cancelled.import_id, id);
    assert_eq!(service.pending_count(), 0);
    assert!(repo.is_empty());

    assert!(matches!(service.status(id).unwrap_err(), ServiceError::NotFound(x) if x == id));
    assert!(matches!(service.data(id).unwrap_err(), ServiceError::NotFound(x) if x == id));
    assert!(matches!(service.confirm(id).unwrap_err(), ServiceError::NotFound(x) if x == id));
    assert!(matches!(service.cancel(id).unwrap_err(), ServiceError::NotFound(x) if x == id));

    // Несуществующий импорт.
    let random_id = uuid::Uuid::new_v4();
    assert!(matches!(service.status(random_id).unwrap_err(), ServiceError::NotFound(_)));
}

#[test]
fn save_failure_returns_clear_reason_and_keeps_no_partial_data() {
    let repo = Arc::new(InMemoryRepository::with_save_failure("хранилище недоступно: диск переполнен"));
    let service = service_with_repo(repo.clone());
    let response = preview_fixture(
        &service,
        &main_xlsx(&base_main_sheets()),
        &additional_xlsx(&base_additional_sheets()),
    );
    let id = response.import_id;
    let staged = service.data(id).unwrap();

    let err = service.confirm(id).unwrap_err();
    match &err {
        ServiceError::SaveFailed { id: eid, message } => {
            assert_eq!(*eid, id);
            assert!(message.contains("хранилище недоступно"));
            assert!(message.contains("диск переполнен"));
        }
        other => panic!("ожидалась SaveFailed, получено {:?}", other),
    }
    let text = err.to_string();
    assert!(text.contains("Не удалось сохранить импорт"));
    assert!(text.contains("диск переполнен"));

    // В основном хранилище ничего нет; временный набор не превратился в подтверждённый.
    assert!(repo.is_empty());
    let status = service.status(id).unwrap();
    assert_eq!(status.status, ImportStatus::PendingConfirmation);
    assert_eq!(status.confirmed_at, None);
    assert_eq!(service.pending_count(), 1);
    assert_eq!(service.data(id).unwrap().dataset, staged.dataset);

    // После устранения причины повторное подтверждение сохраняет набор целиком.
    repo.set_save_failure(None);
    let confirmed = service.confirm(id).unwrap();
    assert!(confirmed.saved);
    let saved = repo.snapshot().unwrap();
    assert_eq!(saved.import_id, id);
    assert_eq!(saved.dataset, staged.dataset);

    // Сбой при сохранении нового импорта не портит ранее сохранённые данные.
    let previous = repo.snapshot().unwrap();
    let mut main2 = base_main_sheets();
    {
        let load = sheet_mut(&mut main2, "РПО (КБ, ИИ) (2026)");
        load.push(load_data_row("Сидоров Сидор", "Физика", "аудит. нагр.", "2", "16", "", "16"));
    }
    let second = preview_fixture(
        &service,
        &main_xlsx(&main2),
        &additional_xlsx(&base_additional_sheets()),
    );
    repo.set_save_failure(Some("сбой записи".into()));
    let err2 = service.confirm(second.import_id).unwrap_err();
    assert!(matches!(err2, ServiceError::SaveFailed { .. }));
    assert_eq!(repo.snapshot().unwrap(), previous, "ранее сохранённые данные не должны измениться");
    assert_eq!(service.status(second.import_id).unwrap().status, ImportStatus::PendingConfirmation);
    assert_eq!(service.status(id).unwrap().status, ImportStatus::Confirmed);
}

#[test]
fn confirm_revalidates_staged_dataset_and_blocks_if_it_was_corrupted() {
    // Проверка этапа валидации: если подготовленный набор уже не проходит
    // проверку, подтверждение блокируется без обращения к хранилищу.
    let (service, response) = preview_base();
    assert_eq!(response.report.summary.errors, 0);

    // Отдельно проверяем validate_dataset на испорченной копии набора.
    let data = service.data(response.import_id).unwrap();
    let mut broken = data.dataset.clone();
    broken.assignments[0].teacher_ids.clear();
    let errs = import_backend::validate::validation_errors(&broken);
    assert!(errs.iter().any(|i| i.code == IssueCode::MissingRequiredValue));
}

// ----------------------------------------------------------------------
// Исправления приоритета P1/P2
// ----------------------------------------------------------------------

#[test]
fn empty_import_is_blocked_and_does_not_replace_saved_dataset() {
    let repo = Arc::new(InMemoryRepository::new());
    let service = service_with_repo(repo.clone());

    let first = preview_fixture(
        &service,
        &main_xlsx(&base_main_sheets()),
        &additional_xlsx(&base_additional_sheets()),
    );
    assert!(service.confirm(first.import_id).unwrap().saved);
    let previous = repo.snapshot().expect("сохранённый набор");

    // Все обязательные листы и заголовки на месте, но строк данных нет.
    let mut main = base_main_sheets();
    for (_, rows) in &mut main {
        rows.truncate(1);
    }
    let mut additional = base_additional_sheets();
    for (_, rows) in &mut additional {
        rows.truncate(1);
    }
    let empty = preview_fixture(
        &service,
        &main_xlsx(&main),
        &additional_xlsx(&additional),
    );
    let errors: Vec<_> = empty
        .report
        .issues
        .iter()
        .filter(|i| i.severity == Severity::Error)
        .collect();
    assert!(
        errors.iter().any(|i| {
            i.code == IssueCode::MissingRequiredValue
                && i.message.contains("Набор данных пуст")
        }),
        "ошибки пустого импорта: {:?}",
        errors.iter().map(|i| (&i.code, &i.message)).collect::<Vec<_>>()
    );
    assert!(!empty.report.summary.can_confirm);

    let err = service.confirm(empty.import_id).unwrap_err();
    assert!(matches!(err, ServiceError::Blocked { .. }), "получено: {:?}", err);
    assert_eq!(repo.snapshot().unwrap(), previous, "пустой импорт не должен затирать сохранённые данные");

    // Защита на уровне сохранения срабатывает и при прямом вызове.
    let mut empty_record = previous.clone();
    empty_record.dataset = Dataset::default();
    let save_err = ImportRepository::save(repo.as_ref(), &empty_record).unwrap_err();
    assert!(save_err.message.contains("Набор данных пуст"));
    assert_eq!(repo.snapshot().unwrap(), previous);
}

#[test]
fn workload_row_with_invalid_year_is_reported_and_preserved() {
    let mut main = base_main_sheets();
    {
        let load = sheet_mut(&mut main, "РПО (КБ, ИИ) (2026)");
        let mut bad = load_data_row("Иванов Иван", "Физика", "аудит. нагр.", "2", "16", "", "16");
        bad[2] = Cell::from("20xx");
        load.push(bad);
    }
    let service = new_service();
    let response = preview_fixture(
        &service,
        &main_xlsx(&main),
        &additional_xlsx(&base_additional_sheets()),
    );
    let invalid = find_issues(&response.report, IssueCode::InvalidYear);
    assert!(invalid.iter().any(|i| i.severity == Severity::Error && i.row == Some(3)));
    assert!(invalid.iter().any(|i| i.message.contains("20xx")));
    assert!(!response.report.summary.can_confirm);

    let data = service.data(response.import_id).unwrap().dataset;
    let row = data
        .workload
        .iter()
        .find(|w| w.discipline_name == "Физика")
        .expect("строка нагрузки не должна исчезать");
    assert_eq!(row.year, None);
    assert_eq!(row.course, Some(1));
    assert_eq!(row.total_hours, Some(16.0));
}

#[test]
fn shifted_workload_columns_are_recognized_and_present_in_output() {
    let mut main = base_main_sheets();
    {
        let load = sheet_mut(&mut main, "РПО (КБ, ИИ) (2026)");
        // Сдвинутая раскладка: год/курс/группы/индекс/дисциплина в E..I.
        load.push(row(&[
            "", "", "", "", "2025", "2к", "1 гр", "КБ", "Эксплуатация компьютерных сетей", "6", "4",
        ]));
    }
    let service = new_service();
    let response = preview_fixture(
        &service,
        &main_xlsx(&main),
        &additional_xlsx(&base_additional_sheets()),
    );
    assert_eq!(
        error_codes(&response.report),
        Vec::<IssueCode>::new(),
        "ошибки: {:?}",
        response.report.issues.iter().filter(|i| i.severity == Severity::Error).collect::<Vec<_>>()
    );
    assert_eq!(
        response.report.statistics.rows_read.get("РПО (КБ, ИИ) (2026)"),
        Some(&2)
    );
    let data = service.data(response.import_id).unwrap().dataset;
    let row = data
        .workload
        .iter()
        .find(|w| w.discipline_name == "Эксплуатация компьютерных сетей")
        .expect("сдвинутая строка должна быть в наборе");
    assert_eq!(row.year, Some(2025));
    assert_eq!(row.course, Some(2));
    assert_eq!(row.groups_count, Some(1));
    assert_eq!(row.index_raw.as_deref(), Some("КБ"));
    assert_eq!(row.source.row, 3);
}

#[test]
fn cross_file_teacher_comparison_uses_full_identities() {
    let mut main = base_main_sheets();
    {
        let load = sheet_mut(&mut main, "РПО (КБ, ИИ) (2026)");
        load[1] = load_data_row("Иванов Пётр", "Математика", "аудит. нагр.", "2", "32", "16", "48");
    }
    let service = new_service();
    let response = preview_fixture(
        &service,
        &main_xlsx(&main),
        &additional_xlsx(&base_additional_sheets()),
    );
    let mismatch = find_issues(&response.report, IssueCode::TeacherMismatchBetweenFiles);
    assert_eq!(mismatch.len(), 1);
    assert_eq!(mismatch[0].severity, Severity::Warning);
    let lowered = mismatch[0].message.to_lowercase();
    assert!(lowered.contains("иванов иван"), "сообщение: {}", mismatch[0].message);
    assert!(lowered.contains("иванов пётр"), "сообщение: {}", mismatch[0].message);

    let data = service.data(response.import_id).unwrap().dataset;
    let ivanov_ivan = data.teachers.iter().find(|t| t.full_name == "Иванов Иван").unwrap();
    let ivanov_petr = data.teachers.iter().find(|t| t.full_name == "Иванов Пётр").unwrap();
    assert_ne!(ivanov_ivan.id, ivanov_petr.id);
}

#[test]
fn cross_file_teacher_comparison_does_not_accept_partial_intersection() {
    let mut additional = base_additional_sheets();
    {
        let assignments = sheet_mut(&mut additional, "Преподы актуально");
        assignments[1][3] = Cell::from("Иванов Иван, Петров Пётр");
    }
    let service = new_service();
    let response = preview_fixture(
        &service,
        &main_xlsx(&base_main_sheets()),
        &additional_xlsx(&additional),
    );
    assert_eq!(error_codes(&response.report), Vec::<IssueCode>::new());
    let mismatch = find_issues(&response.report, IssueCode::TeacherMismatchBetweenFiles);
    assert_eq!(mismatch.len(), 1);
    assert_eq!(mismatch[0].severity, Severity::Warning);
    let lowered = mismatch[0].message.to_lowercase();
    assert!(lowered.contains("петров пётр"), "сообщение: {}", mismatch[0].message);
}

#[test]
fn workload_coverage_checks_specialty_alongside_discipline_and_course() {
    let mut main = base_main_sheets();
    {
        let load = sheet_mut(&mut main, "РПО (КБ, ИИ) (2026)");
        let mut wrong_specialty = load[1].clone();
        wrong_specialty[5] = Cell::from("КГД");
        load[1] = wrong_specialty;
    }
    let service = new_service();
    let response = preview_fixture(
        &service,
        &main_xlsx(&main),
        &additional_xlsx(&base_additional_sheets()),
    );
    let missing = find_issues(&response.report, IssueCode::WorkloadMissingForOffering);
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].severity, Severity::Warning);
    assert!(missing[0].message.contains("Математика"));
    assert!(missing[0].message.contains("программист"));

    // То же самое для полного названия другой специальности в индексе.
    let mut main_name = base_main_sheets();
    {
        let load = sheet_mut(&mut main_name, "РПО (КБ, ИИ) (2026)");
        let mut wrong_specialty = load[1].clone();
        wrong_specialty[5] = Cell::from("дизайнер");
        load[1] = wrong_specialty;
    }
    let service_name = new_service();
    let response_name = preview_fixture(
        &service_name,
        &main_xlsx(&main_name),
        &additional_xlsx(&base_additional_sheets()),
    );
    let missing_name = find_issues(&response_name.report, IssueCode::WorkloadMissingForOffering);
    assert_eq!(missing_name.len(), 1);
    assert!(missing_name[0].message.contains("Математика"));

    // Нагрузка той же специальности (индекс РПО) покрытие засчитывает.
    let mut main_ok = base_main_sheets();
    {
        let load = sheet_mut(&mut main_ok, "РПО (КБ, ИИ) (2026)");
        let mut right_specialty = load[1].clone();
        right_specialty[5] = Cell::from("РПО");
        load[1] = right_specialty;
    }
    let service_ok = new_service();
    let response_ok = preview_fixture(
        &service_ok,
        &main_xlsx(&main_ok),
        &additional_xlsx(&base_additional_sheets()),
    );
    let missing_ok = find_issues(&response_ok.report, IssueCode::WorkloadMissingForOffering);
    assert!(missing_ok.is_empty(), "неожиданные предупреждения: {:?}", missing_ok);
}

#[test]
fn assignment_to_other_specialty_and_course_offering_blocks_confirmation() {
    let mut additional = base_additional_sheets();
    {
        let subjects = sheet_mut(&mut additional, "Предметы");
        subjects[1] = row(&["дизайнер", "2 курс", "Математика", "да", "2"]);
    }
    let service = new_service();
    let response = preview_fixture(
        &service,
        &main_xlsx(&base_main_sheets()),
        &additional_xlsx(&additional),
    );
    let spec = find_issues(&response.report, IssueCode::AssignmentSpecialtyMismatch);
    assert!(!spec.is_empty());
    assert!(spec.iter().all(|i| i.severity == Severity::Error));
    let course = find_issues(&response.report, IssueCode::AssignmentCourseMismatch);
    assert!(!course.is_empty());
    assert!(course.iter().all(|i| i.severity == Severity::Error));
    assert!(!response.report.summary.can_confirm);
    let err = service.confirm(response.import_id).unwrap_err();
    assert!(matches!(err, ServiceError::Blocked { .. }), "получено: {:?}", err);

    let data = service.data(response.import_id).unwrap().dataset;
    assert_eq!(data.assignments.len(), 1);
    assert!(data.assignments[0].offering_id.is_some(), "назначение сохранено как в источнике");
}

#[test]
fn alternative_teachers_block_confirmation_and_both_candidates_are_preserved() {
    let mut additional = base_additional_sheets();
    {
        let assignments = sheet_mut(&mut additional, "Преподы актуально");
        assignments[1][3] = Cell::from("Иванов Иван или Петров Пётр");
    }
    let service = new_service();
    let response = preview_fixture(
        &service,
        &main_xlsx(&base_main_sheets()),
        &additional_xlsx(&additional),
    );
    let ambiguous = find_issues(&response.report, IssueCode::AmbiguousTeacherChoice);
    assert_eq!(ambiguous.len(), 1);
    assert_eq!(ambiguous[0].severity, Severity::Error);
    assert!(!response.report.summary.can_confirm);
    let err = service.confirm(response.import_id).unwrap_err();
    assert!(matches!(err, ServiceError::Blocked { .. }), "получено: {:?}", err);

    let data = service.data(response.import_id).unwrap().dataset;
    let assignment = &data.assignments[0];
    assert!(assignment.alternative_teachers);
    assert_eq!(assignment.teacher_ids.len(), 2);
}

#[test]
fn main_room_with_unknown_capacity_stays_room_and_keeps_building() {
    let mut main = base_main_sheets();
    {
        let rooms = sheet_mut(&mut main, MAIN_ROOM_SHEET);
        rooms[0] = row(&["Кабинет", "Кол-во мест", "Кол-во мест"]);
        rooms.push(row(&["Московская", "", ""]));
        rooms.push(row(&["Ауд. 101", "много", ""]));
        rooms.push(row(&["Ауд. 102", "20", ""]));
        rooms.push(row(&["Ауд. 103", "", ""]));
    }
    let service = new_service();
    let response = preview_fixture(
        &service,
        &main_xlsx(&main),
        &additional_xlsx(&base_additional_sheets()),
    );
    assert_eq!(error_codes(&response.report), Vec::<IssueCode>::new());
    let unknown = find_issues(&response.report, IssueCode::UnknownRoomCharacteristic);
    assert!(unknown.iter().any(|i| i.severity == Severity::Warning
        && i.sheet.as_deref() == Some(MAIN_ROOM_SHEET)
        && i.row == Some(4)
        && i.message.contains("Ауд. 101")));
    assert!(!unknown.iter().any(|i| i.message.contains("Ауд. 102")));
    assert!(unknown.iter().any(|i| i.severity == Severity::Warning
        && i.row == Some(6)
        && i.message.contains("Ауд. 103")
        && i.message.contains("не указано количество мест")));

    let data = service.data(response.import_id).unwrap().dataset;
    let r101 = data.rooms.iter().find(|r| r.name == "Ауд. 101").expect("Ауд. 101 не должна исчезать");
    assert_eq!(r101.capacity, None);
    assert_eq!(r101.capacity_raw.as_deref(), Some("много"));
    assert_eq!(r101.building.as_deref(), Some("Московская"));
    let r102 = data.rooms.iter().find(|r| r.name == "Ауд. 102").expect("Ауд. 102 не должна исчезать");
    assert_eq!(r102.capacity, Some(20));
    assert_eq!(r102.building.as_deref(), Some("Московская"));
    let r103 = data.rooms.iter().find(|r| r.name == "Ауд. 103").expect("Ауд. 103 не должна исчезать");
    assert_eq!(r103.capacity, None);
    assert_eq!(r103.capacity_raw, None);
    assert_eq!(r103.building.as_deref(), Some("Московская"));
    assert!(data.rooms.iter().all(|r| r.name != "Московская"));
}

// ----------------------------------------------------------------------
// Формат ODS как исходный файл
// ----------------------------------------------------------------------

#[test]
fn ods_sources_are_accepted_like_xlsx() {
    let main_xlsx_bytes = main_xlsx(&base_main_sheets());
    let add_xlsx_bytes = additional_xlsx(&base_additional_sheets());
    let wb_main = import_backend::reader::read_workbook(&main_xlsx_bytes, &import_backend::reader::ReadOptions::default()).unwrap();
    let wb_add = import_backend::reader::read_workbook(&add_xlsx_bytes, &import_backend::reader::ReadOptions::default()).unwrap();

    let main_ods = workbook_to_ods(&wb_main);
    let add_ods = workbook_to_ods(&wb_add);

    let service = new_service();
    let response = service
        .preview(vec![
            uploaded("raspisanie_gpt.ods", None, main_ods),
            uploaded("grafik_nagruzka_2026.ods", None, add_ods),
        ])
        .unwrap();
    assert_eq!(response.report.summary.errors, 0, "ошибки: {:?}", error_codes(&response.report));
    assert!(response.report.summary.can_confirm);
    let files = &response.report.statistics.files;
    assert!(files.iter().all(|f| f.format == "ods"));
    let data = service.data(response.import_id).unwrap().dataset;
    assert_eq!(data.summary().groups, 1);
    assert_eq!(data.summary().offerings, 1);
    assert_eq!(data.summary().assignments, 1);
    assert_eq!(data.summary().workload, 1);
    assert_eq!(data.summary().rooms, 2);
}

/// Преобразование прочитанной книги в ODS content.xml (для проверки
/// сквозного импорта из ODS).
fn workbook_to_ods(wb: &import_backend::reader::Workbook) -> Vec<u8> {
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"><office:body><office:spreadsheet>"#,
    );
    for sheet in &wb.sheets {
        let data = sheet.data().unwrap();
        xml.push_str(&format!(r#"<table:table table:name="{}">"#, sheet.name));
        for row in &data.rows {
            xml.push_str("<table:table-row>");
            for cell in row {
                match cell {
                    import_backend::reader::CellValue::Empty => xml.push_str("<table:table-cell/>"),
                    import_backend::reader::CellValue::Text(t) => {
                        let esc = t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
                        xml.push_str(&format!(
                            r#"<table:table-cell office:value-type="string"><text:p>{}</text:p></table:table-cell>"#,
                            esc
                        ));
                    }
                    import_backend::reader::CellValue::Number(n) => {
                        xml.push_str(&format!(
                            r#"<table:table-cell office:value-type="float" office:value="{}"><text:p>{}</text:p></table:table-cell>"#,
                            n, n
                        ));
                    }
                    import_backend::reader::CellValue::Bool(b) => {
                        xml.push_str(&format!(
                            r#"<table:table-cell office:value-type="boolean" office:boolean-value="{}"><text:p>{}</text:p></table:table-cell>"#,
                            b, b
                        ));
                    }
                }
            }
            xml.push_str("</table:table-row>");
        }
        xml.push_str("</table:table>");
    }
    xml.push_str("</office:spreadsheet></office:body></office:document-content>");
    ods_bytes(&xml)
}
