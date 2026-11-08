//! Debit/credit markers beside amounts (synthetic values only).

use model::{Money, Role};
use numparse::*;

const R: CurrencyRules = CurrencyRules { decimals: 2 };

/// Parse in a column of this role, letters confirmed or not.
fn col(raw: &str, role: Role, letters: bool) -> (Money, Vec<Issue>, Option<Side>) {
    let a = parse_amount_in(raw, R, Sides::column(role, letters)).unwrap_or_else(|e| panic!("{raw:?}: {e:?}"));
    (a.money, a.issues, a.side.map(|s| s.side))
}

fn m(minor: i128, scale: u8) -> Money {
    Money::new(minor, scale)
}

#[test]
fn word_markers_trailing_and_leading_in_a_balance_column() {
    // balance = previous + credit − debit: Cr positive, Dr negative, no flag.
    for (raw, want, side) in [
        ("1,250.00 Cr", m(125_000, 2), Side::Credit),
        ("1,250.00Cr", m(125_000, 2), Side::Credit),
        ("1,250.00 CR", m(125_000, 2), Side::Credit),
        ("1,250.00 cr.", m(125_000, 2), Side::Credit),
        ("Cr 1,250.00", m(125_000, 2), Side::Credit),
        ("1,250.00 Credit", m(125_000, 2), Side::Credit),
        ("Dr 500", m(-500, 0), Side::Debit),
        ("500 DR", m(-500, 0), Side::Debit),
        ("500 Dr.", m(-500, 0), Side::Debit),
        ("DEBIT 500", m(-500, 0), Side::Debit),
        ("٣٤٥٫٥٠ مدين", m(-34_550, 2), Side::Debit),
        ("مدين ٣٤٥٫٥٠", m(-34_550, 2), Side::Debit),
        ("١٢٬٥٠٠ دائن", m(12_500, 0), Side::Credit),
        ("۱۲۵ دائن", m(125, 0), Side::Credit),
        ("USD 500 Cr", m(500, 0), Side::Credit),
        ("500 USD Dr", m(-500, 0), Side::Debit),
    ] {
        assert_eq!(col(raw, Role::Balance, false), (want, vec![], Some(side)), "{raw}");
    }
    // The same rule in a single signed amount column.
    assert_eq!(col("500 Dr", Role::Amount, false).0, m(-500, 0));
    assert_eq!(col("500 Cr", Role::Amount, false).0, m(500, 0));
}

#[test]
fn rtl_marks_around_markers_are_removed_and_reported() {
    // RLM/ALM/isolates as an RTL page puts them around a number and its marker.
    let (v, issues, side) = col("\u{200F}٣٤٥٫٥٠\u{200F} \u{061C}مدين\u{2069}", Role::Balance, false);
    assert_eq!((v, side), (m(-34_550, 2), Some(Side::Debit)));
    assert_eq!(issues, vec![Issue::BidiMarks]);
    let (v, issues, _) = col("\u{2067}1,250.00 Cr\u{2069}", Role::Debit, false);
    assert_eq!((v, issues), (m(125_000, 2), vec![Issue::BidiMarks, Issue::WrongSide]));
}

#[test]
fn debit_and_credit_columns_keep_positive_amounts() {
    // Its own marker: positive, nothing to ask.
    assert_eq!(col("500 Dr", Role::Debit, false), (m(500, 0), vec![], Some(Side::Debit)));
    assert_eq!(col("٥٠٠ دائن", Role::Credit, false), (m(500, 0), vec![], Some(Side::Credit)));
    // The other side's marker: never silently negated; the value as printed, flagged.
    assert_eq!(col("500 Cr", Role::Debit, false), (m(500, 0), vec![Issue::WrongSide], Some(Side::Credit)));
    assert_eq!(col("مدين ٥٠٠", Role::Credit, false), (m(500, 0), vec![Issue::WrongSide], Some(Side::Debit)));
}

#[test]
fn a_marker_with_a_minus_sign_or_parentheses_is_a_conflict() {
    let (v, i, _) = col("-500 Cr", Role::Balance, false);
    assert_eq!((v, i), (m(-500, 0), vec![Issue::SignConflict]));
    let (_, i, _) = col("(500) Dr", Role::Balance, false);
    assert_eq!(i, vec![Issue::UnusualSign, Issue::SignConflict]);
    let (_, i, _) = col("٥٠٠- مدين", Role::Debit, false);
    assert!(i.contains(&Issue::SignConflict), "{i:?}");
    // Parentheses alone are still a negative.
    assert_eq!(col("(500)", Role::Balance, false), (m(-500, 0), vec![Issue::UnusualSign], None));
    // A plus sign is no conflict.
    assert_eq!(col("+500 Cr", Role::Balance, false), (m(500, 0), vec![], Some(Side::Credit)));
}

