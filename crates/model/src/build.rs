//! Small builders for tests and the synthetic bench (not used by the pipeline).

use crate::*;

/// A table from rows of raw strings. Money cells are parsed with a minimal
/// ASCII-only parser here (the real parser is `numparse`): `-1,234.50` style.
pub fn table(id: &str, shape: Shape, cols: &[(&str, Role)], rows: &[&[&str]]) -> Table {
    Table {
        id: id.into(),
        shape,
        dir: Dir::Rtl,
        mirrored: false,
        columns: cols.iter().map(|(k, r)| Column { key: (*k).into(), role: *r, cur: None, header: None }).collect(),
        rows: rows
            .iter()
            .enumerate()
            .map(|(i, r)| Row {
                id: format!("r{i}"),
                page: 0,
                kind: RowKind::Data,
                cells: cols.iter().zip(r.iter()).map(|((k, role), raw)| cell(k, *role, raw)).collect(),
            })
            .collect(),
        printed_total: None,
        opening_balance: None,
        words: None,
    }
}

pub fn cell(col: &str, role: Role, raw: &str) -> Cell {
    let value = if role.is_money() {
        simple_money(raw).map(|m| Value::Money { minor: m.minor_string(), scale: m.scale })
    } else if raw.is_empty() {
        None
    } else {
        Some(Value::Text { s: raw.into() })
    };
    Cell { col: col.into(), raw: raw.into(), value, crop_ref: None, reads: vec![], fix: None, ink: None }
}

pub fn simple_money(raw: &str) -> Option<Money> {
    let s: String = raw.chars().filter(|c| *c != ',').collect();
    if s.is_empty() {
        return None;
    }
    let (neg, s) = match s.strip_prefix('-') {
        Some(r) => (true, r.to_string()),
        None => (false, s),
    };
    let (i, f) = s.split_once('.').unwrap_or((&s, ""));
    if i.is_empty() || !i.bytes().all(|b| b.is_ascii_digit()) || !f.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let minor: i128 = format!("{i}{f}").parse().ok()?;
    Some(Money::new(if neg { -minor } else { minor }, f.len() as u8))
}

pub fn total(raw: &str, col: &str) -> PrintedTotal {
    let m = simple_money(raw);
    PrintedTotal { raw: raw.into(), minor: m.map(|m| m.minor_string()), scale: m.map_or(0, |m| m.scale), col: Some(col.into()), crop_ref: None }
}

pub fn doc(tables: Vec<Table>) -> Document {
    let mut d = Document::new(Source { sha256: "0".repeat(64), kind: SourceKind::Scan, pages: 1, locked: false, name: None }, Mode::Fast);
    d.tables = tables;
    recompute_summary(&mut d);
    d
}
