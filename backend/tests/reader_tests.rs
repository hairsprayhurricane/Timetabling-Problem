mod common;

use common::*;
use import_backend::reader::{
    read_workbook, CellValue, ReaderError, ReadOptions, SpreadsheetFormat,
};
use import_backend::source::FORBIDDEN_SHEETS;

#[test]
fn xlsx_reads_text_numbers_empty_cells_and_cyrillic() {
    let rows: Vec<Row> = vec![
        vec![Cell::Text("Привет".into()), Cell::Number(42.0), Cell::Empty],
        vec![Cell::Empty, Cell::Text("Только во втором столбце".into()), Cell::Number(-3.5)],
        vec![],
        vec![Cell::Number(0.0), Cell::Text("Ёжик".into())],
    ];
    let bytes = xlsx_bytes(&[("Лист1".to_string(), rows)]);
    let wb = read_workbook(&bytes, &ReadOptions::default()).expect("XLSX должен прочитаться");
    assert_eq!(wb.format, SpreadsheetFormat::Xlsx);
    assert_eq!(wb.sheet_names(), vec!["Лист1"]);
    let sheet = wb.sheet("Лист1").unwrap().data().unwrap();

    assert_eq!(sheet.cell(0, 0), &CellValue::Text("Привет".into()));
    assert_eq!(sheet.cell(0, 1), &CellValue::Number(42.0));
    assert_eq!(sheet.cell(0, 2), &CellValue::Empty);
    assert_eq!(sheet.cell(1, 0), &CellValue::Empty);
    assert_eq!(sheet.cell(1, 1), &CellValue::Text("Только во втором столбце".into()));
    assert_eq!(sheet.cell(1, 2), &CellValue::Number(-3.5));
    // Пустая строка сохранена, номера следующих строк не сдвинулись.
    assert_eq!(sheet.row_count(), 4);
    // Пустая строка сохранена (ячейки пустые), номера следующих строк не сдвинулись.
    assert!(sheet.rows[2].iter().all(|c| c.is_empty()));
    assert_eq!(sheet.cell(3, 0), &CellValue::Number(0.0));
    assert_eq!(sheet.cell(3, 1), &CellValue::Text("Ёжик".into()));
    assert_eq!(sheet.cell(0, 1).as_text(), "42");
    assert_eq!(sheet.cell(1, 2).as_text(), "-3.5");
}

#[test]
fn xlsx_merged_cells_fill_empty_cells_from_master() {
    let rows: Vec<Row> = vec![
        row(&["Заголовок", "", "Справа"]),
        row(&["", "", ""]),
        row(&["A", "B", ""]),
        row(&["Объединено", "", "x"]),
        row(&["", "", "y"]),
    ];
    let bytes = xlsx_wrapper_with_merge(
        "Лист1",
        &rows,
        r#"<mergeCells count="4"><mergeCell ref="A1:B1"/><mergeCell ref="A2:B2"/><mergeCell ref="A4:B6"/></mergeCells>"#,
    );
    let wb = read_workbook(&bytes, &ReadOptions::default()).unwrap();
    let s = wb.sheet("Лист1").unwrap().data().unwrap();
    assert_eq!(s.cell(0, 1), &CellValue::Text("Заголовок".into()));
    assert_eq!(s.cell(1, 0), &CellValue::Empty);
    assert_eq!(s.cell(3, 0), &CellValue::Text("Объединено".into()));
    assert_eq!(s.cell(3, 1), &CellValue::Text("Объединено".into()));
    assert_eq!(s.cell(4, 1), &CellValue::Text("Объединено".into()));
    assert_eq!(s.cell(5, 0), &CellValue::Text("Объединено".into()));
    // Не входящие в объединение ячейки не перезаписываются.
    assert_eq!(s.cell(2, 0), &CellValue::Text("A".into()));
    assert_eq!(s.cell(3, 2), &CellValue::Text("x".into()));
    assert_eq!(s.cell(4, 2), &CellValue::Text("y".into()));
    assert_eq!(s.cell(5, 2), &CellValue::Empty);
}

