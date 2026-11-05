//! Invoices. Flags only; no line, total or rate is ever recomputed into the document.
//! - each line: quantity × unit price = line total, compared exactly in minor units at
//!   the finer of the two scales (10 × 1.04 = 10.40 is not "10"; a line printed rounded
//!   is flagged for the user to confirm, never assumed);
//! - the lines' tax column uses one rate;
//! - subtotal = Σ line totals; subtotal + VAT = total; VAT = subtotal × rate;
//! - the invoice has a number and a readable date.

use check_common::{cell_money, clean_money, column_sum, currency, field, field_flag, field_money, field_raw};
use linkme::distributed_slice;
use model::walk::display_text;
use model::{CHECKS, CellRef, Check, Document, Field, Flag, Money, Reason, Role, RowKind};
use numparse::parse_date;

pub struct Invoice;

#[distributed_slice(CHECKS)]
static INVOICE: &dyn Check = &Invoice;

static REASONS: &[Reason] = &[
    Reason {
        key: "inv_line",
        ar: "الكمية {qty} × السعر {price} = {expected}، لكن المجموع في السطر «{raw}»",
        en: "Quantity {qty} × price {price} = {expected}, but the line total is “{raw}”",
    },
    Reason {
        key: "inv_line_unreadable",
        ar: "تعذّر التحقق من السطر: الكمية «{qty}» أو السعر «{price}» أو المجموع «{raw}» غير مقروء",
        en: "The line could not be checked: the quantity “{qty}”, price “{price}” or total “{raw}” could not be read",
    },
    Reason {
        key: "inv_line_unchecked",
        ar: "تعذّر التحقق من مجموع السطر «{raw}» (الأرقام كبيرة جدًا)",
        en: "Could not check the line total “{raw}” (the numbers are too large)",
    },
    Reason {
        key: "inv_vat_lines", ar: "نسب الضريبة في الأسطر غير متساوية ({rates})", en: "The lines use different tax rates ({rates})"
    },
    Reason {
        key: "inv_subtotal",
        ar: "المجموع قبل الضريبة «{raw}» لا يساوي مجموع الأسطر {expected}",
        en: "The subtotal “{raw}” does not equal the sum of the lines {expected}",
    },
    Reason {
        key: "inv_total",
        ar: "الإجمالي «{raw}» لا يساوي المجموع قبل الضريبة + الضريبة = {expected}",
        en: "The total “{raw}” does not equal subtotal + VAT = {expected}",
    },
    Reason {
        key: "inv_vat_rate",
        ar: "الضريبة «{raw}» لا تساوي {rate}٪ من المجموع قبل الضريبة = {expected}",
        en: "The VAT “{raw}” is not {rate}% of the subtotal = {expected}",
    },
    Reason {
        key: "inv_field_unreadable",
        ar: "تعذّرت قراءة «{raw}» في الفاتورة؛ لم نتحقق مما يعتمد عليه",
        en: "Could not read “{raw}” on the invoice; what depends on it was not checked",
    },
    Reason {
        key: "inv_unchecked",
        ar: "لم نتحقق من «{raw}»: قيمة يعتمد عليها غير مقروءة ({why})",
        en: "“{raw}” was not checked: a value it depends on could not be read ({why})",
    },
    Reason { key: "inv_no_number", ar: "لم يُعثر على رقم الفاتورة", en: "The invoice number was not found" },
    Reason { key: "inv_no_date", ar: "لم يُعثر على تاريخ الفاتورة", en: "The invoice date was not found" },
    Reason { key: "inv_bad_date", ar: "تعذّرت قراءة تاريخ الفاتورة «{raw}»", en: "Could not read the invoice date “{raw}”" },
];

/// Round half away from zero to `scale` decimals.
fn round_to(m: Money, scale: u8) -> Option<Money> {
    if m.scale <= scale {
        return m.rescale(scale).ok();
    }
    let k = 10i128.checked_pow(u32::from(m.scale - scale))?;
    let (q, r) = (m.minor / k, m.minor % k);
    let q = if r.abs() * 2 >= k { q + m.minor.signum() } else { q };
    Some(Money::new(q, scale))
}

