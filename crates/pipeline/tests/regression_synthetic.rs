//! Synthetic regressions: whole documents through every linked check (`revalidate`, as after
//! a conversion), for misreads that must never pass silently. Cells are typed by the
//! pipeline's own parser and read twice in agreement, so only the misread itself is left to
//! catch. Synthetic numbers only.

extern crate check_agreement;
extern crate check_balance;
extern crate check_columns;
extern crate check_completeness;
extern crate check_dates;
extern crate check_duplicates;
extern crate check_numbers;
extern crate check_outliers;
extern crate check_serials;
extern crate check_subtotals;
extern crate check_totals;

use model::build::{doc, table};
use model::{Document, Flag, PrintedTotal, Read, Role, Shape, State};
use pipeline::{parse_value, revalidate};

/// A details column and an amount column, every cell typed by the pipeline's parser and read
/// the same by two readers.
fn statement(shape: Shape, amounts: &[&str]) -> model::Table {
    let rows: Vec<Vec<String>> = amounts.iter().enumerate().map(|(i, a)| vec![format!("بند {}", i + 1), (*a).to_string()]).collect();
    let refs: Vec<Vec<&str>> = rows.iter().map(|r| r.iter().map(String::as_str).collect()).collect();
    let rr: Vec<&[&str]> = refs.iter().map(Vec::as_slice).collect();
    let mut t = table("t0", shape, &[("d", Role::Details), ("a", Role::Amount)], &rr);
    for r in &mut t.rows {
        let c = &mut r.cells[1];
        c.value = parse_value(Role::Amount, &c.raw, None, true);
        c.reads = ["A", "B"].iter().map(|x| Read { reader: (*x).into(), raw: c.raw.clone(), p_min: 0.99, alts: vec![] }).collect();
    }
    t
}

/// The printed total, parsed like the pipeline does.
fn printed(raw: &str) -> PrintedTotal {
    let a = numparse::parse_amount(raw, numparse::CurrencyRules { decimals: 6 }).unwrap();
    PrintedTotal { raw: raw.into(), minor: Some(a.money.minor_string()), scale: a.money.scale, col: Some("a".into()), crop_ref: None }
}

fn checked(t: model::Table) -> Document {
    let mut d = doc(vec![t]);
    revalidate(&mut d);
    d
}

fn open<'a>(d: &'a Document, reason: &str) -> Vec<&'a Flag> {
    d.flags.iter().filter(|f| f.is_open() && f.reason == reason).collect()
}

fn never_green(d: &Document) {
    assert_ne!(d.summary.state, State::Consistent, "{:#?}", d.flags);
    assert!(d.summary.open > 0, "{:#?}", d.flags);
}

/// Median 10, values 15, 500 and 1500: 1500 is 150× the median and must be flagged, though
/// the 10× gap sits under the 500 beside it. Nothing else towers.
#[test]
fn outlier_1500_over_a_median_of_10() {
    for (digits, amounts) in [
        ("western", ["10", "10", "10", "10", "15", "10", "500", "10", "10", "1500"]),
        ("indic", ["١٠", "١٠", "١٠", "١٠", "١٥", "١٠", "٥٠٠", "١٠", "١٠", "١٥٠٠"]),
    ] {
        // No printed total: only the size of the amounts can tell.
        let d = checked(statement(Shape::NoTotal, &amounts));
        let f = open(&d, "out_large");
        assert_eq!(f.iter().map(|f| f.cell.as_deref()).collect::<Vec<_>>(), vec![Some("t0/r9/a")], "{digits}: {:#?}", d.flags);
        assert_eq!(f[0].args["ratio"], "150", "{digits}");
        never_green(&d);
        // A printed total that agrees with the misread (the total was misread the same way)
        // does not make it green either.
        let mut t = statement(Shape::TotalsOnly, &amounts);
        t.printed_total = Some(printed(if digits == "western" { "2085" } else { "٢٠٨٥" }));
        let d = checked(t);
        assert_eq!(d.summary.diff.as_deref(), Some("0"), "{digits}");
        assert_eq!(open(&d, "out_large").len(), 1, "{digits}: {:#?}", d.flags);
        never_green(&d);
    }
}

