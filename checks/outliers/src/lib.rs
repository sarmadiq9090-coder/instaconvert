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
//! so fixing the cells clears the flag. Where putting the point back is plain (the amounts
//! printed with one agree on how many places, and this amount carries its lost cents or the
//! column prints ".00", and put back it sits among the others) each such cell gets its own
//! warning with the point back as a suggestion; the original is kept by `apply_decision`.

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
    Reason {
        key: "out_lost_point",
        ar: "«{raw}» بلا فاصلة عشرية، وبقية العمود بـ{d} مراتب عشرية: هل هو «{fix}»؟",
        en: "“{raw}” has no decimal point while the rest of the column has {d} decimal places: is it “{fix}”?",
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
    if sorted[n - 1] < median.saturating_mul(100) {
        return None;
    }
    let k = (1..n / 2).filter(|&k| sorted[n - k] >= 10 * sorted[n - k - 1]).max()?;
    Some(sorted[n - k].max(median.saturating_mul(100)))
}

/// One amount of a column: at the common scale, its printed scale, and whether it is written
/// with thousands separators in their place ("1,275"), which a lost point does not leave.
#[derive(Clone, Copy)]
struct Amount {
    abs: i128,
    scale: u8,
    grouped: bool,
}

/// A digit, Western or Arabic-Indic (either form).
fn digit(c: char) -> bool {
    c.is_ascii_digit() || ('\u{660}'..='\u{669}').contains(&c) || ('\u{6F0}'..='\u{6F9}').contains(&c)
}

/// The integer digits of `raw`, printed with `scale` decimal places, are split into thousands
/// groups: 1 to 3 digits, then groups of exactly three, each after one separator.
fn properly_grouped(raw: &str, scale: u8) -> bool {
    let (Some(a), Some(b)) = (raw.find(digit), raw.rfind(digit)) else { return false };
    let mut body: Vec<char> = raw[a..b + raw[b..].chars().next().map_or(0, char::len_utf8)].chars().collect();
    if scale > 0 {
        // The decimals and their mark.
        let cut = usize::from(scale) + 1;
        if body.len() <= cut || !body[body.len() - cut + 1..].iter().all(|c| digit(*c)) {
            return false;
        }
        body.truncate(body.len() - cut);
    }
    let mut runs = Vec::new();
    let mut run = 0usize;
    let mut prev_digit = true;
    for c in body {
        if digit(c) {
            run += 1;
            prev_digit = true;
        } else if prev_digit && matches!(c, ',' | '\u{66C}' | '.' | ' ' | '\u{A0}' | '\u{202F}' | '\'' | '\u{2019}') {
            runs.push(run);
            run = 0;
            prev_digit = false;
        } else {
            return false;
        }
    }
    runs.push(run);
    runs.len() > 1 && (1..=3).contains(&runs[0]) && runs[1..].iter().all(|r| *r == 3)
}

/// A column about half of which lost its point.
struct LostPoints {
    /// How many amounts are printed with no decimals.
    whole: usize,
    /// How many times larger they are than the others (upper medians).
    ratio: i128,
    /// The decimal places of the amounts printed with them, when they all agree.
    places: Option<u8>,
    /// Some amount printed with decimals is whole (".00"): the printer never drops them.
    prints_zero_cents: bool,
    /// The amounts printed with decimals, smallest and largest.
    range: (i128, i128),
}

impl LostPoints {
    /// The amount with its point back, where that is plain; `None` for a guess.
    fn point_back(&self, a: Amount) -> Option<u8> {
        let d = self.places?;
        let factor = 10i128.pow(u32::from(d));
        // A lost point never leaves a thousands separator, whatever the column prints.
        if a.scale != 0 || a.grouped {
            return None;
        }
        let carries_cents = (a.abs / UNIT) % factor != 0;
        let back = a.abs / factor;
        let among = back.checked_mul(10)? >= self.range.0 && back <= self.range.1.checked_mul(10)?;
        ((self.prints_zero_cents || carries_cents) && among).then_some(d)
    }
}

fn upper_median(group: &[Amount]) -> i128 {
    let mut a: Vec<i128> = group.iter().map(|x| x.abs).collect();
    a.sort_unstable();
    a[a.len() / 2]
}

