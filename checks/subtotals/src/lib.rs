//! Carried-forward subtotals and the header total.
//! - A subtotal row («المجموع المنقول», "carried forward") must equal the sum of the data
//!   rows before it (running) or since the previous subtotal (per page). The total row at the
//!   end of a table is checked the same way in each amount column, so a printed total debit
//!   and total credit are each reconciled on their own (said as a total, not as carried).
//! - A statement's header total (field `total`, outside an invoice) must equal the printed
//!   total, else the column sum.

use check_common::{cell_money, column_sum, currency, field, field_flag, field_money};
use linkme::distributed_slice;
use model::walk::display_text;
use model::{CHECKS, CellRef, Check, Document, Flag, Money, Reason, Role, RowKind};

pub struct Subtotals;

#[distributed_slice(CHECKS)]
static SUBTOTALS: &dyn Check = &Subtotals;

static REASONS: &[Reason] = &[
    Reason {
        key: "sub_mismatch",
        ar: "المجموع المنقول «{raw}» لا يساوي مجموع الصفوف قبله ({running}) ولا مجموع الصفحة ({page_sum})",
        en: "The carried-forward subtotal “{raw}” equals neither the rows before it ({running}) nor the page ({page_sum})",
    },
    Reason {
        key: "sub_total_mismatch",
        ar: "المجموع المطبوع «{raw}» في عمود «{column}» لا يساوي مجموع صفوفه ({running})",
        en: "The printed total “{raw}” in column “{column}” does not equal the sum of its rows ({running})",
    },
    Reason {
        key: "hdr_total_mismatch",
        ar: "المجموع في رأس الكشف «{raw}» لا يطابق المجموع {expected}",
        en: "The total in the statement header “{raw}” does not match the total {expected}",
    },
];

impl Check for Subtotals {
    fn id(&self) -> &'static str {
        "subtotals"
    }
    fn reasons(&self) -> &'static [Reason] {
        REASONS
    }
    fn run(&self, doc: &Document) -> Vec<Flag> {
        let mut out = Vec::new();
        for t in &doc.tables {
            for c in t.columns.iter().filter(|c| matches!(c.role, Role::Amount | Role::Debit | Role::Credit)) {
                let cur = c.cur.as_deref();
                let (mut running, mut page): (Option<Money>, Option<Money>) = (Some(Money::default()), Some(Money::default()));
                for r in &t.rows {
                    let Some(cell) = r.cell(&c.key) else { continue };
                    let raw = display_text(cell).trim();
                    match r.kind {
                        RowKind::Data => {
                            if raw.is_empty() {
                                continue;
                            }
                            let v = cell_money(cell, cur);
                            running = running.zip(v).and_then(|(a, b)| a.checked_add(b).ok());
                            page = page.zip(v).and_then(|(a, b)| a.checked_add(b).ok());
                        }
                        RowKind::Subtotal => {
                            if raw.is_empty() {
                                continue;
                            }
                            // An unreadable row before it (None) means: cannot check, not "wrong".
                            if let (Some(s), Some(run), Some(pg)) = (cell_money(cell, cur), running, page)
                                && !s.same_value(run)
                                && !s.same_value(pg)
                            {
                                // The table's own total row (the last row) is a total, not carried forward.
                                let last = t.rows.last().is_some_and(|x| x.id == r.id);
                                out.push(
                                    Flag::new("subtotals", if last { "sub_total_mismatch" } else { "sub_mismatch" })
                                        .at(&CellRef::new(&t.id, &r.id, &c.key))
                                        .crop(cell.crop_ref.as_ref())
                                        .arg("raw", raw)
                                        .arg("running", numparse::show_like(raw, run))
                                        .arg("page_sum", numparse::show_like(raw, pg))
                                        .arg("column", model::walk::header(c, model::Lang::Ar))
                                        .impact(s.checked_sub(run).map(|d| d.minor_string()).unwrap_or_default()),
                                );
                            }
                            page = Some(Money::default());
                        }
                    }
                }
            }
        }
        // Header total: statements only (an invoice's total is the invoice check's).
        let invoice = doc.fields.iter().any(|f| matches!(f.key.as_str(), "subtotal" | "vat" | "invoice_no" | "invoice_date"));
        if !invoice
            && doc.tables.len() == 1
            && let Some(tf) = field(doc, "total")
            && let Some(hv) = field_money(tf, currency(doc))
        {
            let t = &doc.tables[0];
            let expected = match &t.printed_total {
                Some(p) => p.minor.as_deref().and_then(|m| Money::from_parts(m, p.scale).ok()).map(|m| (m, p.raw.clone())),
                None => column_sum(t, Role::Amount).map(|m| (m, numparse::show_like(&tf.raw, m))),
            };
            if let Some((m, shown)) = expected
                && !m.same_value(hv)
            {
                out.push(
                    field_flag("subtotals", "hdr_total_mismatch", tf)
                        .arg("expected", shown)
                        .impact(hv.checked_sub(m).map(|d| d.minor_string()).unwrap_or_default()),
                );
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::Shape;
    use model::build::{doc, table, total};

    fn with_subtotal(sub: &str) -> Vec<Flag> {
        let mut t = table("t0", Shape::NoTotal, &[("amount", Role::Amount)], &[&["100"], &["200"], &[sub], &["50"], &["350"]]);
        t.rows[2].kind = RowKind::Subtotal;
        t.rows[4].kind = RowKind::Subtotal;
        Subtotals.run(&doc(vec![t]))
    }

    #[test]
    fn carried_forward() {
        assert!(with_subtotal("300").is_empty(), "running 300, then running 350");
        let f = with_subtotal("310");
        assert_eq!(f.len(), 1);
        assert_eq!((f[0].reason.as_str(), f[0].args["running"].as_str()), ("sub_mismatch", "300"));
    }

    /// The total row prints total debit and total credit: each side is checked on its own.
    #[test]
    fn debit_and_credit_totals_each_checked() {
        let mut t =
            table("t0", Shape::TotalsOnly, &[("dr", Role::Debit), ("cr", Role::Credit)], &[&["200", ""], &["", "1,000"], &["300", "50"], &["500", "1,150"]]);
        t.columns[1].header = Some("دائن".into());
        t.rows[3].kind = RowKind::Subtotal;
        let f = Subtotals.run(&doc(vec![t]));
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!((f[0].reason.as_str(), f[0].cell.as_deref()), ("sub_total_mismatch", Some("t0/r3/cr")));
        assert_eq!((f[0].args["running"].as_str(), f[0].args["column"].as_str()), ("1,050", "دائن"));
    }

    #[test]
    fn header_total() {
        let mut t = table("t0", Shape::TotalsOnly, &[("amount", Role::Amount)], &[&["1,000"], &["500"]]);
        t.printed_total = Some(total("1,500", "amount"));
        let mut d = doc(vec![t]);
        d.fields = vec![model::Field { key: "total".into(), raw: "1,500".into(), ..Default::default() }];
        assert!(Subtotals.run(&d).is_empty());
        d.fields[0].raw = "1,600".into();
        let f = Subtotals.run(&d);
        assert_eq!((f[0].reason.as_str(), f[0].cell.as_deref()), ("hdr_total_mismatch", Some("field/total")));
    }
}
