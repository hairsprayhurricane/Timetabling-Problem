//! Общие помощники тестов: сборка минимальных XLSX/ODS-книг в памяти и
//! эталонные наборы листов для проверки конвейера импорта.
#![allow(dead_code)]

use import_backend::repository::InMemoryRepository;
use import_backend::service::{ImportService, PreviewResponse};
use import_backend::source::{UploadedFile, SourceRole};
use std::io::{Cursor, Write};
use std::sync::Arc;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

#[derive(Debug, Clone)]
pub enum Cell {
    Text(String),
    Number(f64),
    Empty,
}

impl From<&str> for Cell {
    fn from(s: &str) -> Self {
        if s.is_empty() {
            Cell::Empty
        } else {
            Cell::Text(s.to_string())
        }
    }
}

impl From<String> for Cell {
    fn from(s: String) -> Self {
        if s.is_empty() {
            Cell::Empty
        } else {
            Cell::Text(s)
        }
    }
}

impl From<f64> for Cell {
    fn from(n: f64) -> Self {
        Cell::Number(n)
    }
}

impl From<i32> for Cell {
    fn from(n: i32) -> Self {
        Cell::Number(n as f64)
    }
}

pub type Row = Vec<Cell>;

/// Строка из текстовых ячеек (удобно для табличных фикстур).
pub fn row(cells: &[&str]) -> Row {
    cells.iter().map(|c| Cell::from(*c)).collect()
}

pub type FixtureSheet = (String, Vec<Row>);

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn col_letter(mut col: usize) -> String {
    let mut out = Vec::new();
    loop {
        out.push((b'A' + (col % 26) as u8) as char);
        if col < 26 {
            break;
        }
        col = col / 26 - 1;
    }
    out.iter().rev().collect()
}

fn cell_ref(row: usize, col: usize) -> String {
    format!("{}{}", col_letter(col), row + 1)
}

/// Минимальный ZIP-архив из набора «имя → содержимое».
pub fn zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut cursor);
        let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, bytes) in entries {
            zip.start_file(*name, options).expect("start_file");
            zip.write_all(bytes).expect("write zip entry");
        }
        zip.finish().expect("finish zip");
    }
    cursor.into_inner()
}

