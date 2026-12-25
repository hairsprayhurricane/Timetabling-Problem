//! Модуль чтения электронных таблиц (ODS и XLSX) на чистом Rust.
//!
//! Формат определяется по содержимому ZIP-архива, а не по расширению файла:
//! реальные файлы проекта, заявленные как ODS, на самом деле являются XLSX,
//! поэтому оба формата поддержаны полноценно.
//!
//! Особенности:
//! * объединённые ячейки: значение ведущей ячейки распространяется на весь
//!   диапазон объединения (важно для заголовков исходных таблиц);
//! * пустые строки и ячейки сохраняют позиции (номера строк не сдвигаются);
//! * `table:number-rows-repeated` / `number-columns-repeated` в ODS
//!   обрабатываются без раздувания памяти;
//! * листы из `ReadOptions::skip_sheets` не разбираются вовсе (лист
//!   `Преподы_хотелки` не читается даже на уровне XML);
//! * ошибки структуры возвращаются как человекочитаемые значения, без паник.

pub mod ods;
pub mod xlsx;

use std::collections::BTreeMap;
use std::io::{Cursor, Read};

/// Максимальное количество строк/столбцов, которое мы готовы материализовать
/// в сетку одного листа (защита от случайных огромных диапазонов).
pub const MAX_GRID_ROWS: usize = 20_000;
pub const MAX_GRID_COLS: usize = 512;
const MAX_ZIP_ENTRY_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum ReaderError {
    #[error("файл не является ZIP-архивом или повреждён: {0}")]
    InvalidZip(String),
    #[error("неподдерживаемый формат файла: ожидается ODS (content.xml) или XLSX (xl/workbook.xml)")]
    UnsupportedFormat,
    #[error("в архиве отсутствует обязательная часть «{0}»")]
    MissingPart(String),
    #[error("ошибка разбора XML в части «{part}»: {message}")]
    Malformed { part: String, message: String },
    #[error("книга не содержит ни одного листа")]
    NoSheets,
}

/// Значение ячейки. Числа хранятся как `f64`, текст — без обрезки пробелов.
#[derive(Debug, Clone, PartialEq)]
pub enum CellValue {
    Empty,
    Text(String),
    Number(f64),
    Bool(bool),
}

impl CellValue {
    pub fn is_empty(&self) -> bool {
        match self {
            CellValue::Empty => true,
            CellValue::Text(t) => t.is_empty(),
            _ => false,
        }
    }

    /// Текстовое представление значения (числа-целые выводятся без `.0`).
    pub fn as_text(&self) -> String {
        match self {
            CellValue::Empty => String::new(),
            CellValue::Text(t) => t.clone(),
            CellValue::Number(n) => {
                if n.is_finite() && n.fract() == 0.0 && n.abs() < 1e15 {
                    format!("{}", *n as i64)
                } else {
                    format!("{}", n)
                }
            }
            CellValue::Bool(b) => {
                if *b {
                    "да".to_string()
                } else {
                    "нет".to_string()
                }
            }
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            CellValue::Number(n) => Some(*n),
            _ => None,
        }
    }
}

/// Диапазон объединённых ячеек (индексы строк/столбцов с нуля, включительно).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MergeRange {
    pub start_row: usize,
    pub start_col: usize,
    pub end_row: usize,
    pub end_col: usize,
}

/// Прочитанные данные листа.
#[derive(Debug, Clone, PartialEq)]
pub struct SheetData {
    /// Строки с 0-й (соответствует строке 1 исходного файла).
    pub rows: Vec<Vec<CellValue>>,
    pub merges: Vec<MergeRange>,
}

impl SheetData {
    pub fn new(rows: Vec<Vec<CellValue>>, merges: Vec<MergeRange>) -> Self {
        SheetData { rows, merges }
    }

