//! The results of a query, parsed from the duckdb CLI's `-json` output.
//!
//! The CLI prints each statement's result as a JSON array with one row object
//! per line: `[{"a":1},` … `{"a":2}]`, or `[]` when it has no rows. A string
//! escapes its newlines, but a JSON column prints as it was stored, newlines
//! included, so a row can span lines: the parser reads the output line by
//! line, joins a row's lines until its object closes, and can stop at a row
//! limit without reading the rest.
//! A row object can repeat a key (`SELECT 1 AS a, 2 AS a`), so a row is read as
//! an ordered list of pairs rather than a map. A DOUBLE or FLOAT that is not
//! finite prints bare as `NaN`, `Infinity` or `-Infinity`, and a JSON column
//! prints such a value as it was stored (`nan`, `-inf`), as it does a trailing
//! comma (`[1,]`): none of them is JSON, so the parser quotes the first and
//! drops the last before serde_json reads the row.

use std::borrow::Cow;
use std::fmt;

use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};
use serde_json::Value;

/// One value of a result.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Null,
    Boolean(bool),
    /// A JSON number, as the CLI printed it: a BIGINT keeps every digit.
    Number(String),
    /// A JSON string: VARCHAR, but also the types the CLI quotes (HUGEINT,
    /// DECIMAL, dates, timestamps, BLOB).
    Text(String),
    /// A LIST, STRUCT or MAP.
    Nested(Value),
}

impl Cell {
    fn from_value(value: Value) -> Cell {
        match value {
            Value::Null => Cell::Null,
            Value::Bool(boolean) => Cell::Boolean(boolean),
            Value::Number(number) => Cell::Number(number.to_string()),
            Value::String(text) => Cell::Text(text),
            nested @ (Value::Array(_) | Value::Object(_)) => Cell::Nested(nested),
        }
    }

    /// The cell as text when it is a string or a number.
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Cell::Text(text) | Cell::Number(text) => Some(text),
            _ => None,
        }
    }

    /// The cell as an unsigned integer, from a number or a numeric string.
    pub fn as_unsigned(&self) -> Option<u64> {
        self.as_text().and_then(|text| text.parse().ok())
    }

    pub fn as_boolean(&self) -> Option<bool> {
        match self {
            Cell::Boolean(boolean) => Some(*boolean),
            _ => None,
        }
    }
}

/// The rows one statement returned. `columns` is empty when it returned no
/// row: the CLI prints `[]` without naming them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ResultSet {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
}

impl ResultSet {
    pub fn column_index(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|column| column == name)
    }

    /// The cell of `row` in the column called `name`.
    pub fn cell<'a>(&self, row: &'a [Cell], name: &str) -> Option<&'a Cell> {
        self.column_index(name).and_then(|index| row.get(index))
    }
}

/// Everything a run of the CLI printed: one result set per statement that
/// returns rows, in order.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct QueryOutput {
    pub result_sets: Vec<ResultSet>,
    /// The run hit the row limit and was stopped there: the last result set
    /// holds only its first rows, and the statements after it never ran.
    pub truncated: bool,
}

impl QueryOutput {
    pub fn last(&self) -> Option<&ResultSet> {
        self.result_sets.last()
    }
}

/// What the reader does after a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    Continue,
    /// The current result set holds `row_limit` rows and another one came:
    /// stop reading.
    LimitReached,
}

/// The longest row ddb-rs reads, as the CLI prints it, over one line or
/// several: past it the query fails rather than hold the row in memory.
pub const MAX_ROW_BYTES: usize = 16 << 20;

/// Builds a [`QueryOutput`] from the CLI's output, one line at a time.
#[derive(Debug)]
pub struct OutputParser {
    output: QueryOutput,
    row_limit: usize,
    /// A result set is open: its closing `]` has not been read yet.
    inside_result: bool,
    /// The lines read so far of a row a JSON column spreads over several.
    row: String,
    /// Where the reading of the current row stands.
    scanner: JsonScanner,
}

impl OutputParser {
    pub fn new(row_limit: usize) -> OutputParser {
        OutputParser {
            output: QueryOutput::default(),
            row_limit,
            inside_result: false,
            row: String::new(),
            scanner: JsonScanner::default(),
        }
    }

