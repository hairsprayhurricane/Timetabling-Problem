//! Чтение ODS (OpenDocument Spreadsheet): `content.xml` из ZIP-архива.
//!
//! Поддерживаются: повторяющиеся строки/столбцы, объединённые ячейки
//! (`number-columns-spanned` / `number-rows-spanned`), числовые, логические,
//! датовые и текстовые значения, несколько абзацев в ячейке, кириллица.

use super::{
    materialize_grid, open_zip, read_zip_text, CellValue, MergeRange, ReadOptions, ReaderError,
    Sheet, SheetData, Workbook, MAX_GRID_COLS, MAX_GRID_ROWS,
};
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use std::collections::BTreeMap;

pub(crate) fn read_ods(bytes: &[u8], options: &ReadOptions) -> Result<Workbook, ReaderError> {
    let mut archive = open_zip(bytes)?;
    let xml = read_zip_text(&mut archive, "content.xml")?
        .ok_or_else(|| ReaderError::MissingPart("content.xml".to_string()))?;
    let (sheets, skipped) = parse_content(&xml, options)?;
    if sheets.is_empty() && skipped.is_empty() {
        return Err(ReaderError::NoSheets);
    }
    Ok(Workbook {
        format: super::SpreadsheetFormat::Ods,
        sheets,
        skipped_sheets: skipped,
    })
}

struct TableState {
    name: String,
    rows: BTreeMap<usize, BTreeMap<usize, CellValue>>,
    merges: Vec<MergeRange>,
    next_row: usize,
    row: Option<RowState>,
}

struct RowState {
    base_row: usize,
    repeat: usize,
    col: usize,
    cells: BTreeMap<usize, CellValue>,
}

struct CellState {
    covered: bool,
    repeat: usize,
    col_start: usize,
    row_start: usize,
    value_type: String,
    value_attr: Option<String>,
    bool_attr: Option<String>,
    date_attr: Option<String>,
    string_attr: Option<String>,
    col_span: usize,
    row_span: usize,
    text: String,
    has_paragraph: bool,
    skip_depth: usize,
}

impl TableState {
    fn new(name: String) -> Self {
        TableState {
            name,
            rows: BTreeMap::new(),
            merges: Vec::new(),
            next_row: 0,
            row: None,
        }
    }

    fn finish_row(&mut self) -> Result<(), String> {
        if let Some(row) = self.row.take() {
            if !row.cells.is_empty() {
                let end = row
                    .base_row
                    .checked_add(row.repeat)
                    .ok_or_else(|| "слишком большое количество повторяющихся строк".to_string())?;
                if end > MAX_GRID_ROWS {
                    return Err(format!(
                        "повторяющиеся строки выходят за допустимый предел: {} строк (допустимо не более {})",
                        end, MAX_GRID_ROWS
                    ));
                }
                for k in 0..row.repeat {
                    self.rows.insert(row.base_row + k, row.cells.clone());
                }
            }
            self.next_row = row.base_row.saturating_add(row.repeat);
        }
        Ok(())
    }

    fn into_sheet_data(mut self) -> Result<SheetData, String> {
        self.finish_row()?;
        materialize_grid(&self.rows, &self.merges)
    }
}

fn sheet_malformed(sheet_name: &str, message: String) -> ReaderError {
    ReaderError::Malformed {
        part: format!("content.xml (лист «{}»)", sheet_name),
        message,
    }
}