    /// Значение ячейки по 0-based индексам; выход за границы — `Empty`.
    pub fn cell(&self, row: usize, col: usize) -> &CellValue {
        static EMPTY: CellValue = CellValue::Empty;
        self.rows
            .get(row)
            .and_then(|r| r.get(col))
            .unwrap_or(&EMPTY)
    }

    /// Количество строк в сетке (не обязательно равно последней непустой строке).
    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.iter().all(|r| r.iter().all(|c| c.is_empty()))
    }
}

/// Лист книги: имя известно всегда, данные могли не прочитаться.
#[derive(Debug, Clone)]
pub struct Sheet {
    pub name: String,
    pub data: Result<SheetData, String>,
}

impl Sheet {
    pub fn data(&self) -> Result<&SheetData, &str> {
        self.data.as_ref().map_err(|e| e.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpreadsheetFormat {
    Ods,
    Xlsx,
}

impl SpreadsheetFormat {
    pub fn as_str(&self) -> &'static str {
        match self {
            SpreadsheetFormat::Ods => "ods",
            SpreadsheetFormat::Xlsx => "xlsx",
        }
    }
}

/// Книга: все листы в порядке исходного файла.
#[derive(Debug, Clone)]
pub struct Workbook {
    pub format: SpreadsheetFormat,
    pub sheets: Vec<Sheet>,
    /// Имена листов, которые были исключены из чтения (например, запрещённые).
    pub skipped_sheets: Vec<String>,
}

impl Workbook {
    /// Поиск листа по имени без учёта регистра, `_`/пробелов и лишних пробелов.
    pub fn sheet(&self, name: &str) -> Option<&Sheet> {
        let key = normalize_sheet_name(name);
        self.sheets
            .iter()
            .find(|s| normalize_sheet_name(&s.name) == key)
    }

    pub fn has_sheet(&self, name: &str) -> bool {
        self.sheet(name).is_some()
    }

    /// Имена всех прочитанных листов.
    pub fn sheet_names(&self) -> Vec<String> {
        self.sheets.iter().map(|s| s.name.clone()).collect()
    }
}

/// Нормализация имени листа для сравнения: регистр, `_` → пробел, пробелы.
pub fn normalize_sheet_name(name: &str) -> String {
    let replaced = name.replace('_', " ").replace('\u{a0}', " ");
    replaced
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .replace('ё', "е")
}

/// Настройки чтения книги.
#[derive(Debug, Clone, Default)]
pub struct ReadOptions {
    /// Листы, которые не нужно разбирать (сравнение по нормализованному имени).
    pub skip_sheets: Vec<String>,
}

impl ReadOptions {
    /// Настройки с пропуском указанных листов.
    pub fn skipping(sheets: &[&str]) -> Self {
        ReadOptions {
            skip_sheets: sheets.iter().map(|s| normalize_sheet_name(s)).collect(),
        }
    }

    pub fn should_skip(&self, sheet_name: &str) -> bool {
        let key = normalize_sheet_name(sheet_name);
        self.skip_sheets.iter().any(|s| s == &key)
    }
}

/// Читает книгу из байтов, автоматически определяя формат ODS/XLSX.
pub fn read_workbook(bytes: &[u8], options: &ReadOptions) -> Result<Workbook, ReaderError> {
    let format = detect_format(bytes)?;
    match format {
        SpreadsheetFormat::Ods => ods::read_ods(bytes, options),
        SpreadsheetFormat::Xlsx => xlsx::read_xlsx(bytes, options),
    }
}

/// Определение формата по содержимому ZIP-архива.
pub fn detect_format(bytes: &[u8]) -> Result<SpreadsheetFormat, ReaderError> {
    let archive = open_zip(bytes)?;
    let names: Vec<String> = archive.file_names().map(|s| s.to_string()).collect();
    let has = |n: &str| names.iter().any(|x| x == n);
    if has("xl/workbook.xml") {
        return Ok(SpreadsheetFormat::Xlsx);
    }
    if has("content.xml") {
        return Ok(SpreadsheetFormat::Ods);
    }
    Err(ReaderError::UnsupportedFormat)
}

pub(crate) fn open_zip(bytes: &[u8]) -> Result<zip::ZipArchive<Cursor<&[u8]>>, ReaderError> {
    zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| ReaderError::InvalidZip(e.to_string()))
}

/// Чтение файла из ZIP-архива в память (с ограничением размера).
pub(crate) fn read_zip_entry(
    archive: &mut zip::ZipArchive<Cursor<&[u8]>>,
    name: &str,
) -> Result<Option<Vec<u8>>, ReaderError> {
    let mut file = match archive.by_name(name) {
        Ok(f) => f,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(ReaderError::InvalidZip(e.to_string())),
    };
    let mut buf = Vec::new();
    file.by_ref()
        .take(MAX_ZIP_ENTRY_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| ReaderError::InvalidZip(e.to_string()))?;
    if buf.len() as u64 > MAX_ZIP_ENTRY_BYTES {
        return Err(ReaderError::Malformed {
            part: name.to_string(),
            message: "часть архива превышает допустимый размер".to_string(),
        });
    }
    Ok(Some(buf))
}

pub(crate) fn read_zip_text(
    archive: &mut zip::ZipArchive<Cursor<&[u8]>>,
    name: &str,
) -> Result<Option<String>, ReaderError> {
    Ok(read_zip_entry(archive, name)?.map(|b| String::from_utf8_lossy(&b).into_owned()))
}

/// Сборка прямоугольной сетки из разреженных непустых ячеек и применение
/// объединений. Возвращает ошибку, если непустые данные лежат слишком далеко.
pub(crate) fn materialize_grid(
    cells: &BTreeMap<usize, BTreeMap<usize, CellValue>>,
    merges: &[MergeRange],
) -> Result<SheetData, String> {
    let mut max_row = 0usize;
    let mut max_col = 0usize;
    for (r, row) in cells {
        if let Some((&c, _)) = row.iter().next_back() {
            max_row = max_row.max(*r);
            max_col = max_col.max(c);
        }
    }
    for m in merges {
        // Учитываем только объединения, в которых есть непустое ведущее значение.
        if let Some(master) = cells.get(&m.start_row).and_then(|r| r.get(&m.start_col)) {
            if !master.is_empty() {
                max_row = max_row.max(m.end_row);
                max_col = max_col.max(m.end_col);
            }
        }
    }
    if max_row + 1 > MAX_GRID_ROWS {
        return Err(format!(
            "данные расположены в слишком далёкой строке {} (допустимо не более {} строк)",
            max_row + 1,
            MAX_GRID_ROWS
        ));
    }
    if max_col + 1 > MAX_GRID_COLS {
        return Err(format!(
            "данные расположены в слишком далёком столбце {} (допустимо не более {} столбцов)",
            max_col + 1,
            MAX_GRID_COLS
        ));
    }
    let mut rows = vec![vec![CellValue::Empty; max_col + 1]; max_row + 1];
    for (r, row) in cells {
        if *r > max_row {
            continue;
        }
        for (c, v) in row {
            if *c <= max_col {
                rows[*r][*c] = v.clone();
            }
        }
    }
    for m in merges {
        if m.end_row > max_row || m.end_col > max_col {
            continue;
        }
        let master = rows[m.start_row][m.start_col].clone();
        if master.is_empty() {
            continue;
        }
        for r in m.start_row..=m.end_row {
            for c in m.start_col..=m.end_col {
                if rows[r][c].is_empty() {
                    rows[r][c] = master.clone();
                }
            }
        }
    }
    // Если непустых ячеек нет вовсе — возвращаем пустую сетку.
    if rows.iter().all(|r| r.iter().all(|c| c.is_empty())) {
        return Ok(SheetData::new(Vec::new(), merges.to_vec()));
    }
    Ok(SheetData::new(rows, merges.to_vec()))
}
