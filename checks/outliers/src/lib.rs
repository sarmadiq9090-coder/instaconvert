//! Amounts far larger than the rest of their column: an extra digit or a lost decimal
//! point ("35.13" read as "3513") makes a value tower over the others. Conservative:
//! at least 8 amounts; values ≥ 100× the median, in the group that stands ≥ 10× above the
//! rest (up to a tenth of the column, at least two, so two misreads in one column are both
//! caught; more than that is a question about the column). A warning: a real large transfer
//! is kept with one click ("keep the original").
//!
//! When about half the column lost its point the median sits among the inflated values and
//! nothing towers, so the printed form decides: `lost_points` compares the amounts printed
//! with no decimals to those printed with them. It lives here and not in `numbers` because
//! it needs the size of the amounts as well as their form, and it reads the value in effect,
//! so fixing the cells clears the flag.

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
    Reason {
        key: "out_lost_points",
        ar: "في عمود «{column}» {n} من {of} مبالغ بلا فاصلة عشرية (مثل «{raw}») وهي نحو ×{ratio} من البقية: هل سقطت الفاصلة؟ راجع العمود كله",
        en: "In column “{column}”, {n} of {of} amounts have no decimal point (such as “{raw}”) and are about ×{ratio} the others: was it lost? Check the whole column",
    },
];

const MIN_VALUES: usize = 8;
/// Each side of a split column, printed with and without decimals. Fewer than this (or a
/// side under a quarter of the column) is for the towers and `num_decimals_differ`, except
/// in a short column (sides of [`MIN_SHORT_SIDE`]) where the evidence is plain.
const MIN_SIDE: usize = 3;
/// Two and two in a column of four is still a column half wrong when the evidence is plain:
/// the column prints ".00", or every whole amount carries cents and is about 10^d × the rest.
const MIN_SHORT_SIDE: usize = 2;
/// 1 at the common scale amounts are compared at.
const COMMON_SCALE: u8 = 6;
const UNIT: i128 = 10i128.pow(COMMON_SCALE as u32);

/// The towering group in sorted amounts: the amounts from the returned floor up. The largest
/// such group, so 3513 next to 35130 is caught too. Only values ≥ 100× the median count, so
/// 1500 is caught over a median of 10 even when the 10× gap lies under a 500 beside it.
fn towering(sorted: &[i128]) -> Option<i128> {
    let n = sorted.len();
    let median = sorted[n / 2];
    if sorted[n - 1] < 100 * median {
        return None;
    }
    let k = (1..n / 2).filter(|&k| sorted[n - k] >= 10 * sorted[n - k - 1]).max()?;
    Some(sorted[n - k].max(100 * median))
}

fn upper_median(group: &[(i128, u8)]) -> i128 {
    let mut a: Vec<i128> = group.iter().map(|x| x.0).collect();
    a.sort_unstable();
    a[a.len() / 2]
}