/// Сборка XLSX-книги из листов (inline-строки и числовые ячейки).
pub fn xlsx_bytes(sheets: &[FixtureSheet]) -> Vec<u8> {
    let mut workbook = String::new();
    workbook.push_str(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>"#,
    );
    let mut rels = String::new();
    rels.push_str(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    let mut sheet_xmls: Vec<(String, String)> = Vec::new();

    for (i, (name, rows)) in sheets.iter().enumerate() {
        let idx = i + 1;
        let rid = format!("rId{}", idx);
        workbook.push_str(&format!(
            r#"<sheet name="{}" sheetId="{}" r:id="{}"/>"#,
            xml_escape(name),
            idx,
            rid
        ));
        rels.push_str(&format!(
            r#"<Relationship Id="{}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{}.xml"/>"#,
            rid, idx
        ));

        let mut xml = String::new();
        xml.push_str(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#,
        );
        for (r, cells) in rows.iter().enumerate() {
            xml.push_str(&format!(r#"<row r="{}">"#, r + 1));
            for (c, cell) in cells.iter().enumerate() {
                let r_ref = cell_ref(r, c);
                match cell {
                    Cell::Empty => {}
                    Cell::Text(text) => {
                        xml.push_str(&format!(
                            r#"<c r="{}" t="inlineStr"><is><t xml:space="preserve">{}</t></is></c>"#,
                            r_ref,
                            xml_escape(text)
                        ));
                    }
                    Cell::Number(n) => {
                        xml.push_str(&format!(r#"<c r="{}"><v>{}</v></c>"#, r_ref, n));
                    }
                }
            }
            xml.push_str("</row>");
        }
        xml.push_str("</sheetData></worksheet>");
        sheet_xmls.push((format!("xl/worksheets/sheet{}.xml", idx), xml));
    }
    workbook.push_str("</sheets></workbook>");
    rels.push_str("</Relationships>");

    let mut entries: Vec<(String, Vec<u8>)> = vec![
        ("xl/workbook.xml".to_string(), workbook.into_bytes()),
        ("xl/_rels/workbook.xml.rels".to_string(), rels.into_bytes()),
    ];
    for (name, xml) in sheet_xmls {
        entries.push((name, xml.into_bytes()));
    }
    let refs: Vec<(&str, &[u8])> = entries.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect();
    zip_bytes(&refs)
}

/// Минимальная ODS-книга из готового `content.xml`.
pub fn ods_bytes(content_xml: &str) -> Vec<u8> {
    zip_bytes(&[("content.xml", content_xml.as_bytes())])
}

// ----------------------------------------------------------------------
// Эталонные исходные файлы (минимальные, но полностью валидные)
// ----------------------------------------------------------------------

pub const MAIN_LOAD_SHEETS: [&str; 5] = [
    "РПО (КБ, ИИ) (2026)",
    "Общеобраз",
    "РПО (КБ, ИИ)",
    "ДИЗ (КГД, Реклама)",
    "Реклама",
];

pub const MAIN_ROOM_SHEET: &str = "Кабинеты 26-27";
pub const OPTIONAL_LOAD_SHEET: &str = "нагрузка на 2 сем. 3 курс РПО";

pub fn load_header() -> Row {
    row(&[
        "№",
        "1 семестр",
        "Год набора",
        "Курс",
        "Кол-во групп",
        "Индекс",
        "Компоненты программы",
        "Виды учебной нагрузки",
        "2 семестр",
        "Всего семестр (час.)",
        "Всего семестр (час.)",
        "Итого",
    ])
}

pub fn load_data_row(
    teacher: &str,
    discipline: &str,
    kind: &str,
    groups: &str,
    sem1: &str,
    sem2: &str,
    total: &str,
) -> Row {
    row(&[
        "1",
        teacher,
        "2026",
        "1 курс",
        groups,
        "Индекс 1",
        discipline,
        kind,
        "",
        sem1,
        sem2,
        total,
    ])
}

/// Валидный основной файл: один лист с одной строкой нагрузки, остальные
/// листы содержат только заголовки; лист аудиторий — одна аудитория.
pub fn base_main_sheets() -> Vec<FixtureSheet> {
    let mut sheets: Vec<FixtureSheet> = Vec::new();
    for (i, name) in MAIN_LOAD_SHEETS.iter().enumerate() {
        let mut rows = vec![load_header()];
        if i == 0 {
            rows.push(load_data_row(
                "Иванов Иван",
                "Математика",
                "аудит. нагр.",
                "2",
                "32",
                "16",
                "48",
            ));
        }
        sheets.push((name.to_string(), rows));
    }
    sheets.push((
        MAIN_ROOM_SHEET.to_string(),
        vec![row(&["Кабинет", "Кол-во мест"]), row(&["Ауд. 1", "15"])],
    ));
    sheets
}

/// Валидный дополнительный файл.
pub fn base_additional_sheets() -> Vec<FixtureSheet> {
    vec![
        (
            "Группы".to_string(),
            vec![
                row(&[
                    "Курс",
                    "Номер группы",
                    "Специальность",
                    "Количество студентов",
                    "Совмещение на онлайн",
                ]),
                row(&["1", "П-11", "программист", "12", ""]),
            ],
        ),
        (
            "Предметы".to_string(),
            vec![
                row(&[
                    "Специальность",
                    "1 курс",
                    "Предмет",
                    "Наличие компьютера",
                    "Количество пар в неделю (по КУГу)",
                ]),
                row(&["программист", "1 курс", "Математика", "да", "2"]),
            ],
        ),
        (
            "Преподы актуально".to_string(),
            vec![
                row(&[
                    "Специальность",
                    "1 курс",
                    "Предмет",
                    "Преподаватель",
                    "Группы, которые ведет преподаватель",
                ]),
                row(&["программист", "1 курс", "Математика", "Иванов Иван", "П-11"]),
            ],
        ),
        (
            "Кабинеты".to_string(),
            vec![
                row(&[
                    "Кабинет",
                    "Количество мест с компьютерами",
                    "Мощность компьютеров",
                    "1 смена (1-3 пара)",
                    "2 смена (4-7 пара)",
                    "Понедельник",
                    "Вторник",
                    "Среда",
                    "Четверг",
                    "Пятница",
                ]),
                row(&[
                    "Ауд. 2", "10", "300 Вт", "да", "нет", "да", "да", "нет", "да", "нет",
                ]),
            ],
        ),
    ]
}

/// Найти лист по имени и получить изменяемую ссылку на его строки.
pub fn sheet_mut<'a>(sheets: &'a mut [FixtureSheet], name: &str) -> &'a mut Vec<Row> {
    &mut sheets
        .iter_mut()
        .find(|(n, _)| n == name)
        .unwrap_or_else(|| panic!("лист «{}» отсутствует в фикстуре", name))
        .1
}

pub fn main_xlsx(sheets: &[FixtureSheet]) -> Vec<u8> {
    xlsx_bytes(sheets)
}

pub fn additional_xlsx(sheets: &[FixtureSheet]) -> Vec<u8> {
    xlsx_bytes(sheets)
}

pub fn uploads(main: Vec<u8>, additional: Vec<u8>) -> Vec<UploadedFile> {
    vec![
        UploadedFile {
            name: "raspisanie_gpt.xlsx".to_string(),
            role: None,
            bytes: main,
        },
        UploadedFile {
            name: "grafik_nagruzka_2026.xlsx".to_string(),
            role: None,
            bytes: additional,
        },
    ]
}

pub fn service_with_repo(repo: Arc<InMemoryRepository>) -> ImportService {
    ImportService::new(repo)
}

pub fn new_service() -> ImportService {
    ImportService::new(Arc::new(InMemoryRepository::new()))
}

pub fn preview_fixture(service: &ImportService, main: &[u8], additional: &[u8]) -> PreviewResponse {
    service
        .preview(uploads(main.to_vec(), additional.to_vec()))
        .expect("preview не должен возвращать ошибку сервиса")
}

/// Быстрый запуск предварительной проверки на эталонных файлах.
pub fn preview_base() -> (ImportService, PreviewResponse) {
    let service = new_service();
    let main = main_xlsx(&base_main_sheets());
    let additional = additional_xlsx(&base_additional_sheets());
    let response = preview_fixture(&service, &main, &additional);
    (service, response)
}

pub fn real_main_bytes() -> Vec<u8> {
    std::fs::read("data/raspisanie_gpt.xlsx").expect("реальный основной файл data/raspisanie_gpt.xlsx")
}

pub fn real_additional_bytes() -> Vec<u8> {
    std::fs::read("data/grafik_nagruzka_2026.xlsx")
        .expect("реальный дополнительный файл data/grafik_nagruzka_2026.xlsx")
}

pub fn real_uploads() -> Vec<UploadedFile> {
    vec![
        UploadedFile {
            name: "raspisanie_gpt.xlsx".to_string(),
            role: None,
            bytes: real_main_bytes(),
        },
        UploadedFile {
            name: "grafik_nagruzka_2026.xlsx".to_string(),
            role: None,
            bytes: real_additional_bytes(),
        },
    ]
}

pub fn uploaded(name: &str, role: Option<SourceRole>, bytes: Vec<u8>) -> UploadedFile {
    UploadedFile {
        name: name.to_string(),
        role,
        bytes,
    }
}