#[test]
fn single_letters_need_the_column() {
    for (raw, want) in [("500 C", m(500, 0)), ("500 D", m(-500, 0)), ("٥٠٠ م", m(-500, 0)), ("٥٠٠ د", m(500, 0)), ("D 500", m(-500, 0))] {
        assert_eq!(col(raw, Role::Balance, true).1, vec![], "{raw} confirmed");
        assert_eq!(col(raw, Role::Balance, true).0, want, "{raw}");
        assert_eq!(col(raw, Role::Balance, false).1, vec![Issue::UnconfirmedLetter], "{raw} unconfirmed");
    }
    // Lower-case single letters are no marker.
    assert!(parse_amount_in("500 c", R, Sides::column(Role::Balance, true)).is_err());
    // A currency is not a letter marker.
    assert_eq!(col("٥٠٠ د.ع", Role::Balance, false), (m(500, 0), vec![], None));
}

#[test]
fn no_column_known_means_flagged_and_read_signed() {
    let a = parse_amount("500 Dr", R).unwrap();
    assert_eq!((a.money, a.issues), (m(-500, 0), vec![Issue::SideUnknown]));
    let a = parse_amount_in("500 Cr", R, Sides::column(Role::UnitPrice, true)).unwrap();
    assert_eq!((a.money, a.issues), (m(500, 0), vec![Issue::SideUnknown]));
}

#[test]
fn not_markers() {
    for raw in ["500 Dr Cr", "Dr", "مدين", "500 Drr", "50O Cr", "500 X"] {
        assert!(parse_amount_in(raw, R, Sides::column(Role::Balance, true)).is_err(), "{raw}");
    }
}

#[test]
fn column_marks_confirm_letters_by_family() {
    let raws = ["100 C", "200 D", "300 C"];
    let cm = ColumnMarks::scan(None, raws);
    assert!(raws.iter().all(|r| cm.letters_ok(r)), "a D/C column");
    // One stray letter in a column of plain numbers.
    let raws = ["100", "200", "300 C", "400"];
    let cm = ColumnMarks::scan(None, raws);
    assert!(!cm.letters_ok("300 C"));
    assert_eq!(cm.sides(Role::Balance, "300 C"), Sides::column(Role::Balance, false));
    // The header names the family.
    let cm = ColumnMarks::scan(Some("Balance (Dr/Cr)"), raws);
    assert!(cm.letters_ok("300 C"));
    // Arabic header does not confirm a Latin letter, nor the reverse.
    let cm = ColumnMarks::scan(Some("الرصيد (مدين/دائن)"), raws);
    assert!(!cm.letters_ok("300 C"));
    let raws = ["١٠٠", "٢٠٠ م", "٣٠٠"];
    assert!(ColumnMarks::scan(Some("الرصيد (مدين/دائن)"), raws).letters_ok("٢٠٠ م"));
    assert!(!ColumnMarks::scan(Some("Balance Dr/Cr"), raws).letters_ok("٢٠٠ م"));
    // A word marker of the same family in another cell.
    let raws = ["١٠٠ دائن", "٢٠٠ م", "٣٠٠"];
    assert!(ColumnMarks::scan(None, raws).letters_ok("٢٠٠ م"));
    // A column of credit balances, all with "C".
    let raws = ["100 C", "200 C", "300 C"];
    assert!(ColumnMarks::scan(None, raws).letters_ok("200 C"));
    // Word markers need no confirmation.
    assert!(ColumnMarks::scan(None, ["100"]).letters_ok("100 Cr"));
}

#[test]
fn format_keeps_the_marker_style() {
    // Signed (balance): the marker carries the sign, in the printed case and script.
    assert_eq!(format_like("845,000 Dr", m(865_000, 0)).as_deref(), Some("865,000 Cr"));
    assert_eq!(format_like("Dr 845,000", m(-865_000, 0)).as_deref(), Some("Dr 865,000"));
    assert_eq!(format_like("٣٤٥٫٥٠ مدين", m(12_500, 2)).as_deref(), Some("١٢٥٫٠٠ دائن"));
    assert_eq!(format_like("845,000 DEBIT", m(5, 0)).as_deref(), Some("5 CREDIT"));
    assert_eq!(format_like_in("٣٠٠ د", m(-200, 0), Role::Balance).as_deref(), Some("٢٠٠ م"));
    // Debit/credit column: the marker stays, the value is a positive amount.
    assert_eq!(format_like_in("300 Dr", m(200, 0), Role::Debit).as_deref(), Some("200 Dr"));
    assert_eq!(format_like_in("٣٠٠ دائن", m(200, 0), Role::Credit).as_deref(), Some("٢٠٠ دائن"));
    assert_eq!(format_like_in("300 Dr", m(-200, 0), Role::Debit), None, "cannot be carried");
    assert_eq!(show_like_in("300 Dr", m(-200, 0), Role::Debit), "-200");
    // A currency is kept, not taken for a letter marker.
    assert_eq!(format_like("٥٠٠ د.ع", m(250, 0)).as_deref(), Some("٢٥٠ د.ع"));
    assert_eq!(format_like("USD 500", m(250, 0)).as_deref(), Some("USD 250"));
}
