//! Amounts far larger than the rest of their column: an extra digit or a lost decimal
//! point ("35.13" read as "3513") makes a value tower over the others. Conservative:
//! at least 8 amounts; values ≥ 100× the median that stand ≥ 10× above the rest (up to a
//! tenth of the column, at least two, so two misreads in one column are both caught). A warning: a real
//! large transfer is kept with one click ("keep the original").

use check_common::cell_money;
use linkme::distributed_slice;
use model::walk::cells_with;
use model::{CHECKS, Check, Document, Flag, Reason, Role};

pub struct Outliers;

#[distributed_slice(CHECKS)]
static OUTLIERS: &dyn Check = &Outliers;

static REASONS: &[Reason] = &[
    Reason {
        key: "out_large",
        ar: "المبلغ «{raw}» أكبر بكثير من بقية العمود (×{ratio} من الوسيط): هل هناك رقم زائد أو فاصلة مفقودة؟",
        en: "“{raw}” is far larger than the rest of the column (×{ratio} the median): an extra digit or a lost decimal point?",
    },
    Reason {
        key: "out_many",
        ar: "في عمود «{column}» {n} مبالغ أكبر بكثير من البقية: راجع العمود كله (فاصلة عشرية مفقودة؟)",
        en: "Column “{column}” has {n} amounts far larger than the rest: check the whole column (lost decimal points?)",
    },
];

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
                let n = sorted.len();
                let median = sorted[n / 2];
                if median == 0 {
                    continue;
                }
                // The top k values (k up to a tenth of the column, and at least two even in
                // a short column) that stand ≥ 10× above everything below them; the largest
                // such k, so 3513 next to 35130 is caught too.
                let cap = (n / 10).max(2);
                let towers = |k: usize| sorted[n - k] >= 10 * sorted[n - k - 1] && sorted[n - k] >= 100 * median;
                let Some(k) = (1..n / 2).filter(|&k| towers(k)).max() else { continue };
                if k > cap {
                    // More towering values than one column should have misreads: not a few
                    // cells to check but the column (a lost decimal point all the way down?).
                    out.push(
                        Flag::new("outliers", "out_many")
                            .on_table(&t.id)
                            .arg("column", model::walk::header(c, model::Lang::Ar))
                            .arg("col", &c.key)
                            .arg("n", k)
                            .warn(),
                    );
                    continue;
                }
                let floor = sorted[n - k].max(100 * median);
                for (v, a) in vals.iter().filter(|x| x.1 >= floor) {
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
    fn more_than_one_outlier() {
        let mut v = vec!["35.10", "12.00", "40.25", "3513", "18.75", "22.00", "9.99", "30.00", "27.50", "35130"];
        v.extend(["15.00", "20.00", "11.00", "14.50", "19.00", "25.00", "31.00", "16.75", "21.00", "13.00"]);
        let f = run(&v);
        let at: Vec<_> = f.iter().filter_map(|f| f.cell.as_deref()).collect();
        assert_eq!(at, vec!["t0/r3/a", "t0/r9/a"]);
    }

    #[test]
    fn two_outliers_in_a_short_column() {
        // 9 rows: both misreads are caught (the cap used to be one below 20 rows).
        let f = run(&["35.10", "12.00", "40.25", "3513", "18.75", "22.00", "9.99", "35130", "27.50"]);
        let at: Vec<_> = f.iter().filter_map(|f| f.cell.as_deref()).collect();
        assert_eq!(at, vec!["t0/r3/a", "t0/r7/a"]);
    }

    #[test]
    fn too_many_misreads_flag_the_column() {
        // 10 values, 4 lost their decimal point: past the cap (2), so the column is flagged.
        let f = run(&["15.10", "12.00", "4025", "3513", "18.75", "22.00", "9.99", "3000", "2750", "15.00"]);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!((f[0].reason.as_str(), f[0].cell.as_deref(), f[0].severity.clone()), ("out_many", Some("t0"), model::Severity::Warn));
        assert_eq!(f[0].args["n"], "4");
    }

    #[test]
    fn spread_out_statements_are_silent() {
        assert!(run(&["35", "120", "4,000", "18", "2,500", "22", "900", "300", "27"]).is_empty(), "spread out, nothing towers");
        assert!(run(&["35", "3513"]).is_empty(), "too few values to judge");
    }
}