    pub fn feed_line(&mut self, line: &str) -> Result<Flow, String> {
        let line = line.trim_end_matches(['\r', '\n']);
        if line.trim().is_empty() {
            return Ok(Flow::Continue);
        }
        let mut rest = line;
        if !self.inside_result {
            rest = rest
                .strip_prefix('[')
                .ok_or_else(|| unexpected_output(line))?;
            self.output.result_sets.push(ResultSet::default());
            self.inside_result = true;
            if rest == "]" {
                self.inside_result = false;
                return Ok(Flow::Continue);
            }
        }
        self.read_row_line(rest)
    }

    /// Reads `piece`, a row or one of the lines a JSON column spreads it
    /// over. Once the row's object closes, the row is added, and what
    /// follows it says whether the result goes on (`,`) or ends (`]`).
    fn read_row_line(&mut self, piece: &str) -> Result<Flow, String> {
        let starting = self.row.is_empty();
        if starting {
            if !piece.trim_start().starts_with('{') {
                return Err(unexpected_output(piece));
            }
            // A row past the limit is not read at all, over however many lines.
            let full = self
                .output
                .result_sets
                .last()
                .is_some_and(|result_set| result_set.rows.len() == self.row_limit);
            if full {
                self.output.truncated = true;
                return Ok(Flow::LimitReached);
            }
        }
        let end = self.row_end(piece);
        let taken = end.unwrap_or(piece.len());
        let length = if starting {
            taken
        } else {
            self.row.len() + 1 + taken
        };
        if length > MAX_ROW_BYTES {
            return Err(row_too_long());
        }
        let Some(end) = end else {
            self.row.reserve_exact(length - self.row.len());
            if !starting {
                self.row.push('\n');
            }
            self.row.push_str(piece);
            return Ok(Flow::Continue);
        };
        match piece[end..].trim() {
            "]" => self.inside_result = false,
            "," | "" => {}
            _ => return Err(unexpected_output(piece)),
        }
        self.scanner = JsonScanner::default();
        if starting {
            return self.add_row(&piece[..end]);
        }
        let mut row = std::mem::take(&mut self.row);
        row.reserve_exact(1 + end);
        row.push('\n');
        row.push_str(&piece[..end]);
        self.add_row(&row)
    }

    /// Where in `piece` the current row's object closes, past its `}`, if it
    /// does in this line.
    fn row_end(&mut self, piece: &str) -> Option<usize> {
        piece.char_indices().find_map(|(offset, character)| {
            self.scanner.read(character);
            let closed = character == '}' && self.scanner.depth == 0;
            closed.then_some(offset + 1)
        })
    }

    /// Checks, at the end of the output, that it did not stop inside a row
    /// or a result: a CLI that ends early does not leave a partial result
    /// passing for a whole one.
    pub fn end(&self) -> Result<(), String> {
        if !self.row.is_empty() || self.inside_result {
            return Err("the duckdb CLI's output stopped inside a result".to_string());
        }
        Ok(())
    }

    fn add_row(&mut self, row_text: &str) -> Result<Flow, String> {
        let result_set = self.output.result_sets.last_mut().ok_or_else(|| {
            format!(
                "a row from the duckdb CLI outside a result: {}",
                excerpt(row_text)
            )
        })?;
        let (json, non_finite) = strict_json(row_text);
        let pairs: RowPairs = serde_json::from_str(&json).map_err(|error| {
            format!(
                "cannot read a row from the duckdb CLI ({error}): {}",
                excerpt(row_text)
            )
        })?;
        if result_set.columns.is_empty() {
            result_set.columns = pairs.0.iter().map(|(name, _)| name.clone()).collect();
        }
        let mut cells: Vec<Cell> = pairs
            .0
            .into_iter()
            .map(|(_, value)| Cell::from_value(value))
            .collect();
        for (position, token) in non_finite {
            if let Some(cell) = cells.get_mut(position) {
                *cell = Cell::Number(token.to_string());
            }
        }
        result_set.rows.push(cells);
        Ok(Flow::Continue)
    }

    pub fn finish(self) -> QueryOutput {
        self.output
    }
}

/// How a value that is not finite is spelled, apart from letter case and a
/// minus sign: the CLI prints a DOUBLE or FLOAT as `NaN`, `Infinity` or
/// `-Infinity`, and a JSON column as it was stored (`nan`, `-inf`, `INFINITY`).
const NON_FINITE_SPELLINGS: [&str; 3] = ["nan", "inf", "infinity"];

