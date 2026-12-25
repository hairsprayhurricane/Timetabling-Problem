//! Вспомогательные функции для чтения значений из сетки листа.

use crate::normalize::{clean_text, header_key, parse_number};
use crate::reader::{CellValue, SheetData};

/// Количество первых строк листа, среди которых ищутся заголовки столбцов.
pub const HEADER_SCAN_ROWS: usize = 15;

/// Текст ячейки, схлопнутый по пробелам (переводы строк заменяются пробелом).
pub fn clean_cell(sheet: &SheetData, row: usize, col: usize) -> String {
    clean_text(&sheet.cell(row, col).as_text())
}

/// Сырое текстовое значение ячейки с обрезанными краями (без схлопывания
/// внутренних переводов строк — для сохранения оригинальных значений).
pub fn raw_cell(sheet: &SheetData, row: usize, col: usize) -> String {
    sheet.cell(row, col).as_text().trim().to_string()
}

/// Числовое значение ячейки (число либо текст, разбираемый как число).
pub fn number_cell(sheet: &SheetData, row: usize, col: usize) -> Option<f64> {
    match sheet.cell(row, col) {
        CellValue::Number(n) if n.is_finite() => Some(*n),
        CellValue::Text(t) => parse_number(t),
        _ => None,
    }
}

/// Буквенное обозначение столбца Excel (0 → A, 26 → AA).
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

/// Первая ячейка среди первых `HEADER_SCAN_ROWS` строк (обход по строкам,
/// затем по столбцам), нормализованный текст которой равен `normalized_label`.
pub fn find_label(sheet: &SheetData, normalized_label: &str) -> Option<(usize, usize)> {
    let rows = sheet.rows.len().min(HEADER_SCAN_ROWS);
    for row in 0..rows {
        for (col, value) in sheet.rows[row].iter().enumerate() {
            if value.is_empty() {
                continue;
            }
            if header_key(&value.as_text()) == normalized_label {
                return Some((row, col));
            }
        }
    }
    None
}

/// Первая ячейка среди первых `HEADER_SCAN_ROWS` строк, удовлетворяющая
/// предикату по нормализованному тексту заголовка.
pub fn find_label_where<F>(sheet: &SheetData, mut pred: F) -> Option<(usize, usize)>
where
    F: FnMut(&str) -> bool,
{
    let rows = sheet.rows.len().min(HEADER_SCAN_ROWS);
    for row in 0..rows {
        for (col, value) in sheet.rows[row].iter().enumerate() {
            if value.is_empty() {
                continue;
            }
            let text = header_key(&value.as_text());
            if !text.is_empty() && pred(&text) {
                return Some((row, col));
            }
        }
    }
    None
}

/// Все столбцы (по возрастанию номера), в заголовках которых встречается
/// ячейка, удовлетворяющая предикату. Для каждого столбца возвращается
/// первая подходящая строка заголовка.
pub fn find_columns_where<F>(sheet: &SheetData, mut pred: F) -> Vec<(usize, usize)>
where
    F: FnMut(&str) -> bool,
{
    let rows = sheet.rows.len().min(HEADER_SCAN_ROWS);
    let mut max_col = 0usize;
    for r in 0..rows {
        max_col = max_col.max(sheet.rows[r].len());
    }
    let mut result = Vec::new();
    for col in 0..max_col {
        for row in 0..rows {
            let value = sheet.cell(row, col);
            if value.is_empty() {
                continue;
            }
            if pred(&header_key(&value.as_text())) {
                result.push((row, col));
                break;
            }
        }
    }
    result
}

/// Первая непустая строка после `header_row` в столбце `col` (0-based).
/// Используется только для диагностических сообщений, не для логики.
#[allow(dead_code)]
pub fn first_data_row(sheet: &SheetData, header_row: usize, cols: &[usize]) -> Option<usize> {
    for row in (header_row + 1)..sheet.rows.len() {
        if cols
            .iter()
            .any(|&c| !sheet.cell(row, c).is_empty())
        {
            return Some(row);
        }
    }
    None
}