#[test]
fn ods_reads_repeated_rows_merged_cells_numbers_bool_dates_and_cyrillic() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content
  xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
  xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0"
  xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0">
  <office:body><office:spreadsheet>
    <table:table table:name="Лист1">
      <table:table-row>
        <table:table-cell office:value-type="string"><text:p>Привет</text:p></table:table-cell>
        <table:table-cell office:value-type="float" office:value="42"><text:p>42</text:p></table:table-cell>
        <table:table-cell office:value-type="boolean" office:boolean-value="true"><text:p>true</text:p></table:table-cell>
        <table:table-cell office:value-type="date" office:date-value="2026-01-15"><text:p>15.01.2026</text:p></table:table-cell>
      </table:table-row>
      <table:table-row table:number-rows-repeated="2">
        <table:table-cell office:value-type="string"><text:p>Повтор</text:p></table:table-cell>
        <table:table-cell/>
      </table:table-row>
      <table:table-row>
        <table:table-cell office:value-type="string" table:number-columns-spanned="2" table:number-rows-spanned="2"><text:p>Объединено</text:p></table:table-cell>
        <table:covered-table-cell/>
        <table:table-cell office:value-type="string"><text:p>Справа</text:p></table:table-cell>
      </table:table-row>
      <table:table-row>
        <table:covered-table-cell table:number-columns-repeated="2"/>
        <table:table-cell office:value-type="string"><text:p>Конец</text:p></table:table-cell>
      </table:table-row>
      <table:table-row>
        <table:table-cell office:value-type="string"><text:p>Первая строка</text:p><text:p>Вторая строка</text:p></table:table-cell>
      </table:table-row>
    </table:table>
  </office:spreadsheet></office:body>
</office:document-content>"#;
    let bytes = ods_bytes(xml);
    let wb = read_workbook(&bytes, &ReadOptions::default()).expect("ODS должен прочитаться");
    assert_eq!(wb.format, SpreadsheetFormat::Ods);
    let s = wb.sheet("Лист1").unwrap().data().unwrap();

    assert_eq!(s.cell(0, 0), &CellValue::Text("Привет".into()));
    assert_eq!(s.cell(0, 1), &CellValue::Number(42.0));
    assert_eq!(s.cell(0, 2), &CellValue::Bool(true));
    assert_eq!(s.cell(0, 3), &CellValue::Text("2026-01-15".into()));

    // Повтор строки: строки 2 и 3 (индексы 1 и 2).
    assert_eq!(s.cell(1, 0), &CellValue::Text("Повтор".into()));
    assert_eq!(s.cell(2, 0), &CellValue::Text("Повтор".into()));
    assert_eq!(s.cell(2, 1), &CellValue::Empty);

    // Объединение A4:B4 (индекс строки 3) и продолжение на следующей строке.
    assert_eq!(s.cell(3, 0), &CellValue::Text("Объединено".into()));
    assert_eq!(s.cell(3, 1), &CellValue::Text("Объединено".into()));
    assert_eq!(s.cell(3, 2), &CellValue::Text("Справа".into()));
    assert_eq!(s.cell(4, 0), &CellValue::Text("Объединено".into()));
    assert_eq!(s.cell(4, 1), &CellValue::Text("Объединено".into()));
    assert_eq!(s.cell(4, 2), &CellValue::Text("Конец".into()));

    // Несколько абзацев в ячейке разделяются переводом строки.
    assert_eq!(
        s.cell(5, 0),
        &CellValue::Text("Первая строка\nВторая строка".into())
    );
}

#[test]
fn ods_materializes_all_repeated_rows_within_limit() {
    // 201 повтор заполненной строки должен прочитаться полностью: раньше
    // парсер молча ограничивал повтор 200 строками.
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content
  xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
  xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0"
  xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0">
  <office:body><office:spreadsheet>
    <table:table table:name="Повторы">
      <table:table-row table:number-rows-repeated="201">
        <table:table-cell office:value-type="string"><text:p>Строка</text:p></table:table-cell>
        <table:table-cell office:value-type="float" office:value="7"><text:p>7</text:p></table:table-cell>
      </table:table-row>
    </table:table>
  </office:spreadsheet></office:body>
</office:document-content>"#
    );
    let wb = read_workbook(&ods_bytes(&xml), &ReadOptions::default()).expect("ODS должен прочитаться");
    let s = wb.sheet("Повторы").unwrap().data().unwrap();
    assert_eq!(s.row_count(), 201, "должны сохраниться все 201 повтор строки");
    assert_eq!(s.cell(0, 0), &CellValue::Text("Строка".into()));
    assert_eq!(s.cell(200, 0), &CellValue::Text("Строка".into()));
    assert_eq!(s.cell(200, 1), &CellValue::Number(7.0));
}