/// About half the column printed with no decimals and about 10^d × the half printed with d
/// of them: (how many have none, how many times larger). Takes (amount at the common scale,
/// printed scale). A printer that drops ".00" also gives such a mix, with whole amounts that
/// may well be larger than the cents beside them, so the size alone does not decide: either
/// the column does print ".00" (nothing drops it), or most whole amounts end in digits that
/// are not round at d places (the cents that lost their point).
fn lost_points(vals: &[(i128, u8)]) -> Option<(usize, i128)> {
    let (whole, decimal): (Vec<_>, Vec<_>) = vals.iter().copied().partition(|x| x.1 == 0);
    let side = whole.len().min(decimal.len());
    if side < MIN_SHORT_SIDE || side * 4 < vals.len() {
        return None;
    }
    let mut counts = std::collections::BTreeMap::<u8, usize>::new();
    for (_, scale) in &decimal {
        *counts.entry(*scale).or_insert(0) += 1;
    }
    let d = counts.iter().max_by_key(|(_, n)| **n).map(|(scale, _)| *scale)?;
    let factor = 10i128.pow(u32::from(d));
    let ratio = upper_median(&whole) / upper_median(&decimal);
    if ratio < (factor / 3).max(10) {
        return None;
    }
    let prints_zero_cents = decimal.iter().any(|(a, _)| a % UNIT == 0);
    let with_cents = whole.iter().filter(|(a, _)| (a / UNIT) % factor != 0).count();
    let carries_cents = with_cents * 2 >= whole.len();
    if side < MIN_SIDE {
        // A short column: no majority to lean on, so only plain evidence. Fees next to a few
        // large amounts that happen not to be round are far more than 10^d apart.
        let plain = prints_zero_cents || (with_cents == whole.len() && ratio <= factor * 3);
        return plain.then_some((whole.len(), ratio));
    }
    (prints_zero_cents || carries_cents).then_some((whole.len(), ratio))
}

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
                    .filter_map(|v| {
                        let m = cell_money(v.cell, c.cur.as_deref())?;
                        let abs = m.rescale(COMMON_SCALE).ok()?.minor.abs();
                        (abs != 0).then_some((v, abs, m.scale))
                    })
                    .collect();
                let mut sorted: Vec<i128> = vals.iter().map(|x| x.1).collect();
                sorted.sort_unstable();
                let n = sorted.len();
                let floor = if n >= MIN_VALUES { towering(&sorted) } else { None };
                let above = floor.map_or(0, |f| sorted.iter().filter(|a| **a >= f).count());
                let column_flag = |reason: &str, n: usize| {
                    Flag::new("outliers", reason).on_table(&t.id).arg("column", model::walk::header(c, model::Lang::Ar)).arg("col", &c.key).arg("n", n).warn()
                };
                if above > (n / 10).max(2) {
                    // More towering values than one column should have misreads: not a few
                    // cells to check but the column (a lost decimal point all the way down?).
                    out.push(column_flag("out_many", above));
                    continue;
                }
                let shape: Vec<(i128, u8)> = vals.iter().map(|x| (x.1, x.2)).collect();
                if let Some((whole, ratio)) = lost_points(&shape) {
                    // The largest one, so the example shows the misread at its plainest.
                    let example = vals.iter().filter(|x| x.2 == 0).max_by_key(|x| x.1).map_or("", |x| model::walk::display_text(x.0.cell));
                    out.push(column_flag("out_lost_points", whole).arg("of", n).arg("raw", example).arg("ratio", ratio));
                    continue;
                }
                let Some(floor) = floor else { continue };
                let median = sorted[n / 2];
                for (v, a, _) in vals.iter().filter(|x| x.1 >= floor) {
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

    fn flagged_cells(f: &[Flag]) -> Vec<&str> {
        f.iter().filter_map(|f| f.cell.as_deref()).collect()
    }

    #[test]
    fn a_tower_with_a_smaller_one_below_it_is_caught() {
        // Median 10: 1500 is 150× the median, but the 10× gap sits under 500 (only 50×).
        let f = run(&["10", "10", "10", "10", "15", "10", "500", "10", "10", "1500"]);
        assert_eq!(flagged_cells(&f), vec!["t0/r9/a"], "{f:?}");
        assert_eq!(f[0].reason, "out_large");
        assert_eq!(f[0].args["ratio"], "150");
    }

    #[test]
    fn values_under_the_floor_do_not_count_as_many() {
        // Five values above the gap, but only two reach 100× the median: cells, not the column.
        let f = run(&["10", "10", "10", "10", "10", "10", "10", "10", "150", "300", "600", "1200", "2400"]);
        assert_eq!(flagged_cells(&f), vec!["t0/r11/a", "t0/r12/a"], "{f:?}");
        assert!(f.iter().all(|x| x.reason == "out_large"));
    }

    fn assert_lost_points(vals: &[&str], n: &str, ratio: &str) {
        let f = run(vals);
        assert_eq!(f.len(), 1, "{vals:?}: {f:?}");
        assert_eq!((f[0].reason.as_str(), f[0].cell.as_deref(), f[0].severity.clone()), ("out_lost_points", Some("t0"), model::Severity::Warn), "{vals:?}");
        assert_eq!((f[0].args["n"].as_str(), f[0].args["ratio"].as_str()), (n, ratio), "{vals:?}");
    }

    #[test]
    fn half_the_column_lost_its_decimal_point() {
        // The same amounts, every other row printed without its point.
        assert_lost_points(&["1250.00", "125000", "1250.00", "125000", "1250.00", "125000", "1250.00", "125000"], "4", "100");
        // Different amounts; the median sits inside the inflated half, so nothing "towers".
        assert_lost_points(&["1250.00", "125000", "340.50", "34050", "77.25", "7725", "980.00", "98000"], "4", "100");
        // No ".00" printed anywhere: the digits of the lost cents give it away.
        assert_lost_points(&["12.75", "1275", "34.50", "3450", "7.25", "725", "19.99", "1999", "41.10", "4110"], "5", "100");
        // A majority lost it, in a column too mixed for the decimal-places rule in `numbers`.
        assert_lost_points(&["125000", "340.50", "34050", "77.25", "7725", "980.00", "98000", "1250.00", "60025"], "5", "61");
        // Three decimals, and a short column: the printed form is evidence the size alone is not.
        assert_lost_points(&["1.250", "1250", "3.400", "3400", "2.750", "2750"], "3", "1000");
        // Two of four: the column prints ".00", or both whole amounts carry their lost cents.
        assert_lost_points(&["1250.00", "125000", "340.50", "34050"], "2", "100");
        assert_lost_points(&["12.75", "1275", "34.50", "3450"], "2", "100");
    }

    #[test]
    fn a_point_lost_in_a_tower_is_still_the_whole_column() {
        // 125000 towers over the median (725), yet four more lost their point with it.
        let f = run(&["9.99", "12.50", "20.00", "31.25", "725", "3450", "7725", "34050", "125000", "1250000", "45.00", "60.00"]);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].reason, "out_lost_points");
    }

    #[test]
    fn fixing_the_cells_clears_the_column_flag() {
        let vals = ["1250.00", "125000", "340.50", "34050", "77.25", "7725", "980.00", "98000"];
        let rows: Vec<Vec<&str>> = vals.iter().map(|v| vec![*v]).collect();
        let rr: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
        let mut d = doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Amount)], &rr)]);
        assert_eq!(Outliers.run(&d).len(), 1);
        let before = d.clone();
        Outliers.run(&d);
        assert_eq!(d, before, "checks never change values");
        for (i, fixed) in [(1, "1250.00"), (3, "340.50"), (5, "77.25"), (7, "980.00")] {
            let m = model::build::simple_money(fixed).unwrap();
            let value = model::Value::Money { minor: m.minor_string(), scale: m.scale };
            model::user_edit(&mut d, &format!("t0/r{i}/a"), fixed.into(), value).unwrap();
        }
        assert!(Outliers.run(&d).is_empty());
    }

    #[test]
    fn honest_mixed_columns_are_silent() {
        // Whole amounts next to cents, same size: a printer that drops ".00".
        assert!(run(&["120", "85.50", "300", "42.75", "95", "210.25", "150", "60.10"]).is_empty());
        // Round withdrawals next to small fees: far apart, but nothing was lost.
        assert!(run(&["2500", "12.75", "1000", "34.50", "500", "7.25", "750", "19.99"]).is_empty());
        // Every amount printed the same way, however far apart.
        assert!(run(&["1250.00", "125000.00", "340.50", "34050.00", "77.25", "7725.00", "980.00", "98000.00"]).is_empty());
        assert!(run(&["1250", "125000", "340", "34000", "77", "7700", "980", "98000"]).is_empty());
        // A few whole amounts among many decimals are not "half the column".
        assert!(
            run(&["1250.00", "125000", "340.50", "77.25", "980.00", "45.10", "60.00", "33.33", "71.40", "18.20", "25.00", "90.90", "12.50"])
                .iter()
                .all(|x| x.reason != "out_lost_points")
        );
        // Too few to judge.
        assert!(run(&["1250.00", "125000", "340.50"]).is_empty());
        // Short columns without plain evidence: round amounts, or far more than 100× apart.
        assert!(run(&["2500", "12.75", "1000", "34.50"]).is_empty());
        assert!(run(&["1,275", "3,450", "9.99", "4.50"]).is_empty());
        assert!(run(&["1250.00", "1500", "340.50", "2000"]).is_empty());
    }

    #[test]
    fn spread_out_statements_are_silent() {
        assert!(run(&["35", "120", "4,000", "18", "2,500", "22", "900", "300", "27"]).is_empty(), "spread out, nothing towers");
        assert!(run(&["35", "3513"]).is_empty(), "too few values to judge");
    }
}
