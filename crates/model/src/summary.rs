//! Document summary and the Match bar state. Green ("consistent") needs a
//! reconciliation target, a difference of 0 and no open flags. The grey state's wording says only
//! what the document shows (`no_target_bar`).

use crate::{Document, Money, Reason, Role, RowKind, Severity, Shape, State, Table};

pub(crate) static REASONS: &[Reason] = &[
    Reason { key: "mb_consistent", ar: "متّسق مع المجموع المطبوع", en: "Consistent with the printed total" },
    Reason { key: "mb_consistent_balance", ar: "متّسق مع الرصيد الجاري", en: "Consistent with the running balance" },
    Reason { key: "mb_open", ar: "{n} ملاحظات تحتاج مراجعة", en: "{n} flags need review" },
    Reason { key: "mb_mismatch", ar: "الفرق عن المجموع المطبوع: {diff}", en: "Difference from the printed total: {diff}" },
    Reason {
        key: "mb_no_total", ar: "لا يوجد مجموع مطبوع للمطابقة؛ كل مبلغ قُرئ مرتين", en: "No printed total to check against; every amount was read twice"
    },
    Reason {
        key: "mb_no_total_unchecked",
        ar: "لا يوجد مجموع مطبوع للمطابقة؛ قارن المبالغ بالأصل",
        en: "No printed total to check against; compare the amounts with the original",
    },
    Reason {
        key: "mb_total_unchecked",
        ar: "تعذّرت مطابقة المبالغ مع المجموع المطبوع أو الرصيد؛ قارنها بالأصل",
        en: "The amounts could not be compared with the printed total or balance; compare them with the original",
    },
    Reason { key: "mb_empty", ar: "لم يُعثر على أي صف", en: "No rows were found" },
    Reason { key: "mb_document", ar: "مستند بلا جداول: لا مجاميع للمطابقة", en: "A document without tables: no totals to check" },
    Reason { key: "user_edit", ar: "عدّلتَ هذه القيمة يدويًا", en: "You edited this value by hand" },
    // Readers by slot, for a flag's `{slot}` (`reason_text` and the UI use these, never the slot's name).
    Reason { key: "slot_TextLayer", ar: "طبقة النص", en: "text layer" },
    Reason { key: "slot_NumA", ar: "الأرقام اللاتينية الأول", en: "first Western-digit" },
    Reason { key: "slot_NumB", ar: "الأرقام اللاتينية الثاني", en: "second Western-digit" },
    Reason { key: "slot_IndicA", ar: "الأرقام الهندية الأول", en: "first Arabic-Indic-digit" },
    Reason { key: "slot_IndicB", ar: "الأرقام الهندية الثاني", en: "second Arabic-Indic-digit" },
    Reason { key: "slot_Text", ar: "النص", en: "text" },
    // Column role labels (used by exporters when the printed header is unknown).
    Reason { key: "col_serial", ar: "ت", en: "No." },
    Reason { key: "col_date", ar: "التاريخ", en: "Date" },
    Reason { key: "col_details", ar: "التفاصيل", en: "Details" },
    Reason { key: "col_debit", ar: "مدين", en: "Debit" },
    Reason { key: "col_credit", ar: "دائن", en: "Credit" },
    Reason { key: "col_amount", ar: "المبلغ", en: "Amount" },
    Reason { key: "col_balance", ar: "الرصيد", en: "Balance" },
    Reason { key: "col_other", ar: "أخرى", en: "Other" },
    Reason { key: "col_quantity", ar: "الكمية", en: "Quantity" },
    Reason { key: "col_unit_price", ar: "سعر الوحدة", en: "Unit price" },
    Reason { key: "col_tax", ar: "الضريبة", en: "Tax" },
    // Words used by every exporter.
    Reason { key: "exp_data", ar: "البيانات", en: "Data" },
    Reason { key: "exp_review", ar: "مراجعة", en: "Review" },
    Reason { key: "exp_cell", ar: "الخلية", en: "Cell" },
    Reason { key: "exp_original", ar: "الأصل", en: "Original" },
    Reason { key: "exp_value", ar: "القيمة المعتمدة", en: "Value used" },
    Reason { key: "exp_reason", ar: "السبب", en: "Reason" },
    Reason { key: "exp_status", ar: "الحالة", en: "Status" },
    Reason { key: "exp_crop", ar: "صورة الخلية", en: "Cell image" },
    Reason { key: "exp_total", ar: "المجموع", en: "Total" },
    Reason { key: "exp_printed_total", ar: "المجموع المطبوع", en: "Printed total" },
    Reason { key: "exp_table", ar: "جدول {n}", en: "Table {n}" },
    Reason { key: "exp_no_flags", ar: "لا توجد ملاحظات", en: "Nothing to review" },
    Reason { key: "st_open", ar: "تحتاج مراجعة", en: "Needs review" },
    Reason { key: "st_accepted", ar: "قُبل الاقتراح", en: "Suggestion accepted" },
    Reason { key: "st_kept", ar: "أُبقي الأصل", en: "Original kept" },
    Reason { key: "st_edited", ar: "عُدّل يدويًا", en: "Edited by hand" },
];

