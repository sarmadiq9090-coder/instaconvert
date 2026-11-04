//! Printed total (totals_only tables). A mismatch is always flagged; when exactly
//! one alternative reading closes the gap it is offered as a suggestion, never applied.

use linkme::distributed_slice;
use model::walk::cells_with;
use model::{CHECKS, Check, Document, Flag, Money, Reason, Role, Shape, table_diff};
use numparse::{CurrencyRules, parse_amount};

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
                    let Ok(a) = parse_amount(alt, rules) else { continue };
                    if !a.issues.is_empty() || seen.iter().any(|s| s.same_value(a.money)) {
                        continue;
                    }
                    if cur.checked_sub(a.money).is_ok_and(|d| d.same_value(diff)) {
                        seen.push(a.money);
                        cands.push((v.cref(), v.cell.crop_ref.clone(), alt.clone(), a.money));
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
}
