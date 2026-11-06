//! Carried-forward subtotals and the header total.
//! - A subtotal row («المجموع المنقول», "carried forward") must equal the sum of the data
//!   rows before it (running) or since the previous subtotal (per page).
//! - A statement's header total (field `total`, outside an invoice) must equal the printed
//!   total, else the column sum.

use check_common::{cell_money, column_sum, currency, field, field_flag, field_money};
use linkme::distributed_slice;
use model::walk::display_text;
use model::{CHECKS, Cell, CellRef, Check, Column, Document, Flag, Money, Reason, Role, Row, RowKind, Table};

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
        key: "hdr_total_mismatch",
        ar: "المجموع في رأس الكشف «{raw}» لا يطابق المجموع {expected}",
        en: "The total in the statement header “{raw}” does not match the total {expected}",
    },
    Reason {
        key: "sub_total_blank",
        ar: "لم يُقرأ شيء في خلية المجموع هذه، مع أن في عمودها مبالغ؛ قارنها بالأصل",
        en: "Nothing was read in this total cell, though its column holds amounts; compare it with the original",
    },
    Reason {
        key: "sub_column_blank",
        ar: "لم يُقرأ شيء في {rows} من صفوف المجموع في العمود «{column}»، مع أن فيه مبالغ؛ قارن العمود بالأصل",
        en: "Nothing was read in {rows} total rows of column “{column}”, though it holds amounts; compare the column with the original",
    },
];

