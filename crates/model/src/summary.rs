//! Document summary and the Match bar state. Green ("consistent") needs a
//! reconciliation target, a difference of 0 and no open flags.

use crate::{Document, Money, Reason, Role, Row, RowKind, Severity, Shape, State, Table};

pub(crate) static REASONS: &[Reason] = &[
    Reason { key: "mb_consistent", ar: "متّسق مع المجموع المطبوع", en: "Consistent with the printed total" },
    Reason { key: "mb_consistent_balance", ar: "متّسق مع الرصيد الجاري", en: "Consistent with the running balance" },
    Reason { key: "mb_open", ar: "{n} ملاحظات تحتاج مراجعة", en: "{n} flags need review" },
    Reason { key: "mb_mismatch", ar: "الفرق عن المجموع المطبوع: {diff}", en: "Difference from the printed total: {diff}" },
    Reason {
        key: "mb_no_total", ar: "لا يوجد مجموع مطبوع للمطابقة؛ كل مبلغ قُرئ مرتين", en: "No printed total to check against; every amount was read twice"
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

/// The money in a row's cell of the column with `role`: `None` when the table has no such
/// column, `Some(None)` when the cell is empty or unparsed.
fn money(t: &Table, row: &Row, role: Role) -> Option<Option<Money>> {
    let col = t.column(role)?;
    Some(row.cell(&col.key).and_then(|c| c.effective()).and_then(|v| v.money()))
}

/// How much a row moves the running balance: credit − debit (an empty side is 0, an
/// unparsed one is unknown), else the amount.
fn delta(t: &Table, r: &Row) -> Option<Money> {
    if t.column(Role::Debit).is_some() || t.column(Role::Credit).is_some() {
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
        let side = |role| money(t, r, role).flatten().unwrap_or_default();
        side(Role::Credit).checked_sub(side(Role::Debit)).ok()
    } else {
        money(t, r, Role::Amount)?
    }
}

/// A balance table printed newest first: the running balance reads from the bottom up
/// (each row's balance is the one below it moved by this row's amount). The rows decide, in
/// either direction of the amounts; with no row to tell (every row broken, or one row), the
/// dates do: newest first only when they never go up and the first is later than the last.
pub fn newest_first(t: &Table) -> bool {
    let rows: Vec<&Row> = t.rows.iter().filter(|r| r.kind == RowKind::Data).collect();
    let bal: Vec<Option<Money>> = rows.iter().map(|r| money(t, r, Role::Balance).flatten()).collect();
    let d: Vec<Option<Money>> = rows.iter().map(|r| delta(t, r).filter(|d| !d.is_zero())).collect();
    // |b − a| = |d|, whichever way the amounts move the balance.
    let moves = |a: Option<Money>, b: Option<Money>, d: Option<Money>| match (a, b, d) {
        (Some(a), Some(b), Some(d)) => b.checked_sub(a).is_ok_and(|x| x.same_value(d) || x.same_value(Money::new(-d.minor, d.scale))),
        _ => false,
    };
    let (mut down, mut up) = (0usize, 0usize);
    for i in 1..rows.len() {
        let (fwd, back) = (moves(bal[i - 1], bal[i], d[i]), moves(bal[i - 1], bal[i], d[i - 1]));
        // A pair both ways (the same amount twice) says nothing.
        match (fwd, back) {
            (true, false) => down += 1,
            (false, true) => up += 1,
            _ => {}
        }
    }
    if down != up {
        return up > down;
    }
    let Some(col) = t.column(Role::Date) else { return false };
    let dates: Vec<&str> = rows
        .iter()
        .filter_map(|r| match r.cell(&col.key)?.effective()? {
            crate::Value::Date { iso, .. } => Some(iso.as_str()),
            _ => None,
        })
        .collect();
    dates.len() >= 2 && dates.windows(2).all(|w| w[0] >= w[1]) && dates.first() > dates.last()
}

/// The printed total's own difference (see [`table_diff`], without the side totals).
pub fn printed_total_diff(t: &Table) -> Option<Money> {
    let data = || t.rows.iter().filter(|r| r.kind == RowKind::Data);
    match t.shape {
        Shape::NoTotal => None,
        Shape::TotalsOnly => {
            let p = t.printed_total.as_ref()?;
            let total = Money::from_parts(p.minor.as_deref()?, p.scale).ok()?;
            let role = p.col.as_deref().and_then(|k| t.columns.iter().find(|c| c.key == k)).map(|c| c.role).unwrap_or(Role::Amount);
            let key = &t.column(role)?.key;
            let mut sum = Money::default();
            for r in data() {
                // An empty cell is 0 (a ledger's debit on a credit row), an unparsed one unknown.
                let c = r.cell(key)?;
                if c.raw.trim().is_empty() && c.fix.is_none() {
                    continue;
                }
                sum = sum.checked_add(c.effective()?.money()?).ok()?;
            }
            sum.checked_sub(total).ok()
        }
        Shape::Balance => {
            // In time order: oldest first.
            let mut rows: Vec<_> = data().collect();
            if newest_first(t) {
                rows.reverse();
            }
            let last = rows.last()?;
            let closing = money(t, last, Role::Balance)??;
            let opening = match &t.opening_balance {
                Some(p) => Money::from_parts(p.minor.as_deref()?, p.scale).ok()?,
                None => money(t, rows[0], Role::Balance)??.checked_sub(delta(t, rows[0])?).ok()?,
            };
            let mut run = opening;
            for r in &rows {
                run = run.checked_add(delta(t, r)?).ok()?;
            }
            closing.checked_sub(run).ok()
        }
    }
}

/// Printed totals per side: the total row under a statement or ledger (the last row, a
/// subtotal row, that the printed total was read from) also prints the total of each other
/// amount column (total debit next to total credit). One net figure would let a debit and a
/// credit misread by the same amount cancel out, so each side is reconciled on its own:
/// (column key, Σ rows − printed side total), the difference `None` when a value is missing.
/// A side total that equals the rows since the previous subtotal row (a page total) also
/// agrees, as in the subtotals check. The printed total's own column is not repeated here in a
/// totals_only table: [`printed_total_diff`] has it.
pub fn side_total_diffs(t: &Table) -> Vec<(String, Option<Money>)> {
    let Some(p) = &t.printed_total else { return vec![] };
    let Some(total_row) = t.rows.last().filter(|r| r.kind == RowKind::Subtotal) else { return vec![] };
    // The row the printed total came from: its cell in the total's column reads the same.
    if !p.col.as_deref().and_then(|k| total_row.cell(k)).is_some_and(|c| c.raw.trim() == p.raw.trim()) {
        return vec![];
    }
    let mut out = Vec::new();
    for c in t.columns.iter().filter(|c| matches!(c.role, Role::Amount | Role::Debit | Role::Credit)) {
        if t.shape == Shape::TotalsOnly && p.col.as_deref() == Some(c.key.as_str()) {
            continue;
        }
        let Some(cell) = total_row.cell(&c.key).filter(|x| !x.raw.trim().is_empty() || x.fix.is_some()) else { continue };
        let printed = cell.effective().and_then(|v| v.money());
        let (mut running, mut page) = (Some(Money::default()), Some(Money::default()));
        for r in &t.rows[..t.rows.len() - 1] {
            let Some(x) = r.cell(&c.key) else { continue };
            if x.raw.trim().is_empty() && x.fix.is_none() {
                continue;
            }
            match r.kind {
                RowKind::Data => {
                    let v = x.effective().and_then(|v| v.money());
                    running = running.zip(v).and_then(|(a, b)| a.checked_add(b).ok());
                    page = page.zip(v).and_then(|(a, b)| a.checked_add(b).ok());
                }
                RowKind::Subtotal => page = Some(Money::default()),
            }
        }
        let diff = match printed {
            Some(pr) if page.is_some_and(|pg| pg.same_value(pr)) => Some(Money::default()),
            Some(pr) => running.and_then(|run| run.checked_sub(pr).ok()),
            None => None,
        };
        out.push((c.key.clone(), diff));
    }
    out
}

/// Difference that should be zero, in minor units, for a table:
/// - totals_only: Σ amount − printed total;
/// - balance: closing − (opening + Σcredit − Σdebit), in time order (a statement printed
///   newest first is read from the bottom up);
/// - no_total: `None`.
///
/// Then each printed side total ([`side_total_diffs`]): the first difference that is not zero
/// is the table's. `None` also when any needed value is missing (unparsed): that is never "0".
pub fn table_diff(t: &Table) -> Option<Money> {
    let main = printed_total_diff(t)?;
    if !main.is_zero() {
        return Some(main);
    }
    for (_, d) in side_total_diffs(t) {
        let d = d?;
        if !d.is_zero() {
            return Some(d);
        }
    }
    Some(main)
}

/// The reason of the page-level flag a page gets when it holds numbers but no table was found to
/// hold them (the `no-table` check). Its numbers have nothing to be reconciled against: a document
/// with such a page is never "consistent", even after the flag is decided.
pub const TABLE_NOT_DETECTED: &str = "ntb_table_not_detected";

pub fn recompute_summary(doc: &mut Document) {
    let rows: u32 = doc.tables.iter().map(|t| t.rows.iter().filter(|r| r.kind == RowKind::Data).count() as u32).sum();
    let open = doc.flags.iter().filter(|f| f.is_open()).count() as u32;
    let open_err = doc.flags.iter().filter(|f| f.is_open() && f.severity == Severity::Error).count();

    let mut checkable = !doc.tables.is_empty() && !doc.flags.iter().any(|f| f.reason == TABLE_NOT_DETECTED);
    let mut mismatch: Option<Money> = None;
    let mut total_diff = Money::default();
    let mut any_balance = false;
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
            None => checkable = false,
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
        (State::NoTotal, "mb_no_total")
    };
    doc.summary.rows = rows;
    doc.summary.open = open;
    doc.summary.state = state;
    doc.summary.match_bar = bar.to_string();
    doc.summary.diff = if checkable || mismatch.is_some() { Some(mismatch.unwrap_or(total_diff).to_string()) } else { None };
}
