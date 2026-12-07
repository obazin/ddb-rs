//! How values read on screen: cells on one line or in full, counts, sizes,
//! durations, and text cut to a width.

use std::time::Duration;

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::query_output::Cell;

/// A cell on one line: newlines and tabs become visible marks.
pub fn cell_line(cell: &Cell) -> String {
    match cell {
        Cell::Null => "NULL".to_string(),
        Cell::Boolean(boolean) => boolean.to_string(),
        Cell::Number(number) => number.clone(),
        Cell::Text(text) => text
            .chars()
            .map(|character| match character {
                '\n' => '↵',
                '\t' => '→',
                '\r' => '␍',
                other if other.is_control() => '·',
                other => other,
            })
            .collect(),
        Cell::Nested(value) => value.to_string(),
    }
}

/// A cell in full: text keeps its lines, nested values are indented JSON.
pub fn cell_full(cell: &Cell) -> String {
    match cell {
        Cell::Text(text) => text.clone(),
        Cell::Nested(value) => {
            serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
        }
        other => cell_line(other),
    }
}

/// Whether a DuckDB type holds numbers, which read right-aligned.
pub fn is_numeric_type(data_type: &str) -> bool {
    let base = data_type.split('(').next().unwrap_or_default().trim();
    matches!(
        base,
        "TINYINT"
            | "SMALLINT"
            | "INTEGER"
            | "BIGINT"
            | "HUGEINT"
            | "UTINYINT"
            | "USMALLINT"
            | "UINTEGER"
            | "UBIGINT"
            | "UHUGEINT"
            | "FLOAT"
            | "DOUBLE"
            | "REAL"
            | "DECIMAL"
            | "NUMERIC"
    )
}

/// `1234` → `1,234`.
pub fn grouped_count(count: u64) -> String {
    let digits = count.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (position, digit) in digits.chars().enumerate() {
        if position > 0 && (digits.len() - position).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

/// `1 table`, `3 tables`.
pub fn counted(count: usize, singular: &str, plural: &str) -> String {
    format!("{count} {}", if count == 1 { singular } else { plural })
}

/// `1234` → `1.2k`, `12345678` → `12M`: short enough for the sidebar.
pub fn compact_count(count: u64) -> String {
    const UNITS: [(u64, &str); 3] = [(1_000_000_000, "G"), (1_000_000, "M"), (1_000, "k")];
    for (size, unit) in UNITS {
        if count >= size {
            let value = count as f64 / size as f64;
            return if value < 10.0 {
                format!("{value:.1}{unit}")
            } else {
                format!("{value:.0}{unit}")
            };
        }
    }
    count.to_string()
}

/// A file size in binary units: `7.3 GiB`.
pub fn file_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// `18 ms`, `1.24 s`.
pub fn duration(elapsed: Duration) -> String {
    let milliseconds = elapsed.as_millis();
    if milliseconds < 1000 {
        format!("{milliseconds} ms")
    } else {
        format!("{:.2} s", elapsed.as_secs_f64())
    }
}

/// The width `text` takes in a terminal.
pub fn width(text: &str) -> usize {
    UnicodeWidthStr::width(text)
}

/// `text` cut to `limit` columns, with `…` where it was cut.
pub fn truncate(text: &str, limit: usize) -> String {
    if width(text) <= limit {
        return text.to_string();
    }
    if limit == 0 {
        return String::new();
    }
    let mut cut = String::new();
    let mut used = 0;
    for character in text.chars() {
        let character_width = character.width().unwrap_or(0);
        if used + character_width > limit - 1 {
            break;
        }
        cut.push(character);
        used += character_width;
    }
    cut.push('…');
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cell_on_one_line_marks_its_newlines() {
        assert_eq!(cell_line(&Cell::Text("a\nb\tc".into())), "a↵b→c");
        assert_eq!(cell_line(&Cell::Null), "NULL");
        assert_eq!(cell_line(&Cell::Nested(serde_json::json!([1, 2]))), "[1,2]");
    }

    #[test]
    fn a_cell_in_full_keeps_its_lines() {
        assert_eq!(cell_full(&Cell::Text("a\nb".into())), "a\nb");
        assert_eq!(
            cell_full(&Cell::Nested(serde_json::json!({"a": 1}))),
            "{\n  \"a\": 1\n}"
        );
    }

    #[test]
    fn numeric_types_include_parameterised_decimals() {
        assert!(is_numeric_type("DECIMAL(10,2)"));
        assert!(is_numeric_type("BIGINT"));
        assert!(!is_numeric_type("VARCHAR"));
        assert!(!is_numeric_type("INTEGER[]"));
    }

    #[test]
    fn counts_group_and_compact() {
        assert_eq!(grouped_count(0), "0");
        assert_eq!(grouped_count(999), "999");
        assert_eq!(grouped_count(1234), "1,234");
        assert_eq!(grouped_count(12_345_678), "12,345,678");
        assert_eq!(compact_count(999), "999");
        assert_eq!(compact_count(1234), "1.2k");
        assert_eq!(compact_count(12_345_678), "12M");
        assert_eq!(compact_count(2_500_000_000), "2.5G");
    }

    #[test]
    fn sizes_and_durations_read_in_their_unit() {
        assert_eq!(file_size(512), "512 B");
        assert_eq!(file_size(73_400_320), "70.0 MiB");
        assert_eq!(duration(Duration::from_millis(18)), "18 ms");
        assert_eq!(duration(Duration::from_millis(1240)), "1.24 s");
    }

    #[test]
    fn truncation_counts_terminal_columns() {
        assert_eq!(truncate("abcdef", 6), "abcdef");
        assert_eq!(truncate("abcdef", 4), "abc…");
        assert_eq!(truncate("日本語", 4), "日…");
        assert_eq!(truncate("abc", 0), "");
    }
}
