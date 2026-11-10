//! Printed total (totals_only tables). A mismatch is always flagged; when exactly
//! one alternative reading closes the gap it is offered as a suggestion, never applied.

use linkme::distributed_slice;
use model::walk::cells_with;
use model::{CHECKS, Check, Document, Flag, Money, Reason, Role, Shape, table_diff};
use numparse::{CurrencyRules, Sides, parse_amount_in};

pub struct Totals;

#[distributed_slice(CHECKS)]
static TOTALS: &dyn Check = &Totals;

static REASONS: &[Reason] = &[
    Reason {
        key: "tot_mismatch", ar: "مجموع المبالغ يختلف عن المجموع المطبوع بمقدار {diff}", en: "The amounts differ from the printed total by {diff}"
    },
    Reason { key: "tot_unreadable", ar: "تعذّرت قراءة المجموع المطبوع «{raw}»", en: "Could not read the printed total “{raw}”" },
    Reason { key: "tot_missing", ar: "لم يُعثر على المجموع المطبوع", en: "The printed total was not found" },
    Reason {
        key: "tot_suggest", ar: "قراءة بديلة «{alt}» تجعل المجموع مطابقًا", en: "The alternative reading “{alt}” makes the total match"
    },
    Reason {
        key: "tot_candidate",
        ar: "واحدة من {n} قراءات بديلة قد تجعل المجموع مطابقًا",
        en: "One of {n} alternative readings that could make the total match",
    },
];