/// Exact product (no rounding): scale is the sum of the scales.
fn mul(a: Money, b: Money) -> Option<Money> {
    Some(Money::new(a.minor.checked_mul(b.minor)?, a.scale.checked_add(b.scale)?))
}

/// Exactly equal, both rescaled to the finer scale (nothing rounded away).
fn exact_eq(a: Money, b: Money) -> bool {
    let s = a.scale.max(b.scale);
    matches!((a.rescale(s), b.rescale(s)), (Ok(x), Ok(y)) if x.minor == y.minor)
}

/// A percentage like "15%", "١٥٪", "15": the number, as Money.
fn rate_of(raw: &str) -> Option<Money> {
    let s: String = raw.chars().filter(|c| !matches!(c, '%' | '٪')).collect();
    clean_money(s.trim(), Some("ANY"))
}

/// The sum of the line totals over every line table.
#[derive(Debug, Clone, Copy)]
enum Sum {
    NoTable,
    /// Some table's totals could not be added up: nothing after it counts.
    Unreadable,
    Value(Money),
}

/// A money field: not printed, printed but unreadable, or read.
enum Fld<'a> {
    Absent,
    Unreadable(&'a Field),
    Value(&'a Field, Money),
}

pub fn is_invoice(doc: &Document) -> bool {
    doc.fields.iter().any(|f| f.key.starts_with("invoice_") || matches!(f.key.as_str(), "subtotal" | "vat" | "vat_rate"))
        || doc.tables.iter().any(|t| t.column(Role::Quantity).is_some() && t.column(Role::UnitPrice).is_some())
}

impl Check for Invoice {
    fn id(&self) -> &'static str {
        "invoice"
    }
    fn reasons(&self) -> &'static [Reason] {
        REASONS
    }
    fn run(&self, doc: &Document) -> Vec<Flag> {
        let mut out = Vec::new();
        if !is_invoice(doc) {
            return out;
        }
        let cur = currency(doc);
        let mut lines_sum = Sum::NoTable;
        for t in &doc.tables {
            let (Some(q), Some(p), Some(a)) = (t.column(Role::Quantity), t.column(Role::UnitPrice), t.column(Role::Amount)) else { continue };
            let tax = t.column(Role::Tax);
            let mut rates: Vec<(Money, String)> = Vec::new();
            for r in t.rows.iter().filter(|r| r.kind == RowKind::Data) {
                let get = |k: &str| r.cell(k).and_then(|c| cell_money(c, Some("ANY")));
                let text = |k: &str| r.cell(k).map(display_text).unwrap_or("").trim();
                let araw = text(&a.key);
                let line =
                    |reason: &str| Flag::new("invoice", reason).at(&CellRef::new(&t.id, &r.id, &a.key)).crop(r.cell(&a.key).and_then(|c| c.crop_ref.as_ref()));
                let (Some(qv), Some(pv), Some(av)) = (get(&q.key), get(&p.key), get(&a.key)) else {
                    // A lump-sum line (no quantity and no price) has nothing to multiply.
                    // Anything else that cannot be read is "not checkable", never skipped.
                    let (qt, pt) = (text(&q.key), text(&p.key));
                    if !(qt.is_empty() && pt.is_empty()) {
                        out.push(line("inv_line_unreadable").arg("qty", qt).arg("price", pt).arg("raw", araw));
                    }
                    continue;
                };
                // Too big to multiply: say so, never pass it.
                let Some(expected) = mul(qv, pv) else {
                    out.push(line("inv_line_unchecked").arg("raw", araw).warn());
                    continue;
                };
                if !exact_eq(expected, av) {
                    out.push(
                        line("inv_line")
                            .arg("qty", r.cell(&q.key).map(display_text).unwrap_or(""))
                            .arg("price", r.cell(&p.key).map(display_text).unwrap_or(""))
                            .arg("expected", numparse::show_like(araw, expected))
                            .arg("raw", araw)
                            .impact(av.checked_sub(expected).map(|d| d.minor_string()).unwrap_or_default()),
                    );
                }
                if let Some(tc) = tax
                    && let Some(tv) = get(&tc.key)
                    && av.minor != 0
                    && tv.minor != 0
                {
                    // Rate in basis points: tax / amount × 10000.
                    let (ta, aa) = (tv.rescale(6).ok(), av.rescale(6).ok());
                    if let (Some(ta), Some(aa)) = (ta, aa) {
                        rates.push((Money::new(ta.minor * 10_000 / aa.minor, 0), r.cell(&tc.key).map(display_text).unwrap_or("").to_string()));
                    }
                }
            }
            // Different rates by more than half a percentage point (50 bp).
            if let (Some(lo), Some(hi)) = (rates.iter().map(|r| r.0.minor).min(), rates.iter().map(|r| r.0.minor).max())
                && hi - lo > 50
            {
                let list: Vec<String> = {
                    let mut v: Vec<i128> = rates.iter().map(|r| r.0.minor).collect();
                    v.sort_unstable();
                    v.dedup();
                    v.iter().map(|bp| format!("{}.{:02}%", bp / 100, bp % 100)).collect()
                };
                out.push(Flag::new("invoice", "inv_vat_lines").on_table(&t.id).arg("rates", list.join("، ")).warn());
            }
            // An unreadable table poisons the sum for good: a later table never restarts it.
            lines_sum = match (lines_sum, column_sum(t, Role::Amount)) {
                (Sum::Unreadable, _) | (_, None) => Sum::Unreadable,
                (Sum::NoTable, Some(b)) => Sum::Value(b),
                (Sum::Value(a), Some(b)) => a.checked_add(b).map_or(Sum::Unreadable, Sum::Value),
            };
        }
        let read = |key: &str| match field(doc, key) {
            None => Fld::Absent,
            Some(f) => match field_money(f, cur) {
                Some(m) => Fld::Value(f, m),
                None => Fld::Unreadable(f),
            },
        };
        let (sub, vat, total) = (read("subtotal"), read("vat"), read("total"));
        // A money field we cannot read is a flag of its own…
        for f in [&sub, &vat, &total] {
            if let Fld::Unreadable(f) = f {
                out.push(field_flag("invoice", "inv_field_unreadable", f));
            }
        }
        // …and so is every comparison it (or an unreadable line table) stops.
        let unchecked = |f: &Field, why: &str| field_flag("invoice", "inv_unchecked", f).arg("why", why);
        match (&sub, lines_sum) {
            (Fld::Value(f, s), Sum::Value(l)) if !s.same_value(l) => out.push(
                field_flag("invoice", "inv_subtotal", f)
                    .arg("expected", numparse::show_like(field_raw(f), l))
                    .impact(s.checked_sub(l).map(|d| d.minor_string()).unwrap_or_default()),
            ),
            (Fld::Value(f, _), Sum::Unreadable) => out.push(unchecked(f, "lines")),
            _ => {}
        }
        // The base of the total: the subtotal if printed, else the lines.
        let base: Result<Option<Money>, &str> = match (&sub, lines_sum) {
            (Fld::Value(_, s), _) => Ok(Some(*s)),
            (Fld::Unreadable(_), _) => Err("subtotal"),
            (Fld::Absent, Sum::Value(l)) => Ok(Some(l)),
            (Fld::Absent, Sum::Unreadable) => Err("lines"),
            (Fld::Absent, Sum::NoTable) => Ok(None),
        };
        if let Fld::Value(f, tv) = &total {
            // Subtotal + VAT; with no VAT line, the subtotal (or the lines) must be the total.
            let expected = match (base, &vat) {
                (Err(why), _) => Err(why),
                (_, Fld::Unreadable(_)) => Err("vat"),
                (Ok(Some(b)), Fld::Value(_, v)) => Ok(b.checked_add(*v).ok()),
                (Ok(Some(b)), Fld::Absent) => Ok(Some(b)),
                (Ok(None), _) => Ok(None),
            };
            match expected {
                Err(why) => out.push(unchecked(f, why)),
                Ok(Some(e)) if !e.same_value(*tv) => out.push(
                    field_flag("invoice", "inv_total", f)
                        .arg("expected", numparse::show_like(field_raw(f), e))
                        .impact(tv.checked_sub(e).map(|d| d.minor_string()).unwrap_or_default()),
                ),
                _ => {}
            }
        }
        if let Fld::Value(f, v) = &vat
            && let Some(rf) = field(doc, "vat_rate")
        {
            match (rate_of(field_raw(rf)), base) {
                (None, _) => out.push(field_flag("invoice", "inv_field_unreadable", rf)),
                (_, Err(why)) => out.push(unchecked(f, why)),
                (Some(rate), Ok(Some(s))) => {
                    if let Some(e) = mul(s, rate).map(|m| Money::new(m.minor, m.scale + 2)).and_then(|m| round_to(m, v.scale))
                        && e.checked_sub(*v).map_or(true, |d| d.minor.abs() > 1)
                    {
                        out.push(field_flag("invoice", "inv_vat_rate", f).arg("rate", rate).arg("expected", numparse::show_like(field_raw(f), e)));
                    }
                }
                (Some(_), Ok(None)) => {}
            }
        }
        match field(doc, "invoice_no") {
            Some(f) if field_raw(f).chars().any(|c| c.is_ascii_digit() || ('٠'..='٩').contains(&c)) => {}
            Some(f) => out.push(field_flag("invoice", "inv_no_number", f).warn()),
            None => out.push(Flag::new("invoice", "inv_no_number").warn()),
        }
        match field(doc, "invoice_date") {
            Some(f) if parse_date(field_raw(f), true).is_err() && parse_date(field_raw(f), false).is_err() => {
                out.push(field_flag("invoice", "inv_bad_date", f))
            }
            Some(_) => {}
            None => out.push(Flag::new("invoice", "inv_no_date").warn()),
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::Field;
    use model::Shape;
    use model::build::{doc, table};

    fn invoice(lines: &[&[&str]], fields: &[(&str, &str)]) -> Vec<(String, Option<String>)> {
        let t = table(
            "t0",
            Shape::NoTotal,
            &[("details", Role::Details), ("qty", Role::Quantity), ("price", Role::UnitPrice), ("amount", Role::Amount), ("tax", Role::Tax)],
            lines,
        );
        let mut d = doc(vec![t]);
        d.fields = fields.iter().map(|(k, v)| Field { key: (*k).into(), raw: (*v).into(), ..Default::default() }).collect();
        Invoice.run(&d).into_iter().map(|f| (f.reason, f.cell)).collect()
    }

    const OK_FIELDS: [(&str, &str); 6] =
        [("invoice_no", "INV-0042"), ("invoice_date", "04/11/2026"), ("subtotal", "100,000"), ("vat_rate", "15%"), ("vat", "15,000"), ("total", "115,000")];

    #[test]
    fn consistent_invoice_is_silent() {
        let lines: &[&[&str]] = &[&["ورق", "10", "5,000", "50,000", "7,500"], &["حبر", "2", "25,000", "50,000", "7,500"]];
        assert!(invoice(lines, &OK_FIELDS).is_empty(), "{:?}", invoice(lines, &OK_FIELDS));
    }

    #[test]
    fn every_inconsistency_is_a_flag() {
        let lines: &[&[&str]] = &[&["ورق", "10", "5,000", "55,000", "7,500"], &["حبر", "2", "25,000", "50,000", "5,000"]];
        let fields =
            [("invoice_no", "رقم"), ("invoice_date", "32/13/2026"), ("subtotal", "100,000"), ("vat_rate", "15%"), ("vat", "14,000"), ("total", "116,000")];
        let r = invoice(lines, &fields);
        let has = |k: &str, at: Option<&str>| r.iter().any(|(a, b)| a == k && b.as_deref() == at);
        assert!(has("inv_line", Some("t0/r0/amount")), "{r:?}");
        assert!(has("inv_vat_lines", Some("t0")));
        assert!(has("inv_subtotal", Some("field/subtotal")), "lines add to 105,000");
        assert!(has("inv_total", Some("field/total")));
        assert!(has("inv_vat_rate", Some("field/vat")));
        assert!(has("inv_no_number", Some("field/invoice_no")));
        assert!(has("inv_bad_date", Some("field/invoice_date")));
    }

    #[test]
    fn unreadable_fields_stop_comparisons_with_a_flag() {
        let lines: &[&[&str]] = &[&["ورق", "10", "5,000", "50,000", ""], &["حبر", "2", "25,000", "50,000", ""]];
        let base = [("invoice_no", "INV-1"), ("invoice_date", "04/11/2026")];
        let with = |extra: &[(&'static str, &'static str)]| {
            let mut f: Vec<(&str, &str)> = base.to_vec();
            f.extend_from_slice(extra);
            invoice(lines, &f)
        };
        // VAT unreadable: the total cannot be compared, and says so.
        let r = with(&[("subtotal", "100,000"), ("vat", "15,0OO"), ("total", "115,000")]);
        assert!(r.contains(&("inv_field_unreadable".into(), Some("field/vat".into()))), "{r:?}");
        assert!(r.contains(&("inv_unchecked".into(), Some("field/total".into()))), "{r:?}");
        // Subtotal unreadable: the total says so too.
        let r = with(&[("subtotal", "1OO,000"), ("total", "100,000")]);
        assert!(r.contains(&("inv_field_unreadable".into(), Some("field/subtotal".into()))));
        assert!(r.contains(&("inv_unchecked".into(), Some("field/total".into()))));
        // All readable and consistent: nothing.
        assert!(with(&[("subtotal", "100,000"), ("vat", "15,000"), ("total", "115,000")]).is_empty());
    }

    #[test]
    fn an_unreadable_table_is_not_forgotten_by_a_later_one() {
        let ok = table(
            "t1",
            Shape::NoTotal,
            &[("details", Role::Details), ("qty", Role::Quantity), ("price", Role::UnitPrice), ("amount", Role::Amount)],
            &[&["حبر", "2", "25,000", "50,000"]],
        );
        let bad = table(
            "t0",
            Shape::NoTotal,
            &[("details", Role::Details), ("qty", Role::Quantity), ("price", Role::UnitPrice), ("amount", Role::Amount)],
            &[&["ورق", "10", "5,000", "5O,000"]],
        );
        let mut d = doc(vec![bad, ok]);
        d.fields = [("invoice_no", "INV-1"), ("invoice_date", "04/11/2026"), ("subtotal", "50,000")]
            .iter()
            .map(|(k, v)| Field { key: (*k).into(), raw: (*v).into(), ..Default::default() })
            .collect();
        let r: Vec<_> = Invoice.run(&d).into_iter().map(|f| (f.reason, f.cell)).collect();
        // The subtotal equals the later table alone; it used to pass.
        assert!(r.contains(&("inv_unchecked".into(), Some("field/subtotal".into()))), "{r:?}");
        assert!(!r.iter().any(|x| x.0 == "inv_subtotal"));
    }

    #[test]
    fn unreadable_lines_are_flagged_not_skipped() {
        let r = invoice(&[&["قلم", "1O", "1.04", "10.40", ""], &["ورق", "", "5", "50", ""], &["خدمات", "", "", "50,000", ""]], &[]);
        let lines: Vec<_> = r.iter().filter(|x| x.0 == "inv_line_unreadable").map(|x| x.1.clone().unwrap()).collect();
        assert_eq!(lines, vec!["t0/r0/amount", "t0/r1/amount"], "the lump-sum line is not a question");
    }

    #[test]
    fn line_totals_compare_exactly() {
        // 10 × 1.04 = 10.40: a total read as "10" used to pass after rounding to 0 decimals.
        let lines: &[&[&str]] = &[&["قلم", "10", "1.04", "10", ""]];
        assert_eq!(invoice(lines, &[])[0], ("inv_line".to_string(), Some("t0/r0/amount".to_string())));
        assert!(invoice(&[&["قلم", "10", "1.04", "10.40", ""]], &[]).iter().all(|x| x.0 != "inv_line"));
        assert!(invoice(&[&["قلم", "10", "1.04", "10.400", ""]], &[]).iter().all(|x| x.0 != "inv_line"), "same value, more zeros");
        // 3 × 33.333 = 99.999, printed 100.00: the user confirms it, we do not assume it.
        let r = invoice(&[&["خدمة", "3", "33.333", "100.00", ""]], &[]);
        assert_eq!(r[0].0, "inv_line");
        assert_eq!(r[1..], [("inv_no_number".to_string(), None), ("inv_no_date".to_string(), None)]);
    }

    #[test]
    fn not_an_invoice_is_not_checked() {
        let d = doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Amount)], &[&["1"]])]);
        assert!(Invoice.run(&d).is_empty());
    }
}