/// The whitespace JSON allows between tokens.
const JSON_WHITESPACE: [char; 4] = [' ', '\t', '\n', '\r'];

/// A row's text made strict JSON, for serde_json. Outside strings, each bare
/// value that is not finite becomes a string, and a trailing comma, which a
/// JSON column keeps as it was stored (`[1,]`), is dropped. Also gives the
/// positions of the pairs whose whole value was not finite, with its
/// spelling, so that they read as numbers. Inside a list or a struct such a
/// value stays a string: a JSON value cannot hold it. A JSON column whose
/// whole value is one of them reads as a number too.
fn strict_json(row_text: &str) -> (Cow<'_, str>, Vec<(usize, &str)>) {
    if !may_need_rewriting(row_text) {
        return (Cow::Borrowed(row_text), Vec::new());
    }
    let mut json = String::with_capacity(row_text.len() + 8);
    let mut top_level = Vec::new();
    let mut scanner = JsonScanner::default();
    let mut rest = row_text;
    while let Some(character) = rest.chars().next() {
        let word = if scanner.inside_string {
            ""
        } else {
            bare_word(rest)
        };
        if !word.is_empty() {
            if is_non_finite(word) {
                if scanner.depth == 1 {
                    top_level.push((scanner.pair, word));
                }
                json.push('"');
                json.push_str(word);
                json.push('"');
            } else {
                json.push_str(word);
            }
            word.chars().for_each(|letter| scanner.read(letter));
            rest = &rest[word.len()..];
            continue;
        }
        rest = &rest[character.len_utf8()..];
        if !scanner.is_trailing_comma(character, rest) {
            scanner.read(character);
            json.push(character);
        }
    }
    (Cow::Owned(json), top_level)
}

/// Whether `row_text` can hold what [`strict_json`] rewrites: a cheap test,
/// which text such as `information` or `"a,]"` also passes.
fn may_need_rewriting(row_text: &str) -> bool {
    let non_finite = row_text
        .as_bytes()
        .windows(3)
        .any(|window| window.eq_ignore_ascii_case(b"nan") || window.eq_ignore_ascii_case(b"inf"));
    non_finite
        || row_text
            .match_indices(',')
            .any(|(index, _)| closes_next(&row_text[index + 1..]))
}

/// Whether `text`, past any whitespace, starts by closing a list or an object.
fn closes_next(text: &str) -> bool {
    text.trim_start_matches(JSON_WHITESPACE)
        .starts_with([']', '}'])
}

/// The bare word `text` starts with, outside a string: ASCII letters, after a
/// minus sign if there is one; empty when it starts otherwise. `true`,
/// `false`, `null` and a number's exponent are words too, and stay as they
/// are. Taking the whole word keeps `nanx` from passing for `nan`.
fn bare_word(text: &str) -> &str {
    let letters = text.strip_prefix('-').unwrap_or(text);
    let length = letters
        .find(|character: char| !character.is_ascii_alphabetic())
        .unwrap_or(letters.len());
    if length == 0 {
        return "";
    }
    &text[..text.len() - letters.len() + length]
}

fn is_non_finite(word: &str) -> bool {
    let letters = word.strip_prefix('-').unwrap_or(word);
    NON_FINITE_SPELLINGS
        .iter()
        .any(|spelling| letters.eq_ignore_ascii_case(spelling))
}

/// Where a reader stands in a row's JSON: inside a string or not, how deep
/// in objects and arrays, which of the row's pairs it is in, and whether a
/// value has just ended.
#[derive(Debug, Default)]
struct JsonScanner {
    inside_string: bool,
    /// The previous character was a backslash inside a string.
    escaped: bool,
    /// 1 inside the row object, more inside a value it holds.
    depth: usize,
    /// The row's pair being read, counted from 0.
    pair: usize,
    /// The last token outside a string ended a value, so a comma may follow
    /// it; false after `[`, `{`, `,` and `:`.
    after_value: bool,
}

impl JsonScanner {
    fn read(&mut self, character: char) {
        if self.inside_string {
            self.read_inside_string(character);
            return;
        }
        match character {
            '"' => self.inside_string = true,
            '{' | '[' => {
                self.depth += 1;
                self.after_value = false;
            }
            '}' | ']' => {
                self.depth = self.depth.saturating_sub(1);
                self.after_value = true;
            }
            ',' => {
                if self.depth == 1 {
                    self.pair += 1;
                }
                self.after_value = false;
            }
            ':' => self.after_value = false,
            _ if JSON_WHITESPACE.contains(&character) => {}
            _ => self.after_value = true,
        }
    }