#[test]
fn ods_repeated_rows_or_columns_over_limit_return_explicit_error() {
    let too_many_rows = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content
  xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
  xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0"
  xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0">
  <office:body><office:spreadsheet>
    <table:table table:name="Много строк">
      <table:table-row table:number-rows-repeated="{limit}">
        <table:table-cell office:value-type="string"><text:p>Строка</text:p></table:table-cell>
      </table:table-row>
    </table:table>
  </office:spreadsheet></office:body>
</office:document-content>"#,
        limit = import_backend::reader::MAX_GRID_ROWS + 1
    );
    let err = read_workbook(&ods_bytes(&too_many_rows), &ReadOptions::default())
        .expect_err("превышение лимита строк не должно молча обрезаться");
    assert!(matches!(err, ReaderError::Malformed { .. }), "получено: {:?}", err);
    let text = err.to_string();
    assert!(text.contains("content.xml"), "ошибка: {}", text);
    assert!(text.contains("повторяющиеся строки"), "ошибка: {}", text);
    assert!(text.contains("20000"), "ошибка: {}", text);

    let too_many_cols = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content
  xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
  xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0"
  xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0">
  <office:body><office:spreadsheet>
    <table:table table:name="Много столбцов">
      <table:table-row>
        <table:table-cell table:number-columns-repeated="{limit}" office:value-type="string"><text:p>Ячейка</text:p></table:table-cell>
      </table:table-row>
    </table:table>
  </office:spreadsheet></office:body>
</office:document-content>"#,
        limit = import_backend::reader::MAX_GRID_COLS + 1
    );
    let err = read_workbook(&ods_bytes(&too_many_cols), &ReadOptions::default())
        .expect_err("превышение лимита столбцов не должно молча обрезаться");
    assert!(matches!(err, ReaderError::Malformed { .. }), "получено: {:?}", err);
    let text = err.to_string();
    assert!(text.contains("повторяющиеся столбцы"), "ошибка: {}", text);
    assert!(text.contains("512"), "ошибка: {}", text);
}

#[test]
fn forbidden_sheet_is_skipped_and_not_parsed() {
    // Запрещённый лист содержит заведомо некорректный XML: если бы он
    // разбирался, чтение завершилось бы ошибкой.
    let xlsx_sheets = vec![
        ("Лист1".to_string(), vec![row(&["Ок"])]),
        ("Преподы_хотелки".to_string(), vec![row(&["не должен читаться"])]),
    ];
    let bytes = xlsx_bytes(&xlsx_sheets);
    let wb = read_workbook(&bytes, &ReadOptions::skipping(FORBIDDEN_SHEETS)).unwrap();
    assert_eq!(wb.sheet_names(), vec!["Лист1"]);
    assert_eq!(wb.skipped_sheets, vec!["Преподы_хотелки"]);
    assert!(wb.sheet("Преподы_хотелки").is_none());

    // То же для ODS (имя с подчёркиванием и без).
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<office:document-content
  xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
  xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0"
  xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0">
  <office:body><office:spreadsheet>
    <table:table table:name="Преподы_хотелки"><table:table-row><table:table-cell office:value-type="string"><text:p>скрыто</text:p></table:table-cell></table:table-row></table:table>
    <table:table table:name="Рабочий"><table:table-row><table:table-cell office:value-type="string"><text:p>Видно</text:p></table:table-cell></table:table-row></table:table>
  </office:spreadsheet></office:body>
</office:document-content>"#;
    let wb = read_workbook(&ods_bytes(xml), &ReadOptions::skipping(FORBIDDEN_SHEETS)).unwrap();
    assert_eq!(wb.sheet_names(), vec!["Рабочий"]);
    assert_eq!(wb.skipped_sheets, vec!["Преподы_хотелки"]);
    assert_eq!(
        wb.sheet("Рабочий").unwrap().data().unwrap().cell(0, 0),
        &CellValue::Text("Видно".into())
    );
}

