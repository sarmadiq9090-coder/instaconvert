//! Rows repeated across overlapping statements: two statement files (or two pages) that
//! share a date range list the same transactions twice, and the totals double-count them.
//! A row is a repeat when its date, amounts, details and (if any) balance all equal an
//! earlier row on ANOTHER page or table. Two identical rows on one page are legitimate
//! (two equal purchases on one day) and are not flagged. Without a date, too weak: skipped.

use std::collections::HashMap;

use check_common::{cell_money, fold};
use linkme::distributed_slice;
use model::walk::display_text;
use model::{CHECKS, CellRef, Check, Document, Flag, Reason, Role, RowKind};
use numparse::parse_date;

pub struct Duplicates;

#[distributed_slice(CHECKS)]
static DUPLICATES: &dyn Check = &Duplicates;

static REASONS: &[Reason] = &[Reason {
    key: "dup_row",
    ar: "هذا الصف مكرر من الصفحة {first_page} (كشف متداخل؟): التاريخ والمبلغ والتفاصيل متطابقة",
    en: "This row repeats one from page {first_page} (overlapping statements?): same date, amount and details",
}];

impl Check for Duplicates {
    fn id(&self) -> &'static str {
        "duplicates"
    }
    fn reasons(&self) -> &'static [Reason] {
        REASONS
    }
    fn run(&self, doc: &Document) -> Vec<Flag> {
        let mut out = Vec::new();
        // key → (table, page, row ref)
        let mut seen: HashMap<String, (String, u32, String)> = HashMap::new();
        for t in &doc.tables {
            let Some(date_col) = t.column(Role::Date) else { continue };
            let money_cols: Vec<_> = t.columns.iter().filter(|c| c.role.is_money()).collect();
            let details: Vec<_> = t.columns.iter().filter(|c| c.role == Role::Details).collect();
            for r in t.rows.iter().filter(|r| r.kind == RowKind::Data) {
                let Some(date_cell) = r.cell(&date_col.key) else { continue };
                let draw = display_text(date_cell).trim();
                if draw.is_empty() {
                    continue;
                }
                let date = parse_date(draw, true).map(|p| p.iso()).unwrap_or_else(|_| draw.to_string());
                let mut key = format!("{date}|");
                let mut any_money = false;
                for c in &money_cols {
                    let v = r.cell(&c.key).and_then(|x| cell_money(x, c.cur.as_deref())).and_then(|m| m.rescale(6).ok());
                    any_money |= v.is_some_and(|m| m.minor != 0);
                    key.push_str(&format!("{:?}:{}|", c.role, v.map(|m| m.minor_string()).unwrap_or_default()));
                }
                if !any_money {
                    continue;
                }
                for c in &details {
                    let txt = r.cell(&c.key).map(display_text).unwrap_or("");
                    key.push_str(&fold(&txt.split_whitespace().collect::<Vec<_>>().join(" ")));
                    key.push('|');
                }
                match seen.get(&key) {
                    Some((ft, fp, fref)) if *ft != t.id || *fp != r.page => {
                        let first_money =
                            money_cols.iter().find(|c| r.cell(&c.key).is_some_and(|x| !display_text(x).trim().is_empty())).unwrap_or(&money_cols[0]);
                        let cref = CellRef::new(&t.id, &r.id, &first_money.key);
                        out.push(
                            Flag::new("duplicates", "dup_row")
                                .at(&cref)
                                .crop(r.cell(&first_money.key).and_then(|c| c.crop_ref.as_ref()))
                                .arg("first", fref)
                                .arg("first_page", fp + 1)
                                .impact(r.cell(&first_money.key).and_then(|c| cell_money(c, None)).map(|m| m.minor_string()).unwrap_or_default()),
                        );
                    }
                    Some(_) => {}
                    None => {
                        seen.insert(key, (t.id.clone(), r.page, format!("{}/{}", t.id, r.id)));
                    }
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

    const COLS: [(&str, Role); 4] = [("date", Role::Date), ("details", Role::Details), ("amount", Role::Amount), ("bal", Role::Balance)];

    #[test]
    fn overlap_between_two_statements() {
        let a = table("t0", Shape::NoTotal, &COLS, &[&["01/03/2026", "إيداع", "1,000", "1,000"], &["05/03/2026", "سحب", "-200", "800"]]);
        let mut b = table("t1", Shape::NoTotal, &COLS, &[&["05/03/2026", "سحب", "-200", "800"], &["09/03/2026", "إيداع", "50", "850"]]);
        b.rows.iter_mut().for_each(|r| r.page = 1);
        let f = Duplicates.run(&doc(vec![a, b]));
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].cell.as_deref(), Some("t1/r0/amount"));
        assert_eq!(f[0].args["first"], "t0/r1");
    }

    #[test]
    fn same_page_twins_are_legitimate() {
        let a = table("t0", Shape::NoTotal, &COLS[..3], &[&["01/03/2026", "قهوة", "5"], &["01/03/2026", "قهوة", "5"]]);
        assert!(Duplicates.run(&doc(vec![a])).is_empty());
    }

    #[test]
    fn a_different_balance_is_not_a_repeat() {
        let a = table("t0", Shape::NoTotal, &COLS, &[&["01/03/2026", "قهوة", "5", "100"]]);
        let mut b = table("t1", Shape::NoTotal, &COLS, &[&["01/03/2026", "قهوة", "5", "95"]]);
        b.rows[0].page = 1;
        assert!(Duplicates.run(&doc(vec![a, b])).is_empty());
    }
}
