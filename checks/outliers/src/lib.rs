//! Amounts far larger than the rest of their column: an extra digit or a lost decimal
//! point ("35.13" read as "3513") makes one value tower over the others. Conservative:
//! at least 8 amounts, ≥ 100× the median and ≥ 10× the next largest. A warning: a real
//! large transfer is kept with one click ("keep the original").

use check_common::cell_money;
use linkme::distributed_slice;
use model::walk::cells_with;
use model::{CHECKS, Check, Document, Flag, Reason, Role};

pub struct Outliers;

#[distributed_slice(CHECKS)]
static OUTLIERS: &dyn Check = &Outliers;

static REASONS: &[Reason] = &[Reason {
    key: "out_large",
    ar: "المبلغ «{raw}» أكبر بكثير من بقية العمود (×{ratio} من الوسيط): هل هناك رقم زائد أو فاصلة مفقودة؟",
    en: "“{raw}” is far larger than the rest of the column (×{ratio} the median): an extra digit or a lost decimal point?",
}];

const MIN_VALUES: usize = 8;

impl Check for Outliers {
    fn id(&self) -> &'static str {
        "outliers"
    }
    fn reasons(&self) -> &'static [Reason] {
        REASONS
    }
    fn run(&self, doc: &Document) -> Vec<Flag> {
        let mut out = Vec::new();
        for t in &doc.tables {
            for c in t.columns.iter().filter(|c| matches!(c.role, Role::Amount | Role::Debit | Role::Credit)) {
                let roles = [c.role];
                let vals: Vec<_> = cells_with(std::slice::from_ref(t), &roles)
                    .filter(|v| v.column.key == c.key)
                    .filter_map(|v| cell_money(v.cell, c.cur.as_deref()).and_then(|m| m.rescale(6).ok()).filter(|m| m.minor != 0).map(|m| (v, m.minor.abs())))
                    .collect();
                if vals.len() < MIN_VALUES {
                    continue;
                }
                let mut sorted: Vec<i128> = vals.iter().map(|x| x.1).collect();
                sorted.sort_unstable();
                let median = sorted[sorted.len() / 2];
                let (top, next) = (sorted[sorted.len() - 1], sorted[sorted.len() - 2]);
                if median == 0 || top < 100 * median || top < 10 * next {
                    continue;
                }
                for (v, a) in vals.iter().filter(|x| x.1 == top) {
                    out.push(
                        Flag::new("outliers", "out_large")
                            .at(&v.cref())
                            .crop(v.cell.crop_ref.as_ref())
                            .arg("raw", model::walk::display_text(v.cell))
                            .arg("ratio", a / median)
                            .warn(),
                    );
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::Shape;
    use model::build::{doc, table};

    fn run(vals: &[&str]) -> Vec<Flag> {
        let rows: Vec<Vec<&str>> = vals.iter().map(|v| vec![*v]).collect();
        let rr: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
        Outliers.run(&doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Amount)], &rr)]))
    }

    #[test]
    fn lost_decimal_point() {
        let f = run(&["35.10", "12.00", "40.25", "3513", "18.75", "22.00", "9.99", "30.00", "27.50"]);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].cell.as_deref(), Some("t0/r3/a"));
        assert_eq!(f[0].severity, model::Severity::Warn);
    }

    #[test]
    fn spread_out_statements_are_silent() {
        assert!(run(&["35", "120", "40,000", "18", "250,000", "22", "9", "300", "27"]).is_empty(), "a big transfer next to another big one");
        assert!(run(&["35", "3513"]).is_empty(), "too few values to judge");
    }
}