    fn read_inside_string(&mut self, character: char) {
        match character {
            _ if self.escaped => self.escaped = false,
            '\\' => self.escaped = true,
            '"' => {
                self.inside_string = false;
                self.after_value = true;
            }
            _ => {}
        }
    }

    /// Whether `character`, followed by `rest`, is a comma after a value with
    /// only a closing bracket or brace after it: `[1,]`, not `[,]`.
    fn is_trailing_comma(&self, character: char, rest: &str) -> bool {
        character == ',' && !self.inside_string && self.after_value && closes_next(rest)
    }
}

/// A row object read as its pairs, in order and with repeated keys kept.
struct RowPairs(Vec<(String, Value)>);

impl<'de> Deserialize<'de> for RowPairs {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<RowPairs, D::Error> {
        struct PairsVisitor;

        impl<'de> Visitor<'de> for PairsVisitor {
            type Value = RowPairs;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a row object")
            }

            fn visit_map<Access: MapAccess<'de>>(
                self,
                mut map: Access,
            ) -> Result<RowPairs, Access::Error> {
                let mut pairs = Vec::new();
                while let Some(pair) = map.next_entry::<String, Value>()? {
                    pairs.push(pair);
                }
                Ok(RowPairs(pairs))
            }
        }

        deserializer.deserialize_map(PairsVisitor)
    }
}

fn unexpected_output(line: &str) -> String {
    format!("unexpected output from the duckdb CLI: {}", excerpt(line))
}

/// The message of a query whose row is longer than [`MAX_ROW_BYTES`].
pub fn row_too_long() -> String {
    format!(
        "a row of the result is longer than the {} MiB ddb-rs reads: select fewer or shorter columns",
        MAX_ROW_BYTES >> 20
    )
}

/// Characters of a line an error message quotes: enough to recognise it,
/// however long the line.
const EXCERPT_CHARACTERS: usize = 200;

/// The start of `text`, for an error message, with `…` when it goes on.
fn excerpt(text: &str) -> Cow<'_, str> {
    match text.char_indices().nth(EXCERPT_CHARACTERS) {
        Some((end, _)) => Cow::Owned(format!("{}…", &text[..end])),
        None => Cow::Borrowed(text),
    }
}

