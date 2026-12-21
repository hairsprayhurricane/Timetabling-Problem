//! Нормализация текста, ключи сравнения, разбор курсов и ФИО.
//!
//! Важно: нормализация используется только для сопоставления записей.
//! Оригинальные значения всегда сохраняются рядом (`*_raw`, `name_variants`,
//! `full_name` и т.п.).

/// Схлопывает пробелы (включая неразрывные, переводы строк и табуляцию).
pub fn clean_text(s: &str) -> String {
    s.replace('\u{a0}', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Приводит к нижнему регистру и заменяет `ё` на `е`.
pub fn fold(s: &str) -> String {
    s.to_lowercase().replace('ё', "е")
}

/// Ключ для сравнения названий: регистр, `ё`, пробелы, хвостовая пунктуация.
pub fn name_key(s: &str) -> String {
    let lowered = fold(&clean_text(s));
    lowered
        .trim_end_matches(|c: char| matches!(c, ' ' | '.' | ';' | ':' | ','))
        .trim()
        .to_string()
}

/// Нормализация текста заголовка столбца.
pub fn header_key(s: &str) -> String {
    let k = fold(&clean_text(s));
    k.trim_end_matches(|c: char| matches!(c, '.' | ':'))
        .trim()
        .to_string()
}

/// Ключ специальности/направления. Исправляет устойчивую опечатку исходников
/// (`искуственный` → `искусственный`) только для сравнения.
pub fn specialty_key(s: &str) -> String {
    name_key(s).replace("искуственный", "искусственный")
}

/// Разбор номера курса из значения вида `1к`, `2 к`, `3 курс`, `4к.`,
/// `2 курс (11 класс)`. Возвращает `None`, если курс не распознан.
pub fn parse_course(s: &str) -> Option<u32> {
    let t = fold(&clean_text(s));
    if t.is_empty() {
        return None;
    }
    let mut chars = t.chars().peekable();
    let mut digits = String::new();
    while let Some(&c) = chars.peek() {
        if c.is_ascii_digit() {
            digits.push(c);
            chars.next();
        } else {
            break;
        }
    }
    if digits.is_empty() {
        return None;
    }
    let rest: String = chars.collect();
    let rest = rest.trim_start();
    let is_course = rest.is_empty()
        || rest.starts_with('к')
        || rest.starts_with('k')
        || rest.starts_with("курс");
    if !is_course {
        return None;
    }
    let n: u32 = digits.parse().ok()?;
    if (1..=9).contains(&n) {
        Some(n)
    } else {
        None
    }
}

/// Подпись курса для сопоставления с учебным планом (`1 курс`).
pub fn course_label(course: u32) -> String {
    format!("{} курс", course)
}

/// Разбор года набора (`2026`, `2026.0`).
pub fn parse_year(s: &str) -> Option<u32> {
    let t = clean_text(s);
    let t = t.strip_suffix(".0").unwrap_or(&t).trim();
    let n: u32 = t.parse().ok()?;
    if (2000..=2100).contains(&n) {
        Some(n)
    } else {
        None
    }
}

/// Разбирает число из текстовой ячейки (точка или запятая как разделитель).
pub fn parse_number(s: &str) -> Option<f64> {
    let t = clean_text(s).replace(',', ".");
    if t.is_empty() {
        return None;
    }
    t.parse::<f64>().ok().filter(|n| n.is_finite())
}

/// Разбирает «да/нет» в `Option<bool>`; пустое/иное значение — `None`.
pub fn parse_bool_ru(s: &str) -> Option<bool> {
    match fold(&clean_text(s)).as_str() {
        "да" => Some(true),
        "нет" => Some(false),
        _ => None,
    }
}

/// Расстояние Левенштейна (по символам `char`).
pub fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.is_empty() {
        return b.len();
    }
    if b.is_empty() {
        return a.len();
    }
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            cur[j + 1] = (prev[j + 1] + 1).min(cur[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// Удаляет содержимое круглых скобок (включая вложенные) из строки.
/// Используется при разборе «грязных» списков преподавателей.
pub fn strip_parentheses(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = 0usize;
    for ch in s.chars() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    out
}

fn is_cyrillic_word(w: &str) -> bool {
    let mut chars = w.chars();
    match chars.next() {
        Some(c) if c.is_alphabetic() && (c as u32) >= 0x400 => {}
        _ => return false,
    }
    chars.all(|c| c.is_alphabetic() || c == '-')
}

fn is_marker(word: &str) -> bool {
    matches!(
        fold(word).as_str(),
        "нет" | "н"
            | "н/д"
            | "hh"
            | "онлайн"
            | "доп"
            | "от"
            | "по"
            | "с"
            | "со"
            | "на"
            | "для"
            | "и"
            | "или"
            | "препода"
            | "преподаватель"
            | "смотреть"
            | "уточнить"
            | "вакансия"
    )
}

/// Регистронезависимое удаление префикса (длина в байтах сохраняется:
/// кириллица в UTF-8 не меняет длину при смене регистра и замене `ё`→`е`).
fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if fold(s).starts_with(&fold(prefix)) {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

/// Регистронезависимое удаление суффикса.
fn strip_suffix_ci<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    if fold(s).ends_with(&fold(suffix)) {
        Some(&s[..s.len() - suffix.len()])
    } else {
        None
    }
}

/// Очищенный токен преподавателя: без пробелов по краям, `?` и слова «онлайн».
fn clean_teacher_token(raw: &str) -> String {
    let mut t = clean_text(&raw.replace('?', " "));
    loop {
        let before = t.clone();
        if let Some(rest) = strip_prefix_ci(&t, "онлайн ") {
            t = rest.trim_start().to_string();
        }
        if let Some(rest) = strip_prefix_ci(&t, "была ") {
            t = rest.trim_start().to_string();
        } else if let Some(rest) = strip_prefix_ci(&t, "был ") {
            t = rest.trim_start().to_string();
        }
        if let Some(rest) = strip_suffix_ci(&t, " онлайн") {
            t = rest.trim_end().to_string();
        }
        t = t
            .trim_matches(|c: char| matches!(c, ' ' | '.' | ',' | ';' | ':' | '+' | '-' | '/'))
            .to_string();
        if t == before {
            break;
        }
    }
    t
}

/// Результат разбора ячейки с преподавателями.
#[derive(Debug, Clone, Default)]
pub struct ParsedTeachers {
    pub names: Vec<String>,
    /// Фрагменты, которые не удалось распознать как ФИО (для отчёта).
    pub unparsed: Vec<String>,
    /// В источнике был вариант «A или B».
    pub has_alternative: bool,
}

/// Разбор ячейки с преподавателями из листов нагрузки основного файла.
///
/// Поддерживает списки через `,`, `/`, `+`, `и`, `или`, точки, пометки
/// «онлайн», «?», «нет», «HH», скобочные комментарии, «по 2 группы».
/// Возвращает только валидные правдоподобные ФИО; ничего не выдумывает.
pub fn parse_workload_teachers(raw: &str) -> ParsedTeachers {
    let mut result = ParsedTeachers::default();
    let original = clean_text(&raw.replace('\n', " "));
    if original.is_empty() {
        return result;
    }
    let lower_original = fold(&original);
    if lower_original == "?" || lower_original == "-" || lower_original == "нет" || lower_original == "hh" {
        return result;
    }
    // «Нет препода. Спросить ...» — явное отсутствие преподавателя.
    if lower_original.starts_with("нет ") || lower_original.starts_with("нет.") {
        return result;
    }
    let no_parens = clean_text(&strip_parentheses(&original));
    if no_parens.is_empty() {
        return result;
    }
    let has_alt = fold(&no_parens).contains(" или ");
    result.has_alternative = has_alt;

    // Отрезаем хвосты вида «по 2 группы», «на 2 группы».
    let mut cut = no_parens.clone();
    let lowered = fold(&cut);
    for marker in [" по ", " на "] {
        if let Some(pos) = lowered.find(marker) {
            // оставляем часть до маркера, если она непустая
            cut = cut[..pos].trim().to_string();
            break;
        }
    }

    // Делим на фрагменты. Точка с пробелом разделяет двух преподавателей,
    // но не инициалы/сокращения (после точки должна идти заглавная буква).
    let mut pieces: Vec<String> = Vec::new();
    let mut current = String::new();
    let chars: Vec<char> = cut.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        let split = matches!(ch, ',' | '/' | '+' | ';');
        let space_word = ch.is_whitespace() && {
            let rest: String = chars[i..].iter().collect();
            let l = fold(&rest);
            l.starts_with(" или ") || l.starts_with(" и ")
        };
        let dot_split = ch == '.'
            && chars.get(i + 1).map(|c| c.is_whitespace()).unwrap_or(false)
            && chars
                .get(i + 2)
                .map(|c| c.is_uppercase())
                .unwrap_or(false);
        // «Репин? Савченко» — вопросительный знак перед пробелом разделяет
        // альтернативных преподавателей, а не склеивает их в одно ФИО.
        let qmark_split = ch == '?'
            && chars.get(i + 1).map(|c| c.is_whitespace()).unwrap_or(false);
        if split || space_word || dot_split || qmark_split {
            pieces.push(std::mem::take(&mut current));
            if qmark_split {
                result.has_alternative = true;
                i += 1;
                continue;
            }
            if space_word {
                // пропускаем слово-разделитель (длина в байтах UTF-8)
                let rest: String = chars[i..].iter().collect();
                let sep = if fold(&rest).starts_with(" или ") {
                    " или "
                } else {
                    " и "
                };
                i += sep.len();
                continue;
            }
            i += 1;
            continue;
        }
        current.push(ch);
        i += 1;
    }
    pieces.push(current);

    for piece in pieces {
        let token = clean_teacher_token(&piece);
        if token.is_empty() {
            continue;
        }
        if fold(&token) == "нет" || fold(&token) == "hh" || token == "?" {
            continue;
        }
        let words: Vec<&str> = token.split_whitespace().collect();
        let valid = (1..=4).contains(&words.len())
            && words
                .iter()
                .all(|w| is_cyrillic_word(w) && !is_marker(w));
        if valid {
            if !result.names.iter().any(|n| name_key(n) == name_key(&token)) {
                result.names.push(token);
            }
        } else {
            result.unparsed.push(token);
        }
    }
    result
}

/// Разбор списка преподавателей из листа «Преподы актуально».
/// Разделители: `или` (альтернатива) и запятая/точка с запятой (несколько).
pub fn parse_assignment_teachers(raw: &str) -> ParsedTeachers {
    let mut result = ParsedTeachers::default();
    let text = clean_text(&raw.replace('\n', " "));
    if text.is_empty() {
        return result;
    }
    let lower = fold(&text);
    let has_alt = lower.contains(" или ");
    result.has_alternative = has_alt;
    let alternatives: Vec<&str> = split_ci(&text, " или ");
    for alt in alternatives {
        for piece in alt.split([',', ';']) {
            let token = clean_teacher_token(piece);
            if token.is_empty() {
                continue;
            }
            let words: Vec<&str> = token.split_whitespace().collect();
            let valid = (1..=4).contains(&words.len())
                && words
                    .iter()
                    .all(|w| is_cyrillic_word(w) && !is_marker(w));
            if valid {
                if !result
                    .names
                    .iter()
                    .any(|n| name_key(n) == name_key(&token))
                {
                    result.names.push(token);
                }
            } else {
                result.unparsed.push(token);
            }
        }
    }
    result
}

/// Регистронезависимое деление строки по разделителю (для кириллицы).
pub fn split_ci<'a>(s: &'a str, sep: &str) -> Vec<&'a str> {
    let lowered = fold(s);
    let sep_lower = fold(sep);
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut idx = 0usize;
    let orig_bytes = s.as_bytes();
    let low_bytes = lowered.as_bytes();
    let sep_bytes = sep_lower.as_bytes();
    // Индексы в байтах: lower() для кириллицы сохраняет длину в байтах,
    // а замены пробелов/ё не меняют длину UTF-8. Для надёжности ищем по
    // байтам в нижнем регистре.
    while idx + sep_bytes.len() <= low_bytes.len() {
        if &low_bytes[idx..idx + sep_bytes.len()] == sep_bytes {
            parts.push(&s[start..idx]);
            idx += sep_bytes.len();
            start = idx;
        } else {
            idx += 1;
            // не разрезаем многобайтовый символ
            while idx < orig_bytes.len() && (orig_bytes[idx] & 0xC0) == 0x80 {
                idx += 1;
            }
        }
    }
    let _ = sep_lower;
    parts.push(&s[start..]);
    parts
}

/// Разбор ссылок на группы из ячейки «Группы, которые ведет преподаватель»
/// или «Совмещение на онлайн». Возвращает исходные названия групп.
pub fn split_group_refs(raw: &str) -> Vec<String> {
    let text = clean_text(&raw.replace('\n', " "));
    if text.is_empty() {
        return Vec::new();
    }
    let mut result = Vec::new();
    for piece in text.split([',', ';']) {
        let piece = piece.trim();
        if piece.is_empty() {
            continue;
        }
        let words: Vec<&str> = piece.split_whitespace().collect();
        if let Some(pos) = words
            .iter()
            .position(|w| {
                let f = fold(w);
                f.starts_with("совмещ") || f.starts_with("объедин")
            })
        {
            let before = words[..pos].join(" ");
            let after = words[pos + 1..].join(" ");
            if !before.trim().is_empty() {
                push_group_name(&mut result, &before);
            }
            let after = after.trim();
            let after = strip_prefix_ci(after, "со ")
                .or_else(|| strip_prefix_ci(after, "с "))
                .unwrap_or(after);
            if !after.trim().is_empty() {
                push_group_name(&mut result, after);
            }
        } else {
            push_group_name(&mut result, piece);
        }
    }
    result
}

fn push_group_name(result: &mut Vec<String>, raw: &str) {
    let mut name = clean_text(raw);
    // убираем хвостовое слово «онлайн»
    loop {
        let lowered = fold(&name);
        if lowered.ends_with(" онлайн") {
            let cut = name.len() - " онлайн".len();
            name = name[..cut].trim_end().to_string();
        } else {
            break;
        }
    }
    let name = name
        .trim_matches(|c: char| matches!(c, ' ' | ',' | ';' | '.'))
        .to_string();
    if !name.is_empty() && !result.iter().any(|g| name_key(g) == name_key(&name)) {
        result.push(name);
    }
}

/// Ключ группы для сопоставления: регистр, `ё`, пробелы.
pub fn group_key(name: &str) -> String {
    name_key(name)
}

/// Альтернативный ключ группы без пробелов (`24/РПО1` → `24/рпо1`).
pub fn group_compact_key(name: &str) -> String {
    group_key(name).replace(' ', "")
}

/// Нормализованное префиксное сравнение для определения роли файла.
pub fn str_contains_ci(haystack: &str, needle: &str) -> bool {
    fold(haystack).contains(&fold(needle))
}