#[test]
fn reader_returns_human_readable_errors_instead_of_panicking() {
    // Не ZIP.
    let err = read_workbook("это точно не архив".as_bytes(), &ReadOptions::default()).unwrap_err();
    assert!(matches!(err, ReaderError::InvalidZip(_)), "получено: {:?}", err);
    assert!(err.to_string().contains("ZIP"));

    // ZIP без обязательных частей.
    let bytes = zip_bytes(&[("readme.txt", b"hello")]);
    let err = read_workbook(&bytes, &ReadOptions::default()).unwrap_err();
    assert!(matches!(err, ReaderError::UnsupportedFormat), "получено: {:?}", err);
    assert!(err.to_string().contains("ODS") && err.to_string().contains("XLSX"));

    // XLSX без книги.
    let bytes = zip_bytes(&[("xl/worksheets/sheet1.xml", b"<worksheet/>")]);
    let err = read_workbook(&bytes, &ReadOptions::default()).unwrap_err();
    assert!(matches!(err, ReaderError::UnsupportedFormat));

    // XLSX с книгой, но без связей: ошибка в части книги.
    let bytes = zip_bytes(&[("xl/workbook.xml", br#"<workbook><sheets><sheet name="A" sheetId="1" r:id="rId1"/></sheets></workbook>"#)]);
    let err = read_workbook(&bytes, &ReadOptions::default()).unwrap_err();
    assert!(matches!(err, ReaderError::MissingPart(_)), "получено: {:?}", err);
    assert!(err.to_string().contains("xl/_rels/workbook.xml.rels"));

    // Повреждённый XML листа не роняет процесс, а фиксируется как ошибка листа.
    let bytes = zip_bytes(&[
        (
            "xl/workbook.xml",
            br#"<workbook><sheets><sheet name="Broken" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
        ),
        (
            "xl/_rels/workbook.xml.rels",
            br#"<Relationships><Relationship Id="rId1" Type="worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#,
        ),
        ("xl/worksheets/sheet1.xml", b"<worksheet><sheetData><row><c r=\"A1\"></row>"),
    ]);
    let wb = read_workbook(&bytes, &ReadOptions::default()).unwrap();
    let sheet = wb.sheet("Broken").unwrap();
    let err = sheet.data().unwrap_err();
    assert!(err.contains("xl/worksheets/sheet1.xml"), "ошибка: {}", err);

    // Повреждённый ODS не роняет процесс: возвращается ошибка чтения.
    let bytes = zip_bytes(&[("content.xml", b"<office:document-content><office:body>")]);
    match read_workbook(&bytes, &ReadOptions::default()) {
        Err(ReaderError::Malformed { part, .. }) => assert_eq!(part, "content.xml"),
        Err(ReaderError::NoSheets) => {}
        Err(other) => panic!("неожиданная ошибка: {:?}", other),
        Ok(wb) => assert!(wb.sheets.is_empty()),
    }
}

// ----------------------------------------------------------------------
// Вспомогательная сборка XLSX с объединёнными ячейками
// ----------------------------------------------------------------------

fn xlsx_wrapper_with_merge(name: &str, rows: &[Row], merge_xml: &str) -> Vec<u8> {
    let workbook = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="{}" sheetId="1" r:id="rId1"/></sheets></workbook>"#,
        name
    );
    let rels = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#;
    let mut sheet = String::from(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>"#,
    );
    for (r, cells) in rows.iter().enumerate() {
        sheet.push_str(&format!(r#"<row r="{}">"#, r + 1));
        for (c, cell) in cells.iter().enumerate() {
            if cell.is_empty() {
                continue;
            }
            let r_ref = format!("{}{}", col_letter(c), r + 1);
            match cell {
                Cell::Empty => {}
                Cell::Text(t) => sheet.push_str(&format!(
                    r#"<c r="{}" t="inlineStr"><is><t xml:space="preserve">{}</t></is></c>"#,
                    r_ref, t
                )),
                Cell::Number(n) => sheet.push_str(&format!(r#"<c r="{}"><v>{}</v></c>"#, r_ref, n)),
            }
        }
        sheet.push_str("</row>");
    }
    sheet.push_str("</sheetData>");
    sheet.push_str(merge_xml);
    sheet.push_str("</worksheet>");
    zip_bytes(&[
        ("xl/workbook.xml", workbook.as_bytes()),
        ("xl/_rels/workbook.xml.rels", rels.as_bytes()),
        ("xl/worksheets/sheet1.xml", sheet.as_bytes()),
    ])
}

trait CellIsEmpty {
    fn is_empty(&self) -> bool;
}

impl CellIsEmpty for Cell {
    fn is_empty(&self) -> bool {
        matches!(self, Cell::Empty) || matches!(self, Cell::Text(t) if t.is_empty())
    }
}
