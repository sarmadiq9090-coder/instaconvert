//! A suggestion added after the checks (method 3, page templates) survives re-validation
//! and never changes the value.

extern crate check_agreement;
extern crate check_numbers;

use model::build::{doc, table};
use model::{CellRef, Role, Shape};
use pipeline::revalidate;

#[test]
fn page_template_suggestions_survive_revalidation() {
    let mut d = doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Amount)], &[&["1,000"], &["12,3,4"]])]);
    revalidate(&mut d);
    let n = d.flags.len();
    let f = d.flags.iter_mut().find(|f| f.cell.as_deref() == Some("t0/r1/a")).expect("bad number is flagged");
    f.suggestion = Some("12,334".into());
    f.args.insert("suggested_by".into(), "page-templates@v1".into());
    revalidate(&mut d);
    assert_eq!(d.flags.len(), n);
    let f = d.flags.iter().find(|f| f.cell.as_deref() == Some("t0/r1/a")).unwrap();
    assert_eq!(f.suggestion.as_deref(), Some("12,334"));
    assert_eq!(d.cell(&CellRef::new("t0", "r1", "a")).unwrap().raw, "12,3,4", "a suggestion never changes the value");
}