/// About half the column printed with no decimals and about 10^d × the half printed with d
/// of them. A printer that drops ".00" also gives such a mix, with whole amounts that may well
/// be larger than the cents beside them, so the size alone does not decide: either the column
/// does print ".00" (nothing drops it), or most whole amounts end in digits that are not round
/// at d places (the cents that lost their point). A whole amount with thousands separators in
/// their place ("1,275") is left out: a lost point never leaves one. Unless the amounts printed
/// with a point are grouped too ("1,250.00" beside "125,000"): where the column writes every
/// amount grouped, the separators say nothing about which amounts lost their point.
fn lost_points(vals: &[Amount]) -> Option<LostPoints> {
    let large: Vec<_> = vals.iter().filter(|x| x.scale != 0 && x.abs >= 1000 * UNIT).collect();
    let column_groups = !large.is_empty() && large.iter().filter(|x| x.grouped).count() * 2 >= large.len();
    let (whole, decimal): (Vec<_>, Vec<_>) = vals.iter().copied().filter(|x| x.scale != 0 || !x.grouped || column_groups).partition(|x| x.scale == 0);
    let side = whole.len().min(decimal.len());
    if side < MIN_SHORT_SIDE || side * 4 < vals.len() {
        return None;
    }
    let mut counts = std::collections::BTreeMap::<u8, usize>::new();
    for x in &decimal {
        *counts.entry(x.scale).or_insert(0) += 1;
    }
    let d = counts.iter().max_by_key(|(_, n)| **n).map(|(scale, _)| *scale)?;
    let factor = 10i128.pow(u32::from(d));
    let ratio = upper_median(&whole) / upper_median(&decimal);
    if ratio < (factor / 3).max(10) {
        return None;
    }
    let prints_zero_cents = decimal.iter().any(|x| x.abs % UNIT == 0);
    let with_cents = whole.iter().filter(|x| (x.abs / UNIT) % factor != 0).count();
    let carries_cents = with_cents * 2 >= whole.len();
    let plain = if side < MIN_SIDE {
        // A short column: no majority to lean on, so only plain evidence. Fees next to a few
        // large amounts that happen not to be round are far more than 10^d apart.
        prints_zero_cents || (with_cents == whole.len() && ratio <= factor * 3)
    } else {
        prints_zero_cents || carries_cents
    };
    let range = (decimal.iter().map(|x| x.abs).min()?, decimal.iter().map(|x| x.abs).max()?);
    let places = (counts.len() == 1).then_some(d);
    plain.then_some(LostPoints { whole: whole.len(), ratio, places, prints_zero_cents, range })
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
                        (abs != 0).then_some((v, abs, m))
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
                let shape: Vec<Amount> = vals
                    .iter()
                    .map(|x| Amount { abs: x.1, scale: x.2.scale, grouped: properly_grouped(model::walk::display_text(x.0.cell), x.2.scale) })
                    .collect();
                if let Some(lost) = lost_points(&shape) {
                    // The largest one, so the example shows the misread at its plainest.
                    let example = vals.iter().filter(|x| x.2.scale == 0).max_by_key(|x| x.1).map_or("", |x| model::walk::display_text(x.0.cell));
                    out.push(column_flag("out_lost_points", lost.whole).arg("of", n).arg("raw", example).arg("ratio", lost.ratio));
                    for ((v, _, m), a) in vals.iter().zip(&shape) {
                        let Some(d) = lost.point_back(*a) else { continue };
                        let back = model::Money::new(m.minor, d);
                        // In the cell's own digits and marks; none if it would not read back.
                        let Some(text) = numparse::format_like_in(model::walk::display_text(v.cell), back, c.role) else { continue };
                        out.push(
                            Flag::new("outliers", "out_lost_point")
                                .at(&v.cref())
                                .crop(v.cell.crop_ref.as_ref())
                                .arg("raw", model::walk::display_text(v.cell))
                                .arg("d", d)
                                .arg("fix", &text)
                                .suggest(text)
                                .arg("suggestion_minor", back.minor)
                                .arg("suggestion_scale", back.scale)
                                .warn(),
                        );
                    }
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
    fn thousands_groups() {
        for raw in ["1,275", "12,500", "1,250,000", "٢٬١٢٥", "-1,275", "1 275", "1.275", "IQD 4,380"] {
            assert!(properly_grouped(raw, 0), "{raw}");
        }
        for raw in ["1275", "12,75", "1,25050", "1,2750", "12.75", "1,,275", ",275", ""] {
            assert!(!properly_grouped(raw, 0), "{raw}");
        }
        for raw in ["1,250.00", "١٬٢٥٠٫٠٠", "12,345.5", "IQD 1,250.000"] {
            let scale = raw.rsplit(['.', '٫']).next().unwrap().chars().filter(|c| digit(*c)).count() as u8;
            assert!(properly_grouped(raw, scale), "{raw}");
        }
        for (raw, scale) in [("1250.00", 2), ("12.50", 2), ("1,25.00", 2), ("50", 2)] {
            assert!(!properly_grouped(raw, scale), "{raw}");
        }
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
        let f: Vec<Flag> = run(vals).into_iter().filter(|x| x.reason != "out_lost_point").collect();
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
        // One column flag, and no tower beside it: put back, 125000 and 1250000 would still
        // tower over the amounts with a point, so only the four that fit get a suggestion.
        let reasons: Vec<_> = f.iter().map(|x| (x.reason.as_str(), x.cell.as_deref().unwrap_or(""))).collect();
        assert_eq!(
            reasons,
            vec![
                ("out_lost_points", "t0"),
                ("out_lost_point", "t0/r4/a"),
                ("out_lost_point", "t0/r5/a"),
                ("out_lost_point", "t0/r6/a"),
                ("out_lost_point", "t0/r7/a")
            ]
        );
    }

    #[test]
    fn fixing_the_cells_clears_the_column_flag() {
        let vals = ["1250.00", "125000", "340.50", "34050", "77.25", "7725", "980.00", "98000"];
        let rows: Vec<Vec<&str>> = vals.iter().map(|v| vec![*v]).collect();
        let rr: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
        let mut d = doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Amount)], &rr)]);
        assert_eq!(Outliers.run(&d).iter().filter(|x| x.reason == "out_lost_points").count(), 1);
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

    fn cell_fixes(f: &[Flag]) -> Vec<(&str, &str, &str, &str)> {
        f.iter()
            .filter(|x| x.reason == "out_lost_point")
            .map(|x| {
                (
                    x.cell.as_deref().unwrap_or(""),
                    x.suggestion.as_deref().unwrap_or(""),
                    x.args["suggestion_minor"].as_str(),
                    x.args["suggestion_scale"].as_str(),
                )
            })
            .collect()
    }

    #[test]
    fn the_point_is_suggested_back_where_the_column_is_plain() {
        // The column prints ".00": every whole amount lost its point, put back at two places.
        let f = run(&["1250.00", "125000", "340.50", "34050", "77.25", "7725", "980.00", "98000"]);
        assert_eq!(f.iter().filter(|x| x.reason == "out_lost_points").count(), 1, "{f:?}");
        let want = vec![
            ("t0/r1/a", "1250.00", "125000", "2"),
            ("t0/r3/a", "340.50", "34050", "2"),
            ("t0/r5/a", "77.25", "7725", "2"),
            ("t0/r7/a", "980.00", "98000", "2"),
        ];
        assert_eq!(cell_fixes(&f), want);
        assert!(f.iter().all(|x| x.severity == model::Severity::Warn));
        // Cents in the digits, a short column, Arabic-Indic digits: the same.
        let f = run(&["12.50", "1250", "8.75", "875", "23.40", "2340"]);
        assert_eq!(cell_fixes(&f), vec![("t0/r1/a", "12.50", "1250", "2"), ("t0/r3/a", "8.75", "875", "2"), ("t0/r5/a", "23.40", "2340", "2")]);
        let f = run(&["١٢٫٥٠", "١٢٥٠", "٨٫٧٥", "٨٧٥"]);
        assert_eq!(cell_fixes(&f), vec![("t0/r1/a", "١٢٫٥٠", "1250", "2"), ("t0/r3/a", "٨٫٧٥", "875", "2")]);
        let f = run(&["1.250", "1250", "3.400", "3400", "2.750", "2750"]);
        assert_eq!(cell_fixes(&f).iter().map(|x| x.1).collect::<Vec<_>>(), vec!["1.250", "3.400", "2.750"]);
    }

    #[test]
    fn no_suggestion_where_the_point_back_is_a_guess() {
        // A round whole amount where the column never prints ".00" may be honest (2000): the
        // column flag asks, but only the amounts carrying their lost cents get a suggestion.
        let f = run(&["12.75", "1275", "34.50", "3450", "7.25", "725", "19.99", "2000", "41.10", "4110"]);
        assert!(f.iter().any(|x| x.reason == "out_lost_points"), "{f:?}");
        assert_eq!(cell_fixes(&f).iter().map(|x| x.0).collect::<Vec<_>>(), vec!["t0/r1/a", "t0/r3/a", "t0/r5/a", "t0/r9/a"]);
        // The amounts with a point disagree on how many places: where would it go back?
        let f = run(&["12.5", "1250", "8.75", "875", "23.4", "2340", "5.10", "510"]);
        assert!(f.iter().any(|x| x.reason == "out_lost_points"), "{f:?}");
        assert!(cell_fixes(&f).is_empty(), "{f:?}");
        // Put back, the amount would still tower over every amount printed with its point.
        let f = run(&["9.99", "12.50", "20.00", "31.25", "725", "3450", "7725", "34050", "125000", "1250000", "45.00", "60.00"]);
        let at: Vec<_> = cell_fixes(&f).iter().map(|x| x.0).collect();
        assert!(!at.contains(&"t0/r9/a"), "{f:?}");
    }

    #[test]
    fn accepting_the_suggestions_clears_the_column_and_keeps_the_originals() {
        let vals = ["12.50", "1250", "8.75", "875", "23.40", "2340"];
        let rows: Vec<Vec<&str>> = vals.iter().map(|v| vec![*v]).collect();
        let rr: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
        let mut d = doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Amount)], &rr)]);
        d.flags = Outliers.run(&d);
        for (i, f) in d.flags.iter_mut().enumerate() {
            f.id = format!("f{i}");
        }
        let ids: Vec<String> = d.flags.iter().filter(|f| f.suggestion.is_some()).map(|f| f.id.clone()).collect();
        assert_eq!(ids.len(), 3);
        for id in ids {
            model::apply_decision(&mut d, &id, model::Decision::Accept).unwrap();
        }
        assert!(Outliers.run(&d).is_empty(), "{:?}", Outliers.run(&d));
        let fix = d.tables[0].rows[1].cells[0].fix.as_ref().unwrap();
        assert_eq!((fix.original.as_str(), fix.raw.as_str()), ("1250", "12.50"));
    }

    #[test]
    fn grouped_whole_amounts_are_not_lost_cents() {
        // "1,275" beside "12.75": a lost point leaves no thousands separator three digits
        // from the end, so these are whole amounts, not cents that lost their point.
        assert!(run(&["1,275", "3,450", "2,125", "4,380", "9.99", "4.50", "12.75", "7.25"]).is_empty());
        assert!(run(&["٢٬١٢٥", "٣٬٤٥٠", "٩٫٩٩", "٤٫٥٠", "١٬٢٧٥", "٤٬٣٨٠", "١٢٫٧٥", "٧٫٢٥"]).is_empty());
        // Even where the column prints ".00" (9.00), which otherwise makes every whole amount
        // suspect: no column flag and no suggestion.
        assert!(run(&["1,275", "3,450", "2,125", "4,380", "9.00", "4.50", "12.75", "7.25"]).is_empty());
        // A column that groups every amount, those with a point too: still asked about, but a
        // grouped amount never gets the point put back.
        let f = run(&["1,250.00", "125,000", "3,400.50", "340,050", "7,700.25", "770,025", "9,800.00", "980,000"]);
        assert!(f.iter().any(|x| x.reason == "out_lost_points"), "{f:?}");
        assert!(cell_fixes(&f).is_empty(), "{f:?}");
        // The same amounts with no separator are still asked about.
        assert!(run(&["1275", "3450", "2125", "4380", "9.99", "4.50", "12.75", "7.25"]).iter().any(|x| x.reason == "out_lost_points"));
    }

    #[test]
    fn mixed_magnitude_ledgers_are_silent() {
        // Fives and five thousands, all printed alike: nothing lost, nothing towers.
        assert!(run(&["5", "5000", "5", "5000", "5", "5000", "5", "5000"]).is_empty());
        assert!(run(&["5.00", "5000.00", "5.00", "5000.00", "5.00", "5000.00", "5.00", "5000.00"]).is_empty());
        assert!(run(&["5", "5,000", "12", "2,500", "7", "1,000", "8", "750", "6", "4,000"]).is_empty());
    }

    #[test]
    fn a_normal_column_is_not_flagged() {
        for vals in [
            &["120.50", "85.50", "300.00", "42.75", "95.10", "210.25", "150.00", "60.10", "77.70", "130.00"][..],
            &["1,250.00", "980.50", "2,400.00", "1,100.75", "3,050.00", "1,875.25", "2,210.00", "990.00"][..],
            // Median 10 with 15 and 500: 500 is only ×50, not a tower.
            &["10", "10", "10", "10", "15", "10", "500", "10", "10", "10"][..],
            &["10", "10", "10", "10", "15", "10", "50", "10", "10", "15"][..],
            &["١٠٠", "٢٥٠", "١٢٠", "٩٠", "٣٠٠", "١٨٠", "٢٢٠", "١٥٠"][..],
        ] {
            assert!(run(vals).is_empty(), "{vals:?}: {:?}", run(vals));
        }
    }

    #[test]
    fn spread_out_statements_are_silent() {
        assert!(run(&["35", "120", "4,000", "18", "2,500", "22", "900", "300", "27"]).is_empty(), "spread out, nothing towers");
        assert!(run(&["35", "3513"]).is_empty(), "too few values to judge");
    }
}
