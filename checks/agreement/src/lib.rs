//! Two readers must agree on every number they both read. In tables with no
//! running balance (totals only / no total) every OCR'd amount must have been
//! read twice: misreads that cancel out in a total cannot hide then.
//! An online reader is not one of the two: `checks/online` compares it and names it. An online
//! reading that agrees still counts as the second read.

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
];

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
}