/// Parses a whole output at once, without a row limit.
pub fn parse_output(text: &str) -> Result<QueryOutput, String> {
    let mut parser = OutputParser::new(usize::MAX);
    for line in text.lines() {
        parser.feed_line(line)?;
    }
    parser.end()?;
    Ok(parser.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_keep_their_column_order_and_types() {
        let output = parse_output(
            "[{\"i\":9007199254740993,\"t\":\"a\\\"b\\nc\",\"b\":true,\"n\":null,\"l\":[1,2],\"s\":{\"z\":1,\"a\":2}},\n\
             {\"i\":2,\"t\":\"x\",\"b\":false,\"n\":null,\"l\":[],\"s\":{\"z\":3,\"a\":4}}]\n",
        )
        .unwrap();
        let result_set = &output.result_sets[0];
        assert_eq!(result_set.columns, ["i", "t", "b", "n", "l", "s"]);
        assert_eq!(result_set.rows.len(), 2);
        let first = &result_set.rows[0];
        assert_eq!(first[0], Cell::Number("9007199254740993".into()));
        assert_eq!(first[1], Cell::Text("a\"b\nc".into()));
        assert_eq!(first[2], Cell::Boolean(true));
        assert_eq!(first[3], Cell::Null);
        assert!(
            matches!(&first[5], Cell::Nested(value) if value.as_object().is_some_and(|object| object.keys().eq(["z", "a"])))
        );
        assert!(!output.truncated);
    }

    #[test]
    fn a_repeated_column_name_keeps_both_columns() {
        let output = parse_output("[{\"a\":1,\"a\":2}]\n").unwrap();
        assert_eq!(output.result_sets[0].columns, ["a", "a"]);
        assert_eq!(
            output.result_sets[0].rows[0],
            [Cell::Number("1".into()), Cell::Number("2".into())]
        );
    }

    #[test]
    fn each_statement_gives_its_own_result_set_even_an_empty_one() {
        let output = parse_output("[{\"a\":1}]\n[]\n[{\"b\":2},\n{\"b\":3}]\n").unwrap();
        assert_eq!(output.result_sets.len(), 3);
        assert!(output.result_sets[1].rows.is_empty());
        assert!(output.result_sets[1].columns.is_empty());
        assert_eq!(output.last().unwrap().rows.len(), 2);
    }

    #[test]
    fn the_row_limit_stops_at_the_first_row_past_it() {
        let mut parser = OutputParser::new(2);
        assert_eq!(parser.feed_line("[{\"a\":1},").unwrap(), Flow::Continue);
        assert_eq!(parser.feed_line("{\"a\":2},").unwrap(), Flow::Continue);
        assert_eq!(parser.feed_line("{\"a\":3},").unwrap(), Flow::LimitReached);
        let output = parser.finish();
        assert!(output.truncated);
        assert_eq!(output.result_sets[0].rows.len(), 2);
    }

    #[test]
    fn exactly_the_limit_is_not_truncated() {
        let mut parser = OutputParser::new(2);
        parser.feed_line("[{\"a\":1},").unwrap();
        parser.feed_line("{\"a\":2}]").unwrap();
        assert!(!parser.finish().truncated);
    }

    #[test]
    fn a_double_that_is_not_finite_reads_as_the_cli_printed_it() {
        let output = parse_output(
            "[{\"a\":NaN,\"b\":-Infinity,\"c\":Infinity,\"t\":\"say \\\"NaN\\\", Infinity\",\"l\":[NaN,1.5,-Infinity]}]\n",
        )
        .unwrap();
        let row = &output.result_sets[0].rows[0];
        assert_eq!(row[0], Cell::Number("NaN".into()));
        assert_eq!(row[1], Cell::Number("-Infinity".into()));
        assert_eq!(row[2], Cell::Number("Infinity".into()));
        assert_eq!(row[3], Cell::Text("say \"NaN\", Infinity".into()));
        assert_eq!(
            row[4],
            Cell::Nested(serde_json::json!(["NaN", 1.5, "-Infinity"]))
        );
        // A string ending in an escaped backslash closes at its quote.
        let output = parse_output("[{\"t\":\"a\\\\\",\"d\":NaN}]\n").unwrap();
        assert_eq!(
            output.result_sets[0].rows[0],
            [Cell::Text("a\\".into()), Cell::Number("NaN".into())]
        );
    }

    #[test]
    fn a_json_column_keeps_its_spelling_of_a_value_that_is_not_finite() {
        let output = parse_output(
            "[{\"j\":[inf, nan, -inf, -NaN, INFINITY, nAn],\"k\":-nan,\"b\":true,\"e\":1e5,\"n\":null}]\n",
        )
        .unwrap();
        let row = &output.result_sets[0].rows[0];
        assert_eq!(
            row[0],
            Cell::Nested(serde_json::json!([
                "inf", "nan", "-inf", "-NaN", "INFINITY", "nAn"
            ]))
        );
        assert_eq!(row[1], Cell::Number("-nan".into()));
        assert_eq!(row[2], Cell::Boolean(true));
        // The exponent reads as it does in a row the quoting leaves alone.
        let untouched = parse_output("[{\"e\":1e5}]\n").unwrap();
        assert_eq!(row[3], untouched.result_sets[0].rows[0][0]);
        assert_eq!(row[4], Cell::Null);
    }

    #[test]
    fn a_json_column_with_trailing_commas_reads() {
        let output =
            parse_output("[{\"j\":[[1,],{\"b\":[2, ],},],\"s\":\"x,]\",\"k\":[inf,]}]\n").unwrap();
        let row = &output.result_sets[0].rows[0];
        assert_eq!(row[0], Cell::Nested(serde_json::json!([[1], {"b": [2]}])));
        assert_eq!(row[1], Cell::Text("x,]".into()));
        assert_eq!(row[2], Cell::Nested(serde_json::json!(["inf"])));
    }

    #[test]
    fn a_comma_without_a_value_before_it_is_still_an_error() {
        assert!(parse_output("[{\"a\":[,]}]\n").is_err());
        assert!(parse_output("[{\"a\":[1,,]}]\n").is_err());
        assert!(parse_output("[{\"a\":{\"b\":,}}]\n").is_err());
    }

    #[test]
    fn a_word_that_only_starts_like_one_is_still_an_error() {
        assert!(parse_output("[{\"a\":nanx}]\n").is_err());
        assert!(parse_output("[{\"a\":1inf}]\n").is_err());
    }

    #[test]
    fn an_error_quotes_only_the_start_of_a_long_line() {
        let message = parse_output(&format!("{}\n", "x".repeat(10_000))).unwrap_err();
        assert!(
            message.chars().count() < 300,
            "{} characters",
            message.len()
        );
        assert!(message.ends_with('…'));
        let message = parse_output(&format!("[{{\"a\":{}}}]\n", "y".repeat(10_000))).unwrap_err();
        assert!(
            message.chars().count() < 400,
            "{} characters",
            message.len()
        );
    }

    #[test]
    fn a_row_a_json_column_spreads_over_lines_reads_whole() {
        let output =
            parse_output("[{\"j\":{\n  \"a\": [1,\n    2]},\"n\":7},\n{\"j\":{},\"n\":8}]\n")
                .unwrap();
        let result_set = &output.result_sets[0];
        assert_eq!(result_set.columns, ["j", "n"]);
        assert_eq!(
            result_set.rows,
            [
                vec![
                    Cell::Nested(serde_json::json!({"a": [1, 2]})),
                    Cell::Number("7".into())
                ],
                vec![
                    Cell::Nested(serde_json::json!({})),
                    Cell::Number("8".into())
                ],
            ]
        );
        let output = parse_output("[{\"j\":[1,\r\n]}]\n").unwrap();
        assert_eq!(
            output.result_sets[0].rows[0],
            [Cell::Nested(serde_json::json!([1]))]
        );
    }

    #[test]
    fn a_row_the_output_never_finishes_is_an_error() {
        assert!(parse_output("[{\"j\":{\n").is_err());
        assert!(parse_output("[{\"j\":{\n\"a\": 1\n").is_err());
        assert!(parse_output("[{\"a\":1},\n").is_err());
    }

    #[test]
    fn a_row_over_lines_longer_than_ddb_rs_reads_is_an_error() {
        let mut parser = OutputParser::new(usize::MAX);
        parser.feed_line("[{\"j\":[").unwrap();
        let piece = format!("\"{}\",", "a".repeat(1 << 20));
        let refused = (0..17).find_map(|_| parser.feed_line(&piece).err());
        assert!(
            refused.is_some_and(|message| message.contains("16 MiB")),
            "a row of 17 MiB was read"
        );
    }

    #[test]
    fn a_row_over_lines_of_exactly_the_longest_length_still_reads() {
        // `{"j":` then `"a…a"}`, joined by a newline: MAX_ROW_BYTES in all.
        let tail = MAX_ROW_BYTES - "{\"j\":".len() - 1 - "\"\"}".len();
        for (length, reads) in [(tail, true), (tail + 1, false)] {
            let mut parser = OutputParser::new(usize::MAX);
            parser.feed_line("[{\"j\":").unwrap();
            let closing = format!("\"{}\"}}]", "a".repeat(length));
            assert_eq!(parser.feed_line(&closing).is_ok(), reads, "{length}");
        }
        // A row still open after a first line of exactly that length.
        let open = format!("{{\"j\":[{}", " ".repeat(MAX_ROW_BYTES - "{\"j\":[".len()));
        for (line, reads) in [(open.clone(), true), (format!("{open} "), false)] {
            let mut parser = OutputParser::new(usize::MAX);
            assert_eq!(parser.feed_line(&format!("[{line}")).is_ok(), reads);
        }
    }

    #[test]
    fn the_row_limit_stops_before_a_row_over_lines_is_read() {
        let mut parser = OutputParser::new(1);
        parser.feed_line("[{\"a\":1},").unwrap();
        assert_eq!(parser.feed_line("{\"a\":{"), Ok(Flow::LimitReached));
        assert!(parser.finish().truncated);
    }

    #[test]
    fn text_that_is_not_json_output_is_an_error() {
        assert!(parse_output("Catalog Error: nope\n").is_err());
    }

    #[test]
    fn cells_read_as_text_numbers_and_booleans() {
        assert_eq!(Cell::Number("12".into()).as_unsigned(), Some(12));
        assert_eq!(Cell::Text("12".into()).as_unsigned(), Some(12));
        assert_eq!(Cell::Null.as_unsigned(), None);
        assert_eq!(Cell::Boolean(true).as_boolean(), Some(true));
    }
}
