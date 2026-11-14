//! Two readers must agree on every number they both read. In tables with no
//! running balance (totals only / no total) every OCR'd amount must have been
//! read twice: misreads that cancel out in a total cannot hide then.
//! An online reader is not one of the two: `checks/online` compares it and names it. An online
//! reading that agrees still counts as the second read.
//!
//! `agr_ink_unread`: an OCR cell whose ink the pipeline recorded (`Cell::ink`), yet every reader
//! returned nothing. Without this flag an inked debit, date or serial would be taken for a blank
//! cell (INDIC_APP_V5 silent-cell diagnosis, D-064).

use linkme::distributed_slice;
use model::walk::cells_with;
use model::{CHECKS, Check, Document, Flag, Reason, Role, Shape};
use numparse::{CurrencyRules, digit_value, parse_amount};

pub struct Agreement;

#[distributed_slice(CHECKS)]
static AGREEMENT: &dyn Check = &Agreement;

/// Below this minimum character probability a lone OCR read is flagged.
/// Calibrated on the synthetic corpus (bench/calib); the gate checks it.
pub const TAU: f32 = 0.90;

/// Readers whose output is the document's own text layer (not OCR).
pub fn is_text_layer(reader: &str) -> bool {
    reader.starts_with("text-layer")
}

static REASONS: &[Reason] = &[
    Reason { key: "agr_disagree", ar: "القارئان مختلفان: «{a}» و«{b}»", en: "The two readers disagree: “{a}” and “{b}”" },
    Reason { key: "agr_single", ar: "قرأ هذا الرقمَ قارئ واحد فقط", en: "Only one reader read this number" },
    Reason { key: "agr_low_conf", ar: "القراءة غير واضحة «{a}»", en: "Unclear reading “{a}”" },
    Reason {
        key: "agr_ink_unread",
        ar: "في الخلية حبر، لكن لم يقرأ منها أيّ قارئ شيئًا؛ قد يكون فيها رقم، فقارنها بالأصل",
        en: "The cell shows ink, but no reader read anything from it; it may hold a number, so compare it with the original",
    },
];

/// Roles whose cells hold a number, a date or a serial: ink there that no reader read is a question.
const INKED_ROLES: [Role; 9] = [Role::Amount, Role::Debit, Role::Credit, Role::Balance, Role::UnitPrice, Role::Tax, Role::Quantity, Role::Serial, Role::Date];

/// Padding `layout::tight_ink` puts around the ink on each side.
const INK_PAD: u32 = 3;

/// Below this ink height (pixels, padding off) the ink is a speck or a stroke, not a printed digit
/// (a dot of dust, a dash "-", a rule fragment): `agr_ink_unread` does not ask about it. A 6 pt
/// digit scanned at 150 dpi is about 9 px tall, Arabic-Indic «٠» about half that.
const MIN_GLYPH_H: u32 = 5;

/// Height of the ink with the padding off.
fn ink_height(ink: [u32; 4]) -> u32 {
    ink[3].saturating_sub(2 * INK_PAD)
}

/// Digits only, as ASCII (so "١٢٣" and "123" agree; separators are ignored).
fn digits(s: &str) -> String {
    s.chars().filter_map(digit_value).map(|(d, _)| char::from(b'0' + d)).collect()
}

fn same(role: Role, a: &str, b: &str, rules: CurrencyRules) -> bool {
    if role.is_money() {
        match (parse_amount(a, rules), parse_amount(b, rules)) {
            (Ok(x), Ok(y)) => x.money.same_value(y.money),
            (Err(_), Err(_)) => digits(a) == digits(b),
            _ => false,
        }
    } else {
        digits(a) == digits(b) && !digits(a).is_empty() || a.trim() == b.trim()
    }
}

/// Characters at positions where the two digit strings differ (for the monospace hint).
fn confusable(a: &str, b: &str) -> Vec<String> {
    let (x, y): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if x.len() != y.len() {
        return vec![];
    }
    let mut v: Vec<String> = Vec::new();
    for (p, q) in x.iter().zip(&y) {
        if p != q {
            for c in [p, q] {
                if !v.contains(&c.to_string()) {
                    v.push(c.to_string());
                }
            }
        }
    }
    v
}