impl Check for Totals {
    fn id(&self) -> &'static str {
        "totals"
    }
    fn reasons(&self) -> &'static [Reason] {
        REASONS
    }
    fn run(&self, doc: &Document) -> Vec<Flag> {
        let mut out = Vec::new();
        for t in doc.tables.iter().filter(|t| t.shape == Shape::TotalsOnly) {
            let Some(p) = &t.printed_total else {
                out.push(Flag::new("totals", "tot_missing").on_table(&t.id));
                continue;
            };
            if p.minor.is_none() {
                out.push(Flag::new("totals", "tot_unreadable").on_table(&t.id).arg("raw", &p.raw).crop(p.crop_ref.as_ref()));
                continue;
            }
            let Some(diff) = table_diff(t) else { continue }; // an unparsed amount: numbers flags it
            if diff.is_zero() {
                continue;
            }
            out.push(Flag::new("totals", "tot_mismatch").on_table(&t.id).arg("diff", diff).impact(diff.minor_string()).crop(p.crop_ref.as_ref()));
            let role = p.col.as_deref().and_then(|k| t.columns.iter().find(|c| c.key == k)).map_or(Role::Amount, |c| c.role);
            let mut cands = Vec::new();
            for v in cells_with(std::slice::from_ref(t), &[role]) {
                let Some(cur) = v.cell.effective().and_then(|x| x.money()) else { continue };
                let rules = CurrencyRules::for_code(v.column.cur.as_deref());
                let mut seen: Vec<Money> = Vec::new();
                for alt in v.cell.reads.iter().flat_map(|r| std::iter::once(&r.raw).chain(r.alts.iter())) {
                    // Read like the column (Dr/Cr by role); an unconfirmed letter is an issue: skipped.
                    let Ok(a) = parse_amount_in(alt, rules, Sides::column(role, false)) else { continue };
                    if !a.issues.is_empty() || seen.iter().any(|s| s.same_value(a.money)) {
                        continue;
                    }
                    if cur.checked_sub(a.money).is_ok_and(|d| d.same_value(diff)) {
                        seen.push(a.money);
                        // Shown like the printed cell ("845,000" → "865,000"), not as the reader wrote it.
                        // If the cell's shape cannot carry it, the reader's own clean reading is used.
                        let shown = numparse::format_like_in(model::walk::display_text(v.cell), a.money, role).unwrap_or_else(|| alt.to_string());
                        cands.push((v.cref(), v.cell.crop_ref.clone(), shown, a.money));
                    }
                }
            }
            let n = cands.len();
            for (r, crop, alt, m) in cands {
                let key = if n == 1 { "tot_suggest" } else { "tot_candidate" };
                out.push(
                    Flag::new("totals", key)
                        .at(&r)
                        .crop(crop.as_ref())
                        .arg("alt", &alt)
                        .arg("n", n)
                        .suggest(alt)
                        .arg("suggestion_minor", m.minor)
                        .arg("suggestion_scale", m.scale),
                );
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::build::{doc, table, total};
    use model::{CellRef, Decision, Read, State, apply_decision};

    #[test]
    fn mismatch_with_unique_repair() {
        let mut t = table("t0", Shape::TotalsOnly, &[("amount", Role::Amount)], &[&["100"], &["350"], &["50"]]);
        t.printed_total = Some(total("400", "amount"));
        // Reader saw 350, its runner-up was 250 (٢↔٣ style confusion).
        t.rows[1].cells[0].reads = vec![Read { reader: "a".into(), raw: "350".into(), p_min: 0.6, alts: vec!["250".into(), "380".into()] }];
        let mut d = doc(vec![t]);
        assert_eq!(d.summary.state, State::Mismatch);
        let mut flags = Totals.run(&d);
        let keys: Vec<_> = flags.iter().map(|f| f.reason.clone()).collect();
        assert_eq!(keys, vec!["tot_mismatch", "tot_suggest"]);
        assert_eq!(flags[1].suggestion.as_deref(), Some("250"));
        for (i, f) in flags.iter_mut().enumerate() {
            f.id = format!("f{i}");
        }
        d.flags = flags;
        // Nothing changed until the user accepts.
        assert_eq!(d.cell(&CellRef::new("t0", "r1", "amount")).unwrap().fix, None);
        apply_decision(&mut d, "f1", Decision::Accept).unwrap();
        apply_decision(&mut d, "f0", Decision::Keep).unwrap();
        assert_eq!(d.summary.state, State::Consistent);
        assert!(Totals.run(&d).is_empty());
    }

    fn suggestion(raws: &[&str], printed: &str, misread: usize, alts: &[&str], value: impl Fn(&str) -> Option<model::Value>) -> model::Flag {
        let rows: Vec<Vec<&str>> = raws.iter().map(|r| vec![*r]).collect();
        let rr: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
        let mut t = table("t0", Shape::TotalsOnly, &[("amount", Role::Amount)], &rr);
        for (c, raw) in t.rows.iter_mut().map(|r| &mut r.cells[0]).zip(raws) {
            if let Some(v) = value(raw) {
                c.value = Some(v);
            }
        }
        t.rows[misread].cells[0].reads =
            vec![Read { reader: "a".into(), raw: raws[misread].into(), p_min: 0.6, alts: alts.iter().map(|s| s.to_string()).collect() }];
        let mut p = total(printed, "amount");
        if let Some(model::Value::Money { minor, scale }) = value(printed) {
            p.minor = Some(minor);
            p.scale = scale;
        }
        t.printed_total = Some(p);
        Totals.run(&doc(vec![t])).into_iter().find(|f| f.reason == "tot_suggest").expect("a suggestion")
    }

    #[test]
    fn suggestion_keeps_the_printed_format() {
        let f = suggestion(&["100,000", "845,000"], "965,000", 1, &["865000"], |_| None);
        assert_eq!(f.suggestion.as_deref(), Some("865,000"), "grouping as printed, not as the reader wrote it");
        assert_eq!((f.args["suggestion_minor"].as_str(), f.args["suggestion_scale"].as_str()), ("865000", "0"));
        // Arabic-Indic digits with ٬ ٫.
        let indic = |r: &str| match r {
            "١٠٠٬٠٠٠٫٥٠" => Some(model::Value::Money { minor: "10000050".into(), scale: 2 }),
            "٨٤٥٬٠٠٠٫٠٠" => Some(model::Value::Money { minor: "84500000".into(), scale: 2 }),
            "٩٦٥٬٠٠٠٫٥٠" => Some(model::Value::Money { minor: "96500050".into(), scale: 2 }),
            _ => None,
        };
        let f = suggestion(&["١٠٠٬٠٠٠٫٥٠", "٨٤٥٬٠٠٠٫٠٠"], "٩٦٥٬٠٠٠٫٥٠", 1, &["865000.00"], indic);
        assert_eq!(f.suggestion.as_deref(), Some("٨٦٥٬٠٠٠٫٠٠"));
        // Negative in parentheses.
        let neg = |r: &str| match r {
            "(845,000)" => Some(model::Value::Money { minor: "-845000".into(), scale: 0 }),
            _ => None,
        };
        let f = suggestion(&["100,000", "(845,000)"], "-765,000", 1, &["-865000"], neg);
        assert_eq!(f.suggestion.as_deref(), Some("(865,000)"));
    }

    fn signed(role: Role, raws: &[&str], printed: &str) -> model::Document {
        let rows: Vec<Vec<&str>> = raws.iter().map(|r| vec![*r]).collect();
        let rr: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
        let mut t = table("t0", Shape::TotalsOnly, &[("amount", role)], &rr);
        let read = |s: &str, letters| parse_amount_in(s, CurrencyRules { decimals: 2 }, Sides::column(role, letters)).unwrap().money;
        for c in t.rows.iter_mut().map(|r| &mut r.cells[0]) {
            let m = read(&c.raw, true);
            c.value = Some(model::Value::Money { minor: m.minor_string(), scale: m.scale });
        }
        let p = read(printed, false);
        t.printed_total =
            Some(model::PrintedTotal { raw: printed.into(), minor: Some(p.minor_string()), scale: p.scale, col: Some("amount".into()), crop_ref: None });
        doc(vec![t])
    }

    #[test]
    fn dr_cr_markers_sum_by_side() {
        // A signed amount column: Cr adds, Dr subtracts.
        let d = signed(Role::Amount, &["1,500.00 Cr", "500.00 Dr", "٢٠٠٫٠٠ دائن"], "1,200.00 Cr");
        assert!(Totals.run(&d).is_empty());
        assert_eq!(d.summary.state, State::Consistent);
        // A debit column: every amount (and its total) is positive.
        let d = signed(Role::Debit, &["500 Dr", "٢٥٠ مدين", "250"], "1,000 Dr");
        assert!(Totals.run(&d).is_empty());
        assert_eq!(d.summary.state, State::Consistent);
        // Read the signed way, a debit total would not match: the side matters.
        let d = signed(Role::Amount, &["500 Dr", "250 Dr"], "750 Cr");
        assert_eq!(d.summary.state, State::Mismatch);
    }

    #[test]
    fn dr_cr_alternative_reading_keeps_the_marker() {
        let mut d = signed(Role::Debit, &["100 Dr", "350 Dr"], "400 Dr");
        d.tables[0].rows[1].cells[0].reads = vec![Read { reader: "a".into(), raw: "350 Dr".into(), p_min: 0.6, alts: vec!["300 Cr".into(), "300 Dr".into()] }];
        let f: Vec<_> = Totals.run(&d).into_iter().filter(|f| f.reason == "tot_suggest").collect();
        assert_eq!(f.len(), 1, "300 Cr is the other side in a debit column: no candidate");
        assert_eq!(f[0].suggestion.as_deref(), Some("300 Dr"));
    }
}
