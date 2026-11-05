//! Page-template suggestions (method 3): typed (Accept works), only on the disagreement
//! flag of their own cell, carried over by re-validation, never applied by themselves.

extern crate check_agreement;
extern crate check_numbers;

use model::build::{doc, table};
use model::{CellRef, Decision, Read, Role, Shape, apply_decision};
use pipeline::revalidate;

fn rd(reader: &str, raw: &str) -> Read {
    Read { reader: reader.into(), raw: raw.into(), p_min: 0.99, alts: vec![] }
}

#[test]
fn typed_suggestion_survives_revalidation_and_can_be_accepted() {
    let mut d = doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Amount)], &[&["1,000.00"], &["1,350.00"]])]);
    d.tables[0].rows[1].cells[0].reads = vec![rd("A", "1,350.00"), rd("B", "1,850.00")];
    revalidate(&mut d);
    let n = d.flags.len();
    let f = d.flags.iter_mut().find(|f| f.cell.as_deref() == Some("t0/r1/a") && f.reason == pipeline::harvest::REASON).expect("disagreement flag");
    // What harvest::apply writes.
    f.suggestion = Some("1,850.00".into());
    f.args.insert("suggestion_minor".into(), "185000".into());
    f.args.insert("suggestion_scale".into(), "2".into());
    f.args.insert(pipeline::harvest::BY.into(), "page-templates@v1".into());
    revalidate(&mut d);
    assert_eq!(d.flags.len(), n, "no flag added or removed");
    let f = d.flags.iter().find(|f| f.cell.as_deref() == Some("t0/r1/a") && f.reason == pipeline::harvest::REASON).unwrap().clone();
    assert_eq!(f.suggestion.as_deref(), Some("1,850.00"));
    assert_eq!(f.args.get("suggestion_minor").map(String::as_str), Some("185000"));
    let r = CellRef::new("t0", "r1", "a");
    assert_eq!(d.cell(&r).unwrap().raw, "1,350.00", "a suggestion never changes the value by itself");
    assert!(d.cell(&r).unwrap().fix.is_none());
    apply_decision(&mut d, &f.id, Decision::Accept).expect("Accept works with the typed args");
    let fix = d.cell(&r).unwrap().fix.clone().unwrap();
    assert_eq!(fix.original, "1,350.00");
    assert_eq!(fix.value.money().unwrap().minor_string(), "185000");
}

#[test]
fn untyped_or_foreign_suggestions_are_not_carried() {
    let mut d = doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Amount)], &[&["12,3,4"]])]);
    revalidate(&mut d);
    let f = d.flags.iter_mut().find(|f| f.cell.as_deref() == Some("t0/r0/a")).expect("bad number is flagged");
    f.suggestion = Some("12,334".into()); // no suggested_by: not ours to carry
    revalidate(&mut d);
    let f = d.flags.iter().find(|f| f.cell.as_deref() == Some("t0/r0/a")).unwrap();
    assert!(f.suggestion.is_none() || f.args.contains_key("suggestion_minor"), "only typed, page-template suggestions are carried");
}
