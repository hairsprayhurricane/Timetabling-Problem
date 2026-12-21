//! Чтение XLSX (Office Open XML) без внешних тяжёлых зависимостей.

use super::{
    materialize_grid, open_zip, read_zip_entry, read_zip_text, CellValue, MergeRange, ReadOptions,
    ReaderError, Sheet, SheetData, Workbook,
};
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;
use std::collections::{BTreeMap, HashMap};

pub(crate) fn read_xlsx(bytes: &[u8], options: &ReadOptions) -> Result<Workbook, ReaderError> {
    let mut archive = open_zip(bytes)?;

    let workbook_xml = read_zip_text(&mut archive, "xl/workbook.xml")?
        .ok_or_else(|| ReaderError::MissingPart("xl/workbook.xml".to_string()))?;
    let rels_xml = read_zip_text(&mut archive, "xl/_rels/workbook.xml.rels")?
        .ok_or_else(|| ReaderError::MissingPart("xl/_rels/workbook.xml.rels".to_string()))?;
    let shared_xml = read_zip_text(&mut archive, "xl/sharedStrings.xml")?;

    let sheet_descriptors = parse_workbook_sheets(&workbook_xml)?;
    if sheet_descriptors.is_empty() {
        return Err(ReaderError::NoSheets);
    }
    let rels = parse_relationships(&rels_xml)?;
    let shared = match shared_xml {
        Some(xml) => parse_shared_strings(&xml)?,
        None => Vec::new(),
    };

    let mut sheets = Vec::new();
    let mut skipped = Vec::new();
    for (name, rid) in sheet_descriptors {
        if options.should_skip(&name) {
            // Содержимое листа не читается и не разбирается вовсе.
            skipped.push(name);
            continue;
        }
        let target = match rels.get(&rid) {
            Some(t) => t.clone(),
            None => {
                sheets.push(Sheet {
                    name,
                    data: Err(format!(
                        "в книге не найдена связь для листа (r:id = «{}»)",
                        rid
                    )),
                });
                continue;
            }
        };
        let data = match read_zip_entry(&mut archive, &target)? {
            Some(xml) => parse_sheet(&xml, &shared, &target).map_err(|e| e.to_string()),
            None => Err(format!("в архиве отсутствует файл листа «{}»", target)),
        };
        sheets.push(Sheet { name, data });
    }

    Ok(Workbook {
        format: super::SpreadsheetFormat::Xlsx,
        sheets,
        skipped_sheets: skipped,
    })
}