/// Translate a column role.
pub fn role_key(r: crate::Role) -> &'static str {
    use crate::Role::*;
    match r {
        Serial => "col_serial",
        Date => "col_date",
        Details => "col_details",
        Debit => "col_debit",
        Credit => "col_credit",
        Amount => "col_amount",
        Balance => "col_balance",
        Other => "col_other",
        Quantity => "col_quantity",
        UnitPrice => "col_unit_price",
        Tax => "col_tax",
    }
}

pub fn status_key(s: &crate::FlagStatus) -> &'static str {
    use crate::FlagStatus::*;
    match s {
        Open => "st_open",
        Accepted => "st_accepted",
        Kept => "st_kept",
        Edited => "st_edited",
    }
}

/// Difference that should be zero, in minor units, for a table:
/// - totals_only: Σ amount − printed total;
/// - balance: closing − (opening + Σcredit − Σdebit);
/// - no_total: `None`.
///
/// `None` also when any needed value is missing (unparsed): that is never "0".
pub fn table_diff(t: &Table) -> Option<Money> {
    let data = || t.rows.iter().filter(|r| r.kind == RowKind::Data);
    let money = |row: &crate::Row, role: Role| -> Option<Option<Money>> {
        let col = t.column(role)?;
        Some(row.cell(&col.key).and_then(|c| c.effective()).and_then(|v| v.money()))
    };
    match t.shape {
        Shape::NoTotal => None,
        Shape::TotalsOnly => {
            let p = t.printed_total.as_ref()?;
            let total = Money::from_parts(p.minor.as_deref()?, p.scale).ok()?;
            let role = p.col.as_deref().and_then(|k| t.columns.iter().find(|c| c.key == k)).map(|c| c.role).unwrap_or(Role::Amount);
            let mut sum = Money::default();
            for r in data() {
                let v = money(r, role)??;
                sum = sum.checked_add(v).ok()?;
            }
            sum.checked_sub(total).ok()
        }
        Shape::Balance => {
            let rows: Vec<_> = data().collect();
            let last = rows.last()?;
            let closing = money(last, Role::Balance)??;
            let delta = |r: &crate::Row| -> Option<Money> {
                if t.column(Role::Debit).is_some() || t.column(Role::Credit).is_some() {
                    let cr = match money(r, Role::Credit) {
                        Some(v) => v.unwrap_or_default(),
                        None => Money::default(),
                    };
                    let dr = match money(r, Role::Debit) {
                        Some(v) => v.unwrap_or_default(),
                        None => Money::default(),
                    };
                    // An empty debit/credit cell is legitimately 0, but an unparsed one is not:
                    for role in [Role::Credit, Role::Debit] {
                        if let Some(col) = t.column(role)
                            && let Some(c) = r.cell(&col.key)
                            && !c.raw.trim().is_empty()
                            && c.effective().and_then(|v| v.money()).is_none()
                        {
                            return None;
                        }
                    }
                    cr.checked_sub(dr).ok()
                } else {
                    money(r, Role::Amount)?
                }
            };
            let opening = match &t.opening_balance {
                Some(p) => Money::from_parts(p.minor.as_deref()?, p.scale).ok()?,
                None => money(rows[0], Role::Balance)??.checked_sub(delta(rows[0])?).ok()?,
            };
            let mut run = opening;
            for r in &rows {
                run = run.checked_add(delta(r)?).ok()?;
            }
            closing.checked_sub(run).ok()
        }
    }
}

