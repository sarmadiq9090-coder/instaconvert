//! What a provider said, after strict checks. Nothing reaches a document except through
//! these types, whose texts have passed [`clean_text`] and whose sizes have passed the caps.

use serde::Deserialize;
use unicode_normalization::UnicodeNormalization;

use crate::OnlineError;

/// A pasted answer, or Gemini's whole answer.
pub const MAX_JSON_ANSWER: usize = 2 * 1024 * 1024;
pub const MAX_TEXT_CHARS: usize = 2000;
pub const MAX_TABLES: usize = 32;
pub const MAX_ROWS: usize = 5000;
pub const MAX_COLUMNS: usize = 64;
pub const MAX_CELLS: usize = 100_000;
pub const MAX_WORDS: usize = 100_000;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PageReading {
    /// Words with boxes in page pixels (Azure). Empty when the provider gives no positions.
    pub words: Vec<ReadWord>,
    pub tables: Vec<ReadTable>,
    /// The provider may still hold a copy (Azure: deleting the result failed).
    pub provider_kept: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReadWord {
    pub text: String,
    pub bbox: [u32; 4],
    pub conf: f32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ReadTable {
    /// Rectangular: every row has the same length.
    pub rows: Vec<Vec<ReadCell>>,
    pub header_rows: usize,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ReadCell {
    pub text: String,
    pub bbox: Option<[u32; 4]>,
    /// `None`: the provider gives no confidence.
    pub conf: Option<f32>,
}

/// NFC, with direction marks removed. Refused: control characters, bidi embeddings, overrides
/// and isolates (they can make a number read differently from what it is), non-characters, and
/// anything too long. Line breaks and tabs become spaces.
pub fn clean_text(s: &str) -> Result<String, OnlineError> {
    let mut out = String::with_capacity(s.len().min(4096));
    for (i, c) in s.nfc().enumerate() {
        if i >= MAX_TEXT_CHARS {
            return Err(OnlineError::BadAnswer);
        }
        match c {
            '\n' | '\r' | '\t' => out.push(' '),
            '\u{200E}' | '\u{200F}' | '\u{061C}' => {}
            '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FFFE}' | '\u{FFFF}' | '\u{FEFF}' => return Err(OnlineError::BadAnswer),
            c if c.is_control() => return Err(OnlineError::BadAnswer),
            c => out.push(c),
        }
    }
    Ok(out.trim().to_string())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JsonAnswer {
    tables: Vec<JsonTable>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct JsonTable {
    rows: Vec<Vec<String>>,
    #[serde(default)]
    header_rows: usize,
}

/// The JSON answer of Gemini and the chat tools (`PROMPT` asks for it). Any shape or type other
/// than the asked one, any table that is not rectangular, any cap passed: refused whole.
pub fn parse_tables_json(text: &str) -> Result<PageReading, OnlineError> {
    if text.len() > MAX_JSON_ANSWER {
        return Err(OnlineError::TooBig);
    }
    let a: JsonAnswer = serde_json::from_str(text).map_err(|_| OnlineError::BadAnswer)?;
    if a.tables.len() > MAX_TABLES {
        return Err(OnlineError::BadAnswer);
    }
    let mut cells = 0usize;
    let mut tables = Vec::with_capacity(a.tables.len());
    for t in a.tables {
        let width = t.rows.first().map_or(0, Vec::len);
        if t.rows.len() > MAX_ROWS || width > MAX_COLUMNS || t.rows.iter().any(|r| r.len() != width) || t.header_rows > t.rows.len() {
            return Err(OnlineError::BadAnswer);
        }
        cells += t.rows.len() * width;
        if cells > MAX_CELLS {
            return Err(OnlineError::BadAnswer);
        }
        let mut rows = Vec::with_capacity(t.rows.len());
        for r in t.rows {
            let mut row = Vec::with_capacity(r.len());
            for c in r {
                row.push(ReadCell { text: clean_text(&c)?, bbox: None, conf: None });
            }
            rows.push(row);
        }
        tables.push(ReadTable { rows, header_rows: t.header_rows });
    }
    Ok(PageReading { words: Vec::new(), tables, provider_kept: false })
}

/// A chat tool often wraps JSON in a code fence: one fence around the whole answer is removed.
pub fn strip_fence(text: &str) -> &str {
    let t = text.trim();
    let Some(rest) = t.strip_prefix("```") else { return t };
    let Some(rest) = rest.strip_suffix("```") else { return t };
    let rest = rest.strip_prefix("json").unwrap_or(rest);
    rest.trim()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_good_answer() {
        let r = parse_tables_json(r#"{"tables":[{"header_rows":1,"rows":[["التاريخ","المبلغ"],["2026-01-02","١٠٠٠"]]}]}"#).unwrap();
        assert_eq!(r.tables[0].rows[1][1].text, "١٠٠٠");
        assert_eq!(r.tables[0].header_rows, 1);
        assert!(r.words.is_empty());
        assert_eq!(parse_tables_json(r#"{"tables":[]}"#).unwrap().tables.len(), 0);
    }

    #[test]
    fn hostile_shapes_are_refused_whole() {
        for bad in [
            "",
            "not json",
            "null",
            "[]",
            r#"{"tables":{}}"#,
            r#"{"tables":[{"rows":[[1,2]]}]}"#,
            r#"{"tables":[{"rows":[["a"],["b","c"]]}]}"#,
            r#"{"tables":[{"rows":[["a"]],"header_rows":5}]}"#,
            r#"{"tables":[{"rows":[["a"]],"header_rows":-1}]}"#,
            r#"{"tables":[{"rows":[["a"]]}],"note":"extra field"}"#,
            r#"{"tables":[{"rows":[["a"]],"run":"calc.exe"}]}"#,
            r#"{"tables":[{"rows":[["\u202e1000"]]}]}"#,
            r#"{"tables":[{"rows":[["1\u2066000"]]}]}"#,
            r#"{"tables":[{"rows":[["a\u0000b"]]}]}"#,
            r#"{"tables":[{"rows":[["a\u0007b"]]}]}"#,
        ] {
            assert_eq!(parse_tables_json(bad), Err(OnlineError::BadAnswer), "{bad}");
        }
    }

    #[test]
    fn caps() {
        let long = format!(r#"{{"tables":[{{"rows":[["{}"]]}}]}}"#, "x".repeat(MAX_TEXT_CHARS + 1));
        assert_eq!(parse_tables_json(&long), Err(OnlineError::BadAnswer));
        let wide = format!(r#"{{"tables":[{{"rows":[[{}]]}}]}}"#, vec!["\"a\""; MAX_COLUMNS + 1].join(","));
        assert_eq!(parse_tables_json(&wide), Err(OnlineError::BadAnswer));
        let many = format!(r#"{{"tables":[{}]}}"#, vec![r#"{"rows":[]}"#; MAX_TABLES + 1].join(","));
        assert_eq!(parse_tables_json(&many), Err(OnlineError::BadAnswer));
        let big = " ".repeat(MAX_JSON_ANSWER + 1);
        assert_eq!(parse_tables_json(&big), Err(OnlineError::TooBig));
        // Deep nesting is an error, not a stack overflow.
        let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
        assert_eq!(parse_tables_json(&deep), Err(OnlineError::BadAnswer));
    }

    #[test]
    fn text_is_cleaned() {
        assert_eq!(clean_text("  a\u{200F}b\nc ").unwrap(), "ab c");
        assert_eq!(clean_text("e\u{301}").unwrap(), "\u{e9}", "NFC");
        assert!(clean_text("\u{202E}123").is_err());
    }

    #[test]
    fn one_fence_is_removed() {
        assert_eq!(strip_fence("```json\n{}\n```"), "{}");
        assert_eq!(strip_fence("```\n{}\n```"), "{}");
        assert_eq!(strip_fence(" {} "), "{}");
        assert_eq!(strip_fence("Here you go: ```{}```"), "Here you go: ```{}```");
    }
}