fn parse_workbook_sheets(xml: &str) -> Result<Vec<(String, String)>, ReaderError> {
    let mut reader = Reader::from_reader(xml.as_bytes());
    let mut buf = Vec::new();
    let mut sheets = Vec::new();
    loop {
        let event = reader.read_event_into(&mut buf).map_err(|e| ReaderError::Malformed {
            part: "xl/workbook.xml".to_string(),
            message: e.to_string(),
        })?;
        match &event {
            Event::Start(e) | Event::Empty(e) if local_name(e.name().as_ref()) == b"sheet" => {
                let name = attr_local(e, "name").unwrap_or_default();
                let rid = attr_local(e, "id")
                    .or_else(|| attr_exact(e, b"r:id"))
                    .unwrap_or_default();
                if !name.is_empty() {
                    sheets.push((name, rid));
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(sheets)
}

fn parse_relationships(xml: &str) -> Result<HashMap<String, String>, ReaderError> {
    let mut reader = Reader::from_reader(xml.as_bytes());
    let mut buf = Vec::new();
    let mut map = HashMap::new();
    loop {
        let event = reader.read_event_into(&mut buf).map_err(|e| ReaderError::Malformed {
            part: "xl/_rels/workbook.xml.rels".to_string(),
            message: e.to_string(),
        })?;
        match &event {
            Event::Start(e) | Event::Empty(e)
                if local_name(e.name().as_ref()) == b"Relationship" =>
            {
                let id = attr_local(e, "Id").unwrap_or_default();
                let target = attr_local(e, "Target").unwrap_or_default();
                if !id.is_empty() && !target.is_empty() {
                    map.insert(id, normalize_target(&target));
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(map)
}

fn normalize_target(target: &str) -> String {
    let t = target.replace('\\', "/");
    if let Some(stripped) = t.strip_prefix('/') {
        stripped.to_string()
    } else if t.starts_with("xl/") {
        t
    } else {
        format!("xl/{}", t)
    }
}

fn parse_shared_strings(xml: &str) -> Result<Vec<String>, ReaderError> {
    let mut reader = Reader::from_reader(xml.as_bytes());
    let mut buf = Vec::new();
    let mut strings = Vec::new();
    let mut current = String::new();
    let mut in_si = false;
    let mut in_t = false;
    let mut skip_depth = 0usize;
    loop {
        let event = reader.read_event_into(&mut buf).map_err(|e| ReaderError::Malformed {
            part: "xl/sharedStrings.xml".to_string(),
            message: e.to_string(),
        })?;
        match &event {
            Event::Start(e) => match local_name(e.name().as_ref()) {
                b"si" => {
                    current.clear();
                    in_si = true;
                    skip_depth = 0;
                }
                b"rPh" | b"phoneticPr" => skip_depth += 1,
                b"t" if in_si && skip_depth == 0 => in_t = true,
                _ => {}
            },
            Event::Empty(e) => {
                if local_name(e.name().as_ref()) == b"si" {
                    strings.push(String::new());
                }
            }
            Event::Text(e) if in_t => current.push_str(&decode_text(&e)),
            Event::CData(e) if in_t => {
                current.push_str(&String::from_utf8_lossy(e.as_ref()));
            }
            Event::End(e) => match local_name(e.name().as_ref()) {
                b"t" => in_t = false,
                b"rPh" | b"phoneticPr" => skip_depth = skip_depth.saturating_sub(1),
                b"si" => {
                    in_si = false;
                    in_t = false;
                    strings.push(std::mem::take(&mut current));
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }
    Ok(strings)
}

#[derive(Debug)]
struct CellBuilder {
    row: usize,
    col: usize,
    ty: String,
    value: String,
    inline: String,
    in_v: bool,
    in_is: bool,
    in_t: bool,
}

fn parse_sheet(xml: &[u8], shared: &[String], part: &str) -> Result<SheetData, ReaderError> {
    let malformed = |e: quick_xml::Error| ReaderError::Malformed {
        part: part.to_string(),
        message: e.to_string(),
    };
    let mut reader = Reader::from_reader(xml);
    let mut buf = Vec::new();
    let mut cells: BTreeMap<usize, BTreeMap<usize, CellValue>> = BTreeMap::new();
    let mut merges: Vec<MergeRange> = Vec::new();
    let mut current: Option<CellBuilder> = None;
    let mut next_row: usize = 0;
    let mut current_row: usize = 0;
    let mut next_col: usize = 0;

    loop {
        let event = reader.read_event_into(&mut buf).map_err(malformed)?;
        match &event {
            Event::Start(e) if local_name(e.name().as_ref()) == b"row" => {
                if let Some(r) = attr_local(e, "r").and_then(|v| v.trim().parse::<usize>().ok()) {
                    current_row = r.saturating_sub(1);
                } else {
                    current_row = next_row;
                }
                next_row = current_row + 1;
                next_col = 0;
            }
            Event::End(e) if local_name(e.name().as_ref()) == b"row" => {}
            Event::Start(e) if local_name(e.name().as_ref()) == b"c" => {
                let (row, col) = match attr_local(e, "r").and_then(|r| parse_cell_ref(&r)) {
                    Some((r, c)) => (r, c),
                    None => (current_row, next_col),
                };
                next_col = col + 1;
                current = Some(CellBuilder {
                    row,
                    col,
                    ty: attr_local(e, "t").unwrap_or_default(),
                    value: String::new(),
                    inline: String::new(),
                    in_v: false,
                    in_is: false,
                    in_t: false,
                });
            }
            Event::Empty(e) if local_name(e.name().as_ref()) == b"c" => {
                // Пустая ячейка (обычно только стиль) — пропускаем.
                if let Some((_, c)) = attr_local(e, "r").and_then(|r| parse_cell_ref(&r)) {
                    next_col = c + 1;
                }
            }
            Event::Start(e) if local_name(e.name().as_ref()) == b"v" => {
                if let Some(cell) = current.as_mut() {
                    cell.in_v = true;
                }
            }
            Event::End(e) if local_name(e.name().as_ref()) == b"v" => {
                if let Some(cell) = current.as_mut() {
                    cell.in_v = false;
                }
            }
            Event::Start(e) if local_name(e.name().as_ref()) == b"is" => {
                if let Some(cell) = current.as_mut() {
                    cell.in_is = true;
                }
            }
            Event::End(e) if local_name(e.name().as_ref()) == b"is" => {
                if let Some(cell) = current.as_mut() {
                    cell.in_is = false;
                }
            }
            Event::Start(e) if local_name(e.name().as_ref()) == b"t" => {
                if let Some(cell) = current.as_mut() {
                    if cell.in_is {
                        cell.in_t = true;
                    }
                }
            }
            Event::End(e) if local_name(e.name().as_ref()) == b"t" => {
                if let Some(cell) = current.as_mut() {
                    cell.in_t = false;
                }
            }
            Event::Text(e) => {
                if let Some(cell) = current.as_mut() {
                    let text = decode_text(&e);
                    if cell.in_v {
                        cell.value.push_str(&text);
                    } else if cell.in_is && cell.in_t {
                        cell.inline.push_str(&text);
                    }
                }
            }
            Event::CData(e) => {
                if let Some(cell) = current.as_mut() {
                    let text = String::from_utf8_lossy(e.as_ref()).into_owned();
                    if cell.in_v {
                        cell.value.push_str(&text);
                    } else if cell.in_is && cell.in_t {
                        cell.inline.push_str(&text);
                    }
                }
            }
            Event::End(e) if local_name(e.name().as_ref()) == b"c" => {
                if let Some(cell) = current.take() {
                    let (row, col) = (cell.row, cell.col);
                    let value = finalize_cell(cell, shared).map_err(|msg| ReaderError::Malformed {
                        part: part.to_string(),
                        message: msg,
                    })?;
                    if let Some(v) = value {
                        cells.entry(row).or_default().insert(col, v);
                    }
                }
            }
            Event::Start(e) | Event::Empty(e)
                if local_name(e.name().as_ref()) == b"mergeCell" =>
            {
                if let Some(range) = attr_local(e, "ref").and_then(|r| parse_range(&r)) {
                    merges.push(range);
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    materialize_grid(&cells, &merges).map_err(|msg| ReaderError::Malformed {
        part: part.to_string(),
        message: msg,
    })
}

/// Преобразование собранной ячейки XLSX в [`CellValue`].
/// Возвращает `Ok(None)` для пустой ячейки.
fn finalize_cell(cell: CellBuilder, shared: &[String]) -> Result<Option<CellValue>, String> {
    let ty = cell.ty.as_str();
    let value = match ty {
        "s" => {
            let idx: usize = cell
                .value
                .trim()
                .parse()
                .map_err(|_| format!("некорректный индекс общей строки «{}»", cell.value))?;
            let s = shared
                .get(idx)
                .ok_or_else(|| format!("ссылка на общую строку {} вне диапазона", idx))?;
            if s.is_empty() {
                CellValue::Empty
            } else {
                CellValue::Text(s.clone())
            }
        }
        "inlineStr" => {
            if cell.inline.is_empty() {
                CellValue::Empty
            } else {
                CellValue::Text(cell.inline)
            }
        }
        "str" | "e" | "d" => {
            if cell.value.is_empty() {
                CellValue::Empty
            } else {
                CellValue::Text(cell.value)
            }
        }
        "b" => match cell.value.trim() {
            "" => CellValue::Empty,
            v => CellValue::Bool(v == "1" || v.eq_ignore_ascii_case("true")),
        },
        _ => {
            let trimmed = cell.value.trim();
            if trimmed.is_empty() {
                CellValue::Empty
            } else if let Ok(n) = trimmed.parse::<f64>() {
                CellValue::Number(n)
            } else {
                CellValue::Text(cell.value)
            }
        }
    };
    if value.is_empty() {
        Ok(None)
    } else {
        Ok(Some(value))
    }
}

/// Разбор ссылки на ячейку вида `BC12` → (строка 0-based, столбец 0-based).
pub(crate) fn parse_cell_ref(reference: &str) -> Option<(usize, usize)> {
    let mut col = 0usize;
    let mut row = 0usize;
    let mut seen_digit = false;
    let mut seen_letter = false;
    for ch in reference.trim().chars() {
        if ch.is_ascii_alphabetic() {
            if seen_digit {
                return None;
            }
            seen_letter = true;
            col = col
                .checked_mul(26)?
                .checked_add((ch.to_ascii_uppercase() as u8 - b'A' + 1) as usize)?;
        } else if ch.is_ascii_digit() {
            seen_digit = true;
            row = row.checked_mul(10)?.checked_add((ch as u8 - b'0') as usize)?;
        } else if ch == '$' {
            continue;
        } else {
            return None;
        }
    }
    if !seen_letter || !seen_digit || row == 0 || col == 0 {
        return None;
    }
    Some((row - 1, col - 1))
}

/// Разбор диапазона `A4:B5` → [`MergeRange`] (0-based, включительно).
pub(crate) fn parse_range(range: &str) -> Option<MergeRange> {
    let (a, b) = range.split_once(':')?;
    let (r1, c1) = parse_cell_ref(a)?;
    let (r2, c2) = parse_cell_ref(b)?;
    Some(MergeRange {
        start_row: r1.min(r2),
        start_col: c1.min(c2),
        end_row: r1.max(r2),
        end_col: c1.max(c2),
    })
}

fn local_name(name: &[u8]) -> &[u8] {
    match name.iter().rposition(|b| *b == b':') {
        Some(pos) => &name[pos + 1..],
        None => name,
    }
}

fn attr_exact(e: &BytesStart, key: &[u8]) -> Option<String> {
    e.attributes().flatten().find_map(|a| {
        if a.key.as_ref() == key {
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

/// Поиск атрибута по локальному имени (без namespace-префикса).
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