/// Whether every amount in the document has two readings, and none sits in a column the money
/// rules skipped. Nothing is claimed for a document with no amounts. A text layer has one reading
/// per cell; a blank cell with no reading is no amount, but a reader that saw ink and returned
/// nothing has not read one. `num_column_*` flags are those of `checks/numbers`: a whole column of
/// what looks like money, which stays unread and unchecked after it is kept.
fn every_amount_read_twice(doc: &Document) -> bool {
    if doc.flags.iter().any(|f| f.reason.starts_with("num_column_")) {
        return false;
    }
    let mut amounts = 0usize;
    for t in &doc.tables {
        for col in t.columns.iter().filter(|c| c.role.is_money()) {
            for row in t.rows.iter().filter(|r| r.kind == RowKind::Data) {
                let Some(c) = row.cell(&col.key) else { continue };
                if c.raw.trim().is_empty() && c.reads.is_empty() {
                    continue;
                }
                amounts += 1;
                if c.reads.iter().filter(|r| !r.raw.trim().is_empty()).count() < 2 {
                    return false;
                }
            }
        }
    }
    amounts > 0
}

/// The grey bar: rows, nothing open, no mismatch, and nothing that could be reconciled.
fn no_target_bar(doc: &Document, target_unchecked: bool) -> &'static str {
    if target_unchecked {
        "mb_total_unchecked"
    } else if every_amount_read_twice(doc) {
        "mb_no_total"
    } else {
        "mb_no_total_unchecked"
    }
}

pub fn recompute_summary(doc: &mut Document) {
    let rows: u32 = doc.tables.iter().map(|t| t.rows.iter().filter(|r| r.kind == RowKind::Data).count() as u32).sum();
    let open = doc.flags.iter().filter(|f| f.is_open()).count() as u32;
    let open_err = doc.flags.iter().filter(|f| f.is_open() && f.severity == Severity::Error).count();

    let mut checkable = !doc.tables.is_empty();
    let mut mismatch: Option<Money> = None;
    let mut total_diff = Money::default();
    let mut any_balance = false;
    // A printed total or a running balance is there, and the difference from it cannot be computed.
    let mut target_unchecked = false;
    for t in &doc.tables {
        if t.shape == Shape::NoTotal {
            checkable = false;
            continue;
        }
        any_balance |= t.shape == Shape::Balance;
        match table_diff(t) {
            Some(d) => {
                total_diff = total_diff.checked_add(d).unwrap_or(d);
                if !d.is_zero() && mismatch.is_none() {
                    mismatch = Some(d);
                }
            }
            None => {
                checkable = false;
                target_unchecked |= t.shape == Shape::Balance || t.printed_total.is_some();
            }
        }
    }

    let has_text = !doc.blocks.is_empty() || !doc.fields.is_empty();
    let (state, bar) = if rows == 0 && has_text {
        if open_err > 0 || open > 0 { (State::Open, "mb_open") } else { (State::Document, "mb_document") }
    } else if rows == 0 {
        (State::Empty, "mb_empty")
    } else if mismatch.is_some() {
        (State::Mismatch, "mb_mismatch")
    } else if open_err > 0 || open > 0 {
        (State::Open, "mb_open")
    } else if checkable {
        (State::Consistent, if any_balance { "mb_consistent_balance" } else { "mb_consistent" })
    } else {
        (State::NoTotal, no_target_bar(doc, target_unchecked))
    };
    doc.summary.rows = rows;
    doc.summary.open = open;
    doc.summary.state = state;
    doc.summary.match_bar = bar.to_string();
    doc.summary.diff = if checkable || mismatch.is_some() { Some(mismatch.unwrap_or(total_diff).to_string()) } else { None };
}