fn parse_content(
    xml: &str,
    options: &ReadOptions,
) -> Result<(Vec<Sheet>, Vec<String>), ReaderError> {
    let mut reader = Reader::from_reader(xml.as_bytes());
    let mut buf = Vec::new();
    let mut table: Option<TableState> = None;
    let mut cell: Option<CellState> = None;
    let mut skipping_table = false;
    let mut skip_depth = 0usize;
    let mut nested_table_depth = 0usize;
    let mut sheets = Vec::new();
    let mut skipped = Vec::new();

    loop {
        let event = reader
            .read_event_into(&mut buf)
            .map_err(|e| ReaderError::Malformed {
                part: "content.xml".to_string(),
                message: e.to_string(),
            })?;
        match &event {
            Event::Start(e) => {
                let qname = e.name();
                let name = local_name(qname.as_ref()).to_vec();
                let name = name.as_slice();
                if name == b"table" {
                    if skipping_table {
                        skip_depth += 1;
                    } else if let Some(t) = table.as_mut() {
                        // Вложенная таблица внутри ячейки — не часть структуры листа.
                        nested_table_depth += 1;
                        let _ = t;
                    } else {
                        let table_name = attr_local(e, "name").unwrap_or_default();
                        if options.should_skip(&table_name) {
                            skipping_table = true;
                            skip_depth = 1;
                            skipped.push(table_name);
                        } else {
                            table = Some(TableState::new(table_name));
                            nested_table_depth = 0;
                        }
                    }
                } else if skipping_table {
                    // игнорируем всё содержимое пропускаемого листа
                } else if let Some(t) = table.as_mut() {
                    if nested_table_depth > 0 {
                        // внутри вложенной таблицы ничего не разбираем
                    } else if let Some(c) = cell.as_mut() {
                        handle_cell_start(c, name, e);
                    } else {
                        match name {
                            b"table-row" => {
                                if let Err(message) = t.finish_row() {
                                    return Err(sheet_malformed(&t.name, message));
                                }
                                let repeat = repeat_attr(e, "number-rows-repeated");
                                let base_row = t.next_row;
                                t.next_row = t.next_row.saturating_add(repeat);
                                t.row = Some(RowState {
                                    base_row,
                                    repeat,
                                    col: 0,
                                    cells: BTreeMap::new(),
                                });
                            }
                            b"table-cell" | b"covered-table-cell" => {
                                let (cs, _covered) = cell_from_attrs(e, name == b"covered-table-cell");
                                if let Some(row) = t.row.as_ref() {
                                    let col = row.col;
                                    let base_row = row.base_row;
                                    cell = Some(CellState { col_start: col, row_start: base_row, ..cs });
                                } else {
                                    // Ячейка вне строки — игнорируем.
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            Event::Empty(e) => {
                let qname = e.name();
                let name = local_name(qname.as_ref()).to_vec();
                let name = name.as_slice();
                if skipping_table {
                    // одиночные теги не влияют на глубину
                } else if let Some(t) = table.as_mut() {
                    if nested_table_depth > 0 {
                        // игнорируем
                    } else if let Some(c) = cell.as_mut() {
                        handle_cell_empty(c, name, e);
                    } else {
                        match name {
                            b"table-row" => {
                                let repeat = repeat_attr(e, "number-rows-repeated");
                                t.next_row = t.next_row.saturating_add(repeat);
                            }
                            b"table-cell" | b"covered-table-cell" => {
                                let (cs, covered) =
                                    cell_from_attrs(e, name == b"covered-table-cell");
                                let col = t.row.as_ref().map(|row| row.col).unwrap_or(0);
                                let base_row = t.row.as_ref().map(|row| row.base_row).unwrap_or(0);
                                if t.row.is_some() {
                                    let cs = CellState {
                                        col_start: col,
                                        row_start: base_row,
                                        ..cs
                                    };
                                    if let Err(message) = finish_cell_into_row(t, cs, covered) {
                                        return Err(sheet_malformed(&t.name, message));
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            Event::End(e) => {
                let qname = e.name();
                let name = local_name(qname.as_ref()).to_vec();
                let name = name.as_slice();
                if name == b"table" {
                    if skipping_table {
                        skip_depth = skip_depth.saturating_sub(1);
                        if skip_depth == 0 {
                            skipping_table = false;
                        }
                    } else if nested_table_depth > 0 {
                        nested_table_depth -= 1;
                    } else if let Some(t) = table.as_mut() {
                        let sheet_name = t.name.clone();
                        let t = table.take().unwrap();
                        let data = t.into_sheet_data().map_err(|message| sheet_malformed(&sheet_name, message))?;
                        sheets.push(Sheet {
                            name: sheet_name,
                            data: Ok(data),
                        });
                    }
                } else if skipping_table || nested_table_depth > 0 || table.is_none() {
                    // ничего
                } else if let Some(c) = cell.as_mut() {
                    if name == b"table-cell" || name == b"covered-table-cell" {
                        let c = cell.take().unwrap();
                        if let Some(t) = table.as_mut() {
                            if let Err(message) = finish_cell_into_row(t, c, false) {
                                return Err(sheet_malformed(&t.name, message));
                            }
                        }
                    } else {
                        handle_cell_end(c, name);
                    }
                } else if name == b"table-row" {
                    if let Some(t) = table.as_mut() {
                        if let Err(message) = t.finish_row() {
                            return Err(sheet_malformed(&t.name, message));
                        }
                    }
                }
            }
            Event::Text(e) => {
                if let Some(c) = cell.as_mut() {
                    if c.skip_depth == 0 {
                        c.text.push_str(&decode_text(&e));
                    }
                }
            }
            Event::CData(e) => {
                if let Some(c) = cell.as_mut() {
                    if c.skip_depth == 0 {
                        c.text.push_str(&String::from_utf8_lossy(e.as_ref()));
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok((sheets, skipped))
}

fn finish_cell_into_row(t: &mut TableState, c: CellState, force_covered: bool) -> Result<(), String> {
    let covered = c.covered || force_covered;
    let value = if covered {
        CellValue::Empty
    } else {
        cell_value_from_state(&c)
    };
    let repeat = c.repeat.max(1);
    let merge = if c.col_span > 1 || c.row_span > 1 {
        Some(MergeRange {
            start_row: c.row_start,
            start_col: c.col_start,
            end_row: c.row_start.saturating_add(c.row_span.saturating_sub(1)),
            end_col: c.col_start.saturating_add(c.col_span.saturating_sub(1)),
        })
    } else {
        None
    };
    if let Some(row) = t.row.as_mut() {
        if !value.is_empty() {
            let end_col = c.col_start.saturating_add(repeat);
            if end_col > MAX_GRID_COLS {
                return Err(format!(
                    "повторяющиеся столбцы выходят за допустимый предел: столбец {} (допустимо не более {})",
                    end_col, MAX_GRID_COLS
                ));
            }
            for k in 0..repeat {
                row.cells.insert(c.col_start + k, value.clone());
            }
        }
        row.col = row.col.saturating_add(repeat.max(1));
    }
    if let Some(m) = merge {
        t.merges.push(m);
    }
    Ok(())
}

fn cell_value_from_state(c: &CellState) -> CellValue {
    let vt = c.value_type.as_str();
    match vt {
        "float" | "percentage" | "currency" => {
            if let Some(v) = c.value_attr.as_deref().and_then(|s| s.trim().parse::<f64>().ok()) {
                CellValue::Number(v)
            } else if !c.text.is_empty() {
                CellValue::Text(c.text.clone())
            } else {
                CellValue::Empty
            }
        }
        "boolean" => match c.bool_attr.as_deref().map(|s| s.trim().to_ascii_lowercase()) {
            Some(v) if v == "true" || v == "1" => CellValue::Bool(true),
            Some(v) if v == "false" || v == "0" => CellValue::Bool(false),
            _ => CellValue::Empty,
        },
        "date" => {
            if let Some(d) = c.date_attr.as_deref().filter(|s| !s.trim().is_empty()) {
                CellValue::Text(d.to_string())
            } else if !c.text.is_empty() {
                CellValue::Text(c.text.clone())
            } else {
                CellValue::Empty
            }
        }
        "string" => {
            if !c.text.is_empty() {
                CellValue::Text(c.text.clone())
            } else if let Some(s) = c.string_attr.as_deref().filter(|s| !s.is_empty()) {
                CellValue::Text(s.to_string())
            } else {
                CellValue::Empty
            }
        }
        _ => {
            if !c.text.is_empty() {
                CellValue::Text(c.text.clone())
            } else if let Some(s) = c.string_attr.as_deref().filter(|s| !s.is_empty()) {
                CellValue::Text(s.to_string())
            } else {
                CellValue::Empty
            }
        }
    }
}

fn cell_from_attrs(e: &BytesStart, covered: bool) -> (CellState, bool) {
    let repeat = repeat_attr(e, "number-columns-repeated");
    let col_span = attr_local(e, "number-columns-spanned")
        .and_then(|s| s.trim().parse::<usize>().ok())
        .unwrap_or(1)
        .max(1);
    let row_span = attr_local(e, "number-rows-spanned")
        .and_then(|s| s.trim().parse::<usize>().ok())
        .unwrap_or(1)
        .max(1);
    let state = CellState {
        covered,
        repeat,
        col_start: 0,
        row_start: 0,
        value_type: attr_local(e, "value-type").unwrap_or_default(),
        value_attr: attr_local(e, "value"),
        bool_attr: attr_local(e, "boolean-value"),
        date_attr: attr_local(e, "date-value"),
        string_attr: attr_local(e, "string-value"),
        col_span: if covered { 1 } else { col_span },
        row_span: if covered { 1 } else { row_span },
        text: String::new(),
        has_paragraph: false,
        skip_depth: 0,
    };
    (state, covered)
}

fn handle_cell_start(c: &mut CellState, name: &[u8], e: &BytesStart) {
    if name == b"annotation" {
        c.skip_depth += 1;
        return;
    }
    if c.skip_depth > 0 {
        return;
    }
    match name {
        b"p" => {
            if c.has_paragraph {
                c.text.push('\n');
            }
            c.has_paragraph = true;
        }
        b"s" => {
            let n = attr_local(e, "c")
                .and_then(|s| s.trim().parse::<usize>().ok())
                .unwrap_or(1)
                .clamp(1, 64);
            for _ in 0..n {
                c.text.push(' ');
            }
        }
        b"tab" => c.text.push('\t'),
        b"line-break" => c.text.push('\n'),
        _ => {}
    }
}

fn handle_cell_empty(c: &mut CellState, name: &[u8], e: &BytesStart) {
    if c.skip_depth > 0 {
        return;
    }
    match name {
        b"p" => {
            if c.has_paragraph {
                c.text.push('\n');
            }
            c.has_paragraph = true;
        }
        b"s" => {
            let n = attr_local(e, "c")
                .and_then(|s| s.trim().parse::<usize>().ok())
                .unwrap_or(1)
                .clamp(1, 64);
            for _ in 0..n {
                c.text.push(' ');
            }
        }
        b"tab" => c.text.push('\t'),
        b"line-break" => c.text.push('\n'),
        _ => {}
    }
}

fn handle_cell_end(c: &mut CellState, name: &[u8]) {
    if name == b"annotation" {
        c.skip_depth = c.skip_depth.saturating_sub(1);
    }
}

fn repeat_attr(e: &BytesStart, name: &str) -> usize {
    attr_local(e, name)
        .and_then(|s| s.trim().parse::<usize>().ok())
        .unwrap_or(1)
        .max(1)
}

fn local_name(name: &[u8]) -> &[u8] {
    match name.iter().rposition(|b| *b == b':') {
        Some(pos) => &name[pos + 1..],
        None => name,
    }
}

fn attr_local(e: &BytesStart, local: &str) -> Option<String> {
    let needle = local.as_bytes();
    e.attributes().flatten().find_map(|a| {
        if local_name(a.key.as_ref()) == needle {
            Some(
                a.unescape_value()
                    .map(|v| v.into_owned())
                    .unwrap_or_else(|_| String::from_utf8_lossy(&a.value).into_owned()),
            )
        } else {
            None
        }
    })
}

fn decode_text(e: &quick_xml::events::BytesText) -> String {
    match e.unescape() {
        Ok(c) => c.into_owned(),
        Err(_) => String::from_utf8_lossy(e.as_ref()).into_owned(),
    }
}