/// Half the column lost its decimal point ("12.75" read as "1275"): the median sits among the
/// inflated values, so nothing towers, yet the column must be flagged, never silent.
#[test]
fn a_column_half_wrong_is_flagged() {
    let cases: [(&str, &[&str]); 5] = [
        ("cents digits", &["12.75", "1275", "34.50", "3450", "7.25", "725", "19.99", "1999", "41.10", "4110"]),
        ("prints .00", &["1250.00", "125000", "340.50", "34050", "77.25", "7725", "980.00", "98000"]),
        ("arabic-indic", &["١٢٫٧٥", "١٢٧٥", "٣٤٫٥٠", "٣٤٥٠", "٧٫٢٥", "٧٢٥", "١٩٫٩٩", "١٩٩٩", "٤١٫١٠", "٤١١٠"]),
        ("grouped", &["1,250.00", "125,000", "3,400.50", "340,050", "7,700.25", "770,025", "9,800.00", "980,000"]),
        // Two of four (this one used to pass silently: "too few to judge").
        ("short", &["12.75", "1275", "34.50", "3450"]),
    ];
    for (name, amounts) in cases {
        let d = checked(statement(Shape::NoTotal, amounts));
        let column: Vec<_> = d.flags.iter().filter(|f| f.is_open() && f.cell.as_deref() == Some("t0")).collect();
        assert!(column.iter().any(|f| f.reason == "out_lost_points"), "{name}: {:#?}", d.flags);
        never_green(&d);
        // With the right total printed, the mismatch shows as well.
        // The odd rows lost their point: their true value has two decimals.
        let sum = amounts
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let m = numparse::parse_amount(a, numparse::CurrencyRules { decimals: 6 }).unwrap().money;
                if i % 2 == 1 { model::Money::new(m.minor, 2) } else { m }
            })
            .fold(model::Money::default(), |a, b| a.checked_add(b).unwrap());
        let mut t = statement(Shape::TotalsOnly, amounts);
        t.printed_total = Some(printed(&sum.to_string()));
        let d = checked(t);
        assert_eq!(d.summary.state, State::Mismatch, "{name}: {:#?}", d.flags);
        assert!(!open(&d, "tot_mismatch").is_empty(), "{name}");
        assert!(d.flags.iter().any(|f| f.is_open() && f.reason == "out_lost_points"), "{name}");
    }
}

/// Fixing the cells the column flag points at clears it, and the document can turn green
/// against its printed total: the flag reads the value in effect, not the original.
#[test]
fn fixing_the_half_wrong_column_turns_it_green() {
    let amounts = ["12.75", "1275", "34.50", "3450", "7.25", "725", "19.99", "1999", "41.10", "4110"];
    let mut t = statement(Shape::TotalsOnly, &amounts);
    t.printed_total = Some(printed("231.18"));
    let mut d = checked(t);
    assert_eq!(d.summary.state, State::Mismatch);
    for (i, a) in amounts.iter().enumerate().filter(|(i, _)| i % 2 == 1) {
        let fixed = format!("{}.{}", &a[..a.len() - 2], &a[a.len() - 2..]);
        let v = parse_value(Role::Amount, &fixed, None, true).unwrap();
        model::user_edit(&mut d, &format!("t0/r{i}/a"), fixed, v).unwrap();
    }
    revalidate(&mut d);
    assert!(open(&d, "out_lost_points").is_empty(), "{:#?}", d.flags);
    assert_eq!(d.summary.diff.as_deref(), Some("0.00"));
}

/// Honest columns stay quiet: no flag from the size of the amounts, and green with a total.
#[test]
fn honest_columns_stay_green() {
    for amounts in [
        &["120", "85.50", "300", "42.75", "95", "210.25", "150", "60.10"][..],
        &["2500", "12.75", "1000", "34.50", "500", "7.25", "750", "19.99"][..],
        &["10", "10", "10", "10", "15", "10", "50", "10", "10", "15"][..],
    ] {
        let sum = amounts
            .iter()
            .map(|a| numparse::parse_amount(a, numparse::CurrencyRules { decimals: 6 }).unwrap().money)
            .fold(model::Money::default(), |a, b| a.checked_add(b).unwrap());
        let mut t = statement(Shape::TotalsOnly, amounts);
        t.printed_total = Some(printed(&sum.to_string()));
        let d = checked(t);
        assert!(d.flags.iter().all(|f| f.check != "outliers"), "{amounts:?}: {:#?}", d.flags);
        assert_eq!(d.summary.state, State::Consistent, "{amounts:?}: {:#?}", d.flags);
    }
}