/// Blank cells of a total row that were likely lost, in a column with amounts above them. The
/// evidence is ink a reader found nothing in, or a total in an earlier money column of that row: a
/// total row prints its totals from the first on, while a column before the first total (a unit
/// price) is left blank on purpose. An opening balance row has no total here to go by, so it stays
/// silent. A column that lost every one of two or more is one flag.
fn lost_totals(t: &Table, out: &mut Vec<Flag>) {
    let money: Vec<&Column> = t.columns.iter().filter(|c| matches!(c.role, Role::Amount | Role::Debit | Role::Credit)).collect();
    let has_text = |r: &Row, c: &Column| !r.cell(&c.key).map_or("", display_text).trim().is_empty();
    for (i, col) in money.iter().enumerate() {
        let mut held_amounts = false;
        let mut printed = 0;
        let mut lost: Vec<(&Row, &Cell)> = Vec::new();
        for r in &t.rows {
            let Some(cell) = r.cell(&col.key) else { continue };
            let is_blank = display_text(cell).trim().is_empty() && cell.fix.is_none();
            match r.kind {
                RowKind::Data => held_amounts |= !is_blank,
                RowKind::Subtotal if !is_blank => printed += 1,
                RowKind::Subtotal => {
                    let ink = cell.reads.iter().any(|x| !x.reader.starts_with("online-"));
                    let earlier_total = money[..i].iter().any(|c| has_text(r, c));
                    if held_amounts && (ink || earlier_total) {
                        lost.push((r, cell));
                    }
                }
            }
        }
        if lost.len() >= 2 && printed == 0 {
            let column = model::walk::header(col, model::Lang::Ar);
            out.push(Flag::new("subtotals", "sub_column_blank").on_table(&t.id).arg("col", &col.key).arg("column", column).arg("rows", lost.len()).warn());
            continue;
        }
        for (r, cell) in lost {
            out.push(Flag::new("subtotals", "sub_total_blank").at(&CellRef::new(&t.id, &r.id, &col.key)).crop(cell.crop_ref.as_ref()).warn());
        }
    }
}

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
            lost_totals(t, &mut out);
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
                                out.push(
                                    Flag::new("subtotals", "sub_mismatch")
                                        .at(&CellRef::new(&t.id, &r.id, &c.key))
                                        .crop(cell.crop_ref.as_ref())
                                        .arg("raw", raw)
                                        .arg("running", numparse::show_like(raw, run))
                                        .arg("page_sum", numparse::show_like(raw, pg))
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

    /// Amount | Amount: `total_of` is what the last row prints in each column.
    fn total_row(rows: &[&[&'static str]], total_row: &'static [&'static str], cols: &[(&str, Role)]) -> Vec<(String, Option<String>)> {
        let mut all: Vec<&[&str]> = rows.to_vec();
        all.push(total_row);
        let mut t = table("t0", Shape::NoTotal, cols, &all);
        t.rows.last_mut().unwrap().kind = RowKind::Subtotal;
        Subtotals.run(&doc(vec![t])).into_iter().map(|f| (f.reason, f.cell)).collect()
    }

    const TWO_AMOUNTS: [(&str, Role); 2] = [("amount", Role::Amount), ("amount_2", Role::Amount)];
    const SIDES: [(&str, Role); 2] = [("debit", Role::Debit), ("credit", Role::Credit)];

    #[test]
    fn a_total_lost_in_a_later_column_is_flagged() {
        let lost = vec![("sub_total_blank".to_string(), Some("t0/r2/amount_2".to_string()))];
        assert_eq!(total_row(&[&["100", "10"], &["200", "20"]], &["300", ""], &TWO_AMOUNTS), lost);
        let lost = vec![("sub_total_blank".to_string(), Some("t0/r2/credit".to_string()))];
        assert_eq!(total_row(&[&["100", ""], &["", "20"]], &["100", ""], &SIDES), lost);
    }

    #[test]
    fn a_blank_in_a_total_row_with_no_evidence_stays_silent() {
        // The later column holds nothing to total.
        assert_eq!(total_row(&[&["100", ""], &["200", ""]], &["300", ""], &SIDES), vec![]);
        // Unit price before the line total: not totalled, and printed so. Nothing comes before it.
        assert_eq!(total_row(&[&["5", "100"], &["2", "200"]], &["", "300"], &TWO_AMOUNTS), vec![]);
        // Nothing printed in the row's money columns, as on an opening balance row.
        assert_eq!(total_row(&[&["100", "10"], &["200", "20"]], &["", ""], &TWO_AMOUNTS), vec![]);
        // Both totals there.
        assert_eq!(total_row(&[&["100", "10"], &["200", "20"]], &["300", "30"], &TWO_AMOUNTS), vec![]);
    }

    /// A reader was given a cell in the total row and returned nothing: no other column is needed.
    #[test]
    fn a_total_row_cell_with_ink_and_nothing_read_is_flagged() {
        let read = |reader: &str| model::Read { reader: reader.into(), raw: String::new(), p_min: 0.0, alts: vec![] };
        let build = || {
            let mut t = table("t0", Shape::NoTotal, &TWO_AMOUNTS, &[&["100", "10"], &["200", "20"], &["", ""]]);
            t.rows[2].kind = RowKind::Subtotal;
            t
        };
        let run = |t: Table| Subtotals.run(&doc(vec![t])).into_iter().map(|f| (f.reason, f.cell)).collect::<Vec<_>>();
        let mut t = build();
        t.rows[2].cells[0].reads = vec![read("text-layer-ink")];
        assert_eq!(run(t), vec![("sub_total_blank".to_string(), Some("t0/r2/amount".to_string()))]);
        let mut t = build();
        t.rows[2].cells[0].reads = vec![read("online-azure")];
        assert_eq!(run(t), vec![], "an online reader was not given ink by us");
    }

    #[test]
    fn a_column_with_every_total_lost_is_one_flag() {
        let rows: &[&[&str]] = &[&["100", "10"], &["100", ""], &["50", "5"], &["150", ""]];
        let mut t = table("t0", Shape::NoTotal, &TWO_AMOUNTS, rows);
        t.rows[1].kind = RowKind::Subtotal;
        t.rows[3].kind = RowKind::Subtotal;
        let f = Subtotals.run(&doc(vec![t]));
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(
            (f[0].reason.as_str(), f[0].cell.as_deref(), f[0].args["rows"].as_str(), f[0].args["col"].as_str()),
            ("sub_column_blank", Some("t0"), "2", "amount_2")
        );
        for lang in [model::Lang::Ar, model::Lang::En] {
            assert!(!model::reason_text(&f[0].reason, &f[0].args, lang).contains('{'), "{:?}", f[0].args);
        }
    }

    #[test]
    fn a_column_with_one_of_its_totals_lost_is_flagged_on_that_cell() {
        let rows: &[&[&str]] = &[&["100", "10"], &["100", "10"], &["50", "5"], &["150", ""]];
        let mut t = table("t0", Shape::NoTotal, &TWO_AMOUNTS, rows);
        t.rows[1].kind = RowKind::Subtotal;
        t.rows[3].kind = RowKind::Subtotal;
        let f = Subtotals.run(&doc(vec![t]));
        assert_eq!(f.iter().map(|f| (f.reason.as_str(), f.cell.as_deref())).collect::<Vec<_>>(), vec![("sub_total_blank", Some("t0/r3/amount_2"))]);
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
