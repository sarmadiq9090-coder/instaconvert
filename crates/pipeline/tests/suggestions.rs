//! A suggestion added after the checks (method 3, page templates) survives re-validation
//! only while it is still reader B's reading of an unchanged cell, stays typed so Accept
//! works, and never changes the value.

extern crate check_agreement;
extern crate check_numbers;

use model::build::{doc, table};
use model::{CellRef, Decision, Document, Read, Role, Shape};
use pipeline::revalidate;

const CELL: &str = "t0/r1/a";

fn rd(reader: &str, raw: &str) -> Read {
    Read { reader: reader.into(), raw: raw.into(), p_min: 0.99, alts: vec![] }
}

/// A read 350, B read 250: flagged, with the suggestion `s` as the harvest stores it.
fn suggested(s: &str, against: &str) -> Document {
    let mut t = table("t0", Shape::NoTotal, &[("a", Role::Amount)], &[&["1,000"], &["350"]]);
    t.rows[0].cells[0].reads = vec![rd("A", "1,000"), rd("B", "1,000")];
    t.rows[1].cells[0].reads = vec![rd("A", "350"), rd("B", "250")];
    let mut d = doc(vec![t]);
    revalidate(&mut d);
    let f = d.flags.iter_mut().find(|f| f.reason == "agr_disagree" && f.cell.as_deref() == Some(CELL)).expect("the readers disagree");
    f.suggestion = Some(s.into());
    f.args.insert("suggested_by".into(), "page-templates@v1".into());
    f.args.insert("suggested_against".into(), against.into());
    d
}

fn flag(d: &Document) -> &model::Flag {
    d.flags.iter().find(|f| f.reason == "agr_disagree" && f.cell.as_deref() == Some(CELL)).unwrap()
}

#[test]
fn a_suggestion_survives_revalidation_typed_and_never_changes_the_value() {
    let mut d = suggested("250", "350");
    let n = d.flags.len();
    revalidate(&mut d);
    assert_eq!(d.flags.len(), n);
    assert_eq!(flag(&d).suggestion.as_deref(), Some("250"));
    assert_eq!(flag(&d).args.get("suggestion_minor").map(String::as_str), Some("250"));
    let cref = CellRef::new("t0", "r1", "a");
    assert_eq!(d.cell(&cref).unwrap().raw, "350", "a suggestion never changes the value");
    assert!(d.cell(&cref).unwrap().fix.is_none());
    let id = flag(&d).id.clone();
    model::apply_decision(&mut d, &id, Decision::Accept).expect("Accept works after a re-validation");
    assert_eq!(d.cell(&cref).unwrap().fix.as_ref().unwrap().raw, "250");
}

#[test]
fn a_decimal_suggestion_is_typed_with_its_scale() {
    let mut t = table("t0", Shape::NoTotal, &[("a", Role::Amount)], &[&["1,000.00"], &["1,350.00"]]);
    t.rows[1].cells[0].reads = vec![rd("A", "1,350.00"), rd("B", "1,850.00")];
    let mut d = doc(vec![t]);
    revalidate(&mut d);
    let f = d.flags.iter_mut().find(|f| f.reason == "agr_disagree" && f.cell.as_deref() == Some(CELL)).unwrap();
    f.suggestion = Some("1,850.00".into());
    f.args.insert("suggested_by".into(), "page-templates@v1".into());
    f.args.insert("suggested_against".into(), "1,350.00".into());
    revalidate(&mut d);
    assert_eq!(flag(&d).args.get("suggestion_minor").map(String::as_str), Some("185000"));
    assert_eq!(flag(&d).args.get("suggestion_scale").map(String::as_str), Some("2"));
    let id = flag(&d).id.clone();
    model::apply_decision(&mut d, &id, Decision::Accept).unwrap();
    let fix = d.cell(&CellRef::new("t0", "r1", "a")).unwrap().fix.clone().unwrap();
    assert_eq!(fix.original, "1,350.00");
    assert_eq!(fix.value.money().unwrap().minor_string(), "185000");
}

#[test]
fn a_suggestion_from_anyone_else_is_not_carried() {
    // Reader B's reading and the right cell, but not made by the page templates.
    let mut d = suggested("250", "350");
    let f = d.flags.iter_mut().find(|f| f.cell.as_deref() == Some(CELL)).unwrap();
    f.args.insert("suggested_by".into(), "somebody-else".into());
    revalidate(&mut d);
    assert!(flag(&d).suggestion.is_none());
    // No author at all.
    let mut d = suggested("250", "350");
    let f = d.flags.iter_mut().find(|f| f.cell.as_deref() == Some(CELL)).unwrap();
    f.args.remove("suggested_by");
    revalidate(&mut d);
    assert!(flag(&d).suggestion.is_none());
    assert!(!flag(&d).args.contains_key("suggestion_minor"));
}

#[test]
fn a_forged_suggestion_is_dropped() {
    // Not reader B's reading (a compromised worker): typed args in the flag are not believed.
    let mut d = suggested("999", "350");
    let f = d.flags.iter_mut().find(|f| f.cell.as_deref() == Some(CELL)).unwrap();
    f.args.insert("suggestion_minor".into(), "999".into());
    revalidate(&mut d);
    assert!(flag(&d).suggestion.is_none());
    assert!(!flag(&d).args.contains_key("suggestion_minor"));
}

#[test]
fn a_stale_suggestion_is_dropped() {
    // Made against another reading of the cell.
    let mut d = suggested("250", "111");
    revalidate(&mut d);
    assert!(flag(&d).suggestion.is_none());
    // The cell was fixed through another flag while this one is still open.
    let mut d = suggested("250", "350");
    let cref = CellRef::new("t0", "r1", "a");
    model::user_edit(&mut d, CELL, "300".into(), model::Value::Money { minor: "300".into(), scale: 0 }).unwrap();
    assert!(d.cell(&cref).unwrap().fix.is_some());
    revalidate(&mut d);
    assert!(flag(&d).suggestion.is_none());
}