impl Check for Agreement {
    fn id(&self) -> &'static str {
        "agreement"
    }
    fn reasons(&self) -> &'static [Reason] {
        REASONS
    }
    fn run(&self, doc: &Document) -> Vec<Flag> {
        let mut out = Vec::new();
        let roles = [Role::Amount, Role::Debit, Role::Credit, Role::Balance, Role::Serial, Role::Date];
        for v in cells_with(&doc.tables, &roles) {
            let online = |r: &&model::Read| r.reader.starts_with("online-");
            let online_reads: Vec<&model::Read> = v.cell.reads.iter().filter(online).collect();
            let reads: Vec<&model::Read> = v.cell.reads.iter().filter(|r| !online(r)).collect();
            if reads.is_empty() || reads.iter().any(|r| is_text_layer(&r.reader)) {
                continue;
            }
            if v.cell.raw.trim().is_empty() && reads.iter().all(|r| r.raw.trim().is_empty()) {
                continue;
            }
            let rules = CurrencyRules::for_code(v.column.cur.as_deref());
            let f = |k: &str| Flag::new("agreement", k).at(&v.cref()).crop(v.cell.crop_ref.as_ref());
            let first = reads[0];
            if let Some(other) = reads[1..].iter().find(|r| !same(v.column.role, &first.raw, &r.raw, rules)) {
                let mut fl = f("agr_disagree").arg("a", &first.raw).arg("b", &other.raw);
                fl.confusable = confusable(&first.raw, &other.raw);
                out.push(fl);
                continue;
            }
            if reads.len() >= 2 || online_reads.iter().any(|r| same(v.column.role, &first.raw, &r.raw, rules)) {
                continue; // agreed
            }
            let needs_two = v.column.role.is_money() && v.table.shape != Shape::Balance;
            if needs_two {
                out.push(f("agr_single").arg("a", &first.raw));
            } else if first.p_min < TAU {
                out.push(f("agr_low_conf").arg("a", &first.raw));
            }
        }
        // Ink that no reader read: every OCR read empty, or no read at all (the readers failed).
        for v in cells_with(&doc.tables, &INKED_ROLES) {
            let c = v.cell;
            let read = |r: &model::Read| is_text_layer(&r.reader) || !r.raw.trim().is_empty();
            let inked = c.ink.is_some_and(|ink| ink_height(ink) >= MIN_GLYPH_H);
            if !inked || c.fix.is_some() || !c.raw.trim().is_empty() || c.reads.iter().any(read) {
                continue;
            }
            out.push(Flag::new("agreement", "agr_ink_unread").at(&v.cref()).crop(c.crop_ref.as_ref()).warn());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::Read;
    use model::build::{doc, table};

    fn rd(reader: &str, raw: &str, p: f32) -> Read {
        Read { reader: reader.into(), raw: raw.into(), p_min: p, alts: vec![] }
    }

    #[test]
    fn rules() {
        let mut t = table("t0", Shape::TotalsOnly, &[("a", Role::Amount)], &[&["1,000"], &["350"], &["70"], &["9"]]);
        t.rows[0].cells[0].reads = vec![rd("A", "1,000", 0.99), rd("B", "1000", 0.95)];
        t.rows[1].cells[0].reads = vec![rd("A", "350", 0.99), rd("B", "250", 0.95)];
        t.rows[2].cells[0].reads = vec![rd("A", "70", 0.99)];
        t.rows[3].cells[0].reads = vec![rd("text-layer", "9", 1.0)];
        let f = Agreement.run(&doc(vec![t]));
        let got: Vec<_> = f.iter().map(|f| (f.cell.clone().unwrap(), f.reason.clone())).collect();
        assert_eq!(got, vec![("t0/r1/a".into(), "agr_disagree".into()), ("t0/r2/a".into(), "agr_single".into())]);
        assert_eq!(f[0].confusable, vec!["3", "2"]);
    }

    /// One OCR cell read by both Indic readers, in a one-row table of `role`.
    fn one_cell(role: Role, a: &str, b: &str, ink: Option<[u32; 4]>) -> Vec<String> {
        let mut t = table("t0", Shape::Balance, &[("c", role)], &[&[""]]);
        let c = &mut t.rows[0].cells[0];
        c.raw = a.into();
        c.reads = vec![rd("indic-crnn@v1", a, 0.9), rd("indic-knn@v1", b, 0.8)];
        c.ink = ink;
        Agreement.run(&doc(vec![t])).into_iter().map(|f| f.reason).collect()
    }

    fn user_fix() -> model::Fix {
        model::Fix { original: String::new(), value: model::Value::Text { s: String::new() }, raw: String::new(), reason: "x".into(), by: model::FixBy::User }
    }

    #[test]
    fn ink_that_no_reader_read_is_flagged_in_every_numeric_role() {
        let ink = Some([4, 4, 60, 24]);
        for role in INKED_ROLES {
            assert_eq!(one_cell(role, "", "", ink), vec!["agr_ink_unread"], "{role:?}");
        }
        assert!(one_cell(Role::Details, "", "", ink).is_empty(), "text columns are not asked about");
        // The readers failed (no read at all) on an inked cell: still a question.
        let mut t = table("t0", Shape::Balance, &[("d", Role::Debit)], &[&[""]]);
        t.rows[0].cells[0].ink = ink;
        let f = Agreement.run(&doc(vec![t]));
        assert_eq!(f.len(), 1);
        assert_eq!((f[0].reason.as_str(), f[0].severity.clone(), f[0].cell.as_deref()), ("agr_ink_unread", model::Severity::Warn, Some("t0/r0/d")));
    }

    #[test]
    fn a_blank_cell_a_speck_and_a_text_layer_cell_stay_quiet() {
        assert!(one_cell(Role::Debit, "", "", None).is_empty(), "no ink: a blank cell");
        assert!(one_cell(Role::Debit, "", "", Some([30, 10, 9, 9])).is_empty(), "a 3 px speck");
        assert!(one_cell(Role::Date, "", "", Some([0, 0, 57, 8])).is_empty(), "a 2 px stroke");
        assert_eq!(one_cell(Role::Debit, "", "", Some([30, 10, 9, 11])), vec!["agr_ink_unread"], "5 px of ink");
        let mut t = table("t0", Shape::Balance, &[("d", Role::Debit)], &[&[""]]);
        t.rows[0].cells[0].reads = vec![rd("text-layer-ink", "", 0.0)];
        t.rows[0].cells[0].ink = Some([4, 4, 60, 24]);
        assert!(Agreement.run(&doc(vec![t])).is_empty(), "text layers are the number check's");
        // A cell the user decided is theirs.
        let mut t = table("t0", Shape::Balance, &[("d", Role::Debit)], &[&[""]]);
        t.rows[0].cells[0].ink = Some([4, 4, 60, 24]);
        t.rows[0].cells[0].fix = Some(user_fix());
        assert!(Agreement.run(&doc(vec![t])).is_empty());
    }
}
