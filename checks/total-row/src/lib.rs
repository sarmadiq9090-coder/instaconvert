//! Total row. A printed total that no check ever sees as a total goes wrong without a flag:
//!
//! - `trow_sum_as_data`: the table has no printed total, and its last row (or the one before its
//!   amount in words «فقط … لا غير» or a net line «الصافي») is the total read as an ordinary row (its label misread, «المج» for «المجموع», so the reader kept it as data). Its
//!   amount has the digits of the sum of the rows above it, and the row is unlike them (no serial
//!   or date where they have one, no details, or a total's label). Nothing was reconciled.
//! - `trow_label_as_data`: the same row by its label and its missing serial and date, when its
//!   amount does not give the sum (the total itself may be misread too).
//! - `trow_total_decimals`: a printed total with a different number of decimal places from the
//!   amounts of its column (٥٬٧٣٦٬٦٠٢٫٣ for ٥٬٧٣٦٬٦٠٢٫٦٣): a digit was lost or added. The numbers
//!   check asks this of cells; the printed total is not a cell.
//!
//! - `trow_cell_unreadable`: a money cell of a total or balance row (the opening balance, a page
//!   total, the total) that does not read as a clean number («٧٨٦٬٠٠٠٫٬٠٠»). The numbers check
//!   reads data rows only, and a balance table's total row is no printed total: no other check
//!   ever reads these cells.
//! - `trow_total_decimals` on a cell: a money cell of a total or balance row with another number
//!   of decimal places than its column's amounts («1,000.000» among whole amounts).
//! - `trow_cell_mismatch`: a money cell of the table's last total row that does not agree with its
//!   column: the closing balance in a balance column, or the column's sum (of the whole table, or
//!   of the rows since the previous total row) in a tax or price column. Amount, debit and credit
//!   totals are the subtotals check's `sub_total_mismatch`: one wrong total, one error.
//!
//! Flags only, on the table (the table's total is what is in question); nothing is suggested,
//! since the repair is the table's structure, not a value. The two cell rules flag the cell, so
//! Review and every export mark the very figure in doubt: a total is never wrong in silence.

use check_common::{Settled, cell_money, column_marks, fold};
use linkme::distributed_slice;
use model::walk::{display_text, header};
use model::{CHECKS, Cell, CellRef, Check, Column, Document, Flag, Lang, Money, Reason, Role, Row, RowKind, Shape, Table, newest_first};
use numparse::{CurrencyRules, parse_amount_in};

pub struct TotalRow;

#[distributed_slice(CHECKS)]
static TOTAL_ROW: &dyn Check = &TotalRow;

static REASONS: &[Reason] = &[
    Reason {
        key: "trow_sum_as_data",
        ar: "يبدو أن الصف «{label}» في آخر الجدول هو مجموع الجدول قُرئ صفًّا عاديًّا: «{raw}» في عمود «{column}» له أرقام مجموع الصفوف التي فوقه ({sum})، فلم يُطابَق الجدول مع مجموعه. قارنه بالأصل",
        en: "The row “{label}” at the end of the table looks like the table's total read as an ordinary row: “{raw}” in column “{column}” has the digits of the sum of the rows above it ({sum}), so the table was not reconciled with its total. Compare it with the original",
    },
    Reason {
        key: "trow_label_as_data",
        ar: "يبدو أن الصف «{label}» في آخر الجدول هو سطر المجموع قُرئ صفًّا عاديًّا (لا تسلسل فيه ولا تاريخ)، فلم يُطابَق الجدول مع مجموعه. قارنه بالأصل",
        en: "The row “{label}” at the end of the table looks like the total line read as an ordinary row (no serial and no date), so the table was not reconciled with its total. Compare it with the original",
    },
    Reason {
        key: "trow_total_decimals",
        ar: "في المجموع المطبوع «{raw}» {got} من المراتب العشرية، وفي مبالغ عمود «{column}» {expected}: ربما سقط رقم أو زاد، فقارنه بالأصل",
        en: "The printed total “{raw}” has {got} decimal places, but the amounts in column “{column}” have {expected}: a digit may have been lost or added, so compare it with the original",
    },
    Reason {
        key: "trow_cell_unreadable",
        ar: "«{raw}» في صف المجموع أو الرصيد (عمود «{column}») لا يُقرأ رقمًا سليمًا؛ قارنه بالأصل",
        en: "“{raw}” in a total or balance row (column “{column}”) does not read as a clean number; compare it with the original",
    },
    Reason {
        key: "trow_cell_mismatch",
        ar: "«{raw}» في صف المجموع (عمود «{column}») لا يتفق مع عموده الذي يعطي {expected}؛ قارنه بالأصل",
        en: "“{raw}” in the total row (column “{column}”) does not agree with its column, which gives {expected}; compare it with the original",
    },
];

/// Labels of a total line (folded with `check_common::fold` before comparing).
const TOTAL_WORDS: &[&str] = &["المجموع", "المجموع الكلي", "مجموع", "الإجمالي", "إجمالي", "total", "grand total"];

/// Share of the other rows that must have a cell for its absence on the last row to count.
const MOST: f64 = 0.8;
/// Rows above the last one needed to say what the table's rows look like.
const MIN_ABOVE: usize = 3;
/// Rows at the end of a table tried as its total (the total, its amount in words, a net line).
const TAIL: usize = 3;
/// First words of a line that may follow the total: the net or the balance, or the amount in
/// words («فقط … لا غير», "Only …"). Folded before comparing.
const AFTER_TOTAL_WORDS: &[&str] = &["الصافي", "صافي", "الرصيد", "رصيد", "فقط", "net", "balance", "only"];

impl Check for TotalRow {
    fn id(&self) -> &'static str {
        "total_row"
    }
    fn reasons(&self) -> &'static [Reason] {
        REASONS
    }
    fn run(&self, doc: &Document) -> Vec<Flag> {
        let mut out = Vec::new();
        for t in &doc.tables {
            if t.printed_total.is_none() && t.shape != Shape::TotalsOnly {
                // A totals-only table with no printed total is the totals check's `tot_missing`.
                out.extend(total_as_data(t));
            }
            out.extend(total_decimals(t));
            out.extend(total_cells(doc, t));
        }
        out
    }
}

fn is_blank(r: &Row, key: &str) -> bool {
    r.cell(key).is_none_or(|c| display_text(c).trim().is_empty())
}

/// Punctuation a label may carry around it: «المج:», "Tot.", «- المجموع -», «/المجموع».
const LABEL_PUNCT: &[char] = &[':', '.', '-', '/', '،', '؛'];

/// A total's label, or the start of one that a reader cut short («المج», "Tot").
fn total_like(label: &str) -> bool {
    let l = fold(label.trim_matches(|c: char| c.is_whitespace() || LABEL_PUNCT.contains(&c)));
    let l = l.split_whitespace().collect::<Vec<_>>().join(" ");
    if l.is_empty() {
        return false;
    }
    // Letters beyond the Arabic article: «الم» alone starts too many words.
    let core = l.strip_prefix("ال").unwrap_or(&l).chars().count();
    TOTAL_WORDS.iter().map(|w| fold(w)).any(|w| l == w || l.starts_with(&format!("{w} ")) || (w.starts_with(&l) && core >= 2 && l.chars().count() >= 3))
}

/// The row's text outside its money columns, as the pipeline reads a row's label: a total's
/// word may sit in the serial or date column, not only in the details.
fn label_cells<'a>(t: &'a Table, r: &'a Row) -> impl Iterator<Item = &'a str> {
    t.columns.iter().filter(|c| !c.role.is_money()).filter_map(|c| r.cell(&c.key)).map(|c| display_text(c).trim()).filter(|s| !s.is_empty())
}

fn row_label(t: &Table, r: &Row) -> String {
    label_cells(t, r).collect::<Vec<_>>().join(" ")
}

/// A total's label in one of the row's non-money cells, or in all of them read together.
fn labelled(t: &Table, r: &Row) -> bool {
    label_cells(t, r).any(total_like) || total_like(&row_label(t, r))
}

/// The printed amount `a` is the sum `b` but for one separator: equal; the same digits with the
/// decimal mark misplaced or misread as a group mark («١٬٣٨٥٬٧٥٠٬٧٥» for ١٬٣٨٥٬٧٥٠٫٧٥); or a
/// group mark misread as the decimal mark, three digits after it ("1,385.750" for 1,385,750).
/// Trailing zeros are digits: "1,000.00" is not a misread 1,000,000.00.
fn same_digits(a: Money, b: Money) -> bool {
    let digits = |m: Money| m.minor.unsigned_abs();
    a.same_value(b) || (a.minor != 0 && digits(a) == digits(b)) || (a.scale == 3 && Money::new(a.minor, 0).same_value(b))
}

/// The rows at the end of a table, the total first among them: a total may be followed by its
/// amount in words («فقط … لا غير») or a net or balance line («الصافي»), so the last few rows
/// with an amount are tried, each with the rows before it as the rows it sums.
fn total_as_data(t: &Table) -> Option<Flag> {
    let rows: Vec<&Row> = t.rows.iter().filter(|r| r.kind == RowKind::Data && r.cells.iter().any(|c| !display_text(c).trim().is_empty())).collect();
    let mut by_label = None;
    for i in (rows.len().saturating_sub(TAIL)..rows.len()).rev() {
        let (row, above) = (rows[i], &rows[..i]);
        if has_amount(t, row) {
            let (by_sum, label) = row_as_total(t, row, above);
            if by_sum.is_some() {
                return by_sum;
            }
            by_label = by_label.or(label);
        }
        // Only a line that may follow a total is passed over to try the row above it.
        if !follows_total(t, row) {
            break;
        }
    }
    by_label
}

fn has_amount(t: &Table, r: &Row) -> bool {
    t.columns.iter().filter(|c| matches!(c.role, Role::Amount | Role::Debit | Role::Credit)).any(|c| !is_blank(r, &c.key))
}

/// A line that may follow the total: no amount (the amount in words), a total's label, or a
/// net or balance line.
fn follows_total(t: &Table, r: &Row) -> bool {
    let first_word = |s: &str| fold(s.trim_matches(|c: char| c.is_whitespace() || LABEL_PUNCT.contains(&c))).split_whitespace().next().map(String::from);
    !has_amount(t, r) || labelled(t, r) || label_cells(t, r).filter_map(first_word).any(|w| AFTER_TOTAL_WORDS.iter().any(|a| fold(a) == w))
}

/// (the row is the total by its amount, the row is the total by its label alone).
fn row_as_total(t: &Table, last: &Row, above: &[&Row]) -> (Option<Flag>, Option<Flag>) {
    if above.len() < MIN_ABOVE {
        return (None, None);
    }
    // A cell most rows have and the last row has not (blank, or holding the total's word).
    let missing = |role: Role| {
        t.columns.iter().filter(|c| c.role == role).any(|c| {
            let have = above.iter().filter(|r| !is_blank(r, &c.key)).count();
            let none = is_blank(last, &c.key) || last.cell(&c.key).is_some_and(|x| total_like(display_text(x)));
            none && have as f64 >= MOST * above.len() as f64
        })
    };
    let label = row_label(t, last);
    let labelled = labelled(t, last);
    let no_serial_or_date = missing(Role::Serial) || missing(Role::Date);
    let unlike = labelled || no_serial_or_date || missing(Role::Details);
    if !unlike {
        return (None, None);
    }
    let flag = |reason: &str, crop| Flag::new("total_row", reason).on_table(&t.id).crop(crop).arg("label", &label);
    for c in t.columns.iter().filter(|c| matches!(c.role, Role::Amount | Role::Debit | Role::Credit)) {
        let Some(cell) = last.cell(&c.key) else { continue };
        let Some(v) = cell_money(cell, c.cur.as_deref()) else { continue };
        let mut sum = Money::default();
        let mut terms = 0;
        let mut known = true;
        for r in above {
            let Some(x) = r.cell(&c.key).filter(|x| !display_text(x).trim().is_empty()) else { continue };
            match cell_money(x, c.cur.as_deref()).and_then(|m| sum.checked_add(m).ok()) {
                Some(s) => {
                    sum = s;
                    terms += 1;
                }
                None => known = false,
            }
        }
        if known && terms >= MIN_ABOVE && !sum.is_zero() && same_digits(v, sum) {
            let f = flag("trow_sum_as_data", cell.crop_ref.as_ref())
                .arg("raw", display_text(cell).trim())
                .arg("column", header(c, Lang::Ar))
                .arg("sum", sum)
                .impact(v.minor_string());
            return (Some(f), None);
        }
    }
    // By its label alone the row is a guess: it also needs the serial and date the rows have.
    (None, (labelled && no_serial_or_date).then(|| flag("trow_label_as_data", None).warn()))
}

/// The number of decimals most of a column's amounts have (four in five of three or more).
fn column_scale(t: &Table, c: &Column) -> Option<u8> {
    let scales: Vec<u8> = t
        .rows
        .iter()
        .filter(|r| r.kind == RowKind::Data)
        .filter_map(|r| r.cell(&c.key))
        .filter(|x| !display_text(x).trim().is_empty())
        .filter_map(|x| x.effective().and_then(|v| v.money()))
        .map(|m| m.scale)
        .collect();
    let mut counts = std::collections::BTreeMap::<u8, usize>::new();
    for s in &scales {
        *counts.entry(*s).or_insert(0) += 1;
    }
    let (&d, &n) = counts.iter().max_by_key(|(_, n)| **n)?;
    (scales.len() >= MIN_ABOVE && n as f64 >= MOST * scales.len() as f64).then_some(d)
}

/// A cell's money only when its text reads cleanly for its column (a fix is the user's own), by
/// the numbers check's rules for data cells: Dr/Cr letters the column confirms («1,000,000 C»), a
/// European form in a European column, the locale's own direction marks (the Arabic minus).
fn clean(doc: &Document, t: &Table, cell: &Cell, c: &Column) -> Option<Money> {
    let v = cell.effective().and_then(|v| v.money())?;
    if cell.fix.is_some() {
        return Some(v);
    }
    let raw = display_text(cell).trim();
    let a = parse_amount_in(raw, CurrencyRules::for_code(c.cur.as_deref()), column_marks(t, c).sides(c.role, raw)).ok()?;
    let settled = Settled::of(doc, t, c, raw);
    (a.issues.iter().all(|i| settled.skips(i)) && a.money.same_value(v)).then_some(v)
}

/// What the last total row must print in column `c`, from the rows above it (`rows`): an amount
/// column's sum, of the whole table or of the rows since the previous total row (a page total);
/// a balance column's closing balance. `None` when a value it needs is missing (the numbers check
/// flags the cell) or the column has nothing above.
fn expected(t: &Table, rows: &[Row], c: &Column) -> Option<Vec<Money>> {
    let data: Vec<&Row> = rows.iter().filter(|r| r.kind == RowKind::Data).collect();
    if c.role == Role::Balance {
        let last = if newest_first(t) { data.first() } else { data.last() }?;
        let cell = last.cell(&c.key)?;
        return Some(vec![cell.effective().and_then(|v| v.money())?]);
    }
    let (mut running, mut page, mut terms) = (Money::default(), Money::default(), 0);
    for r in rows {
        let Some(x) = r.cell(&c.key).filter(|x| !display_text(x).trim().is_empty()) else { continue };
        match r.kind {
            RowKind::Data => {
                let v = x.effective().and_then(|v| v.money())?;
                running = running.checked_add(v).ok()?;
                page = page.checked_add(v).ok()?;
                terms += 1;
            }
            RowKind::Subtotal => page = Money::default(),
        }
    }
    (terms > 0).then(|| vec![running, page])
}

/// The money cells of total and balance rows: each must read cleanly, and the last row's must
/// agree with its column (but in the columns the subtotals check reconciles).
fn total_cells(doc: &Document, t: &Table) -> Vec<Flag> {
    let mut out = Vec::new();
    let last = t.rows.len().saturating_sub(1);
    for (ri, r) in t.rows.iter().enumerate().filter(|(_, r)| r.kind == RowKind::Subtotal) {
        for c in t.columns.iter().filter(|c| c.role.is_money()) {
            let Some(cell) = r.cell(&c.key) else { continue };
            let text = display_text(cell).trim();
            if text.is_empty() {
                continue;
            }
            let flag = |reason: &str| {
                Flag::new("total_row", reason)
                    .at(&CellRef::new(&t.id, &r.id, &c.key))
                    .crop(cell.crop_ref.as_ref())
                    .arg("raw", text)
                    .arg("column", header(c, Lang::Ar))
            };
            let Some(v) = clean(doc, t, cell, c) else {
                out.push(flag("trow_cell_unreadable"));
                continue;
            };
            // Decimals the column's amounts do not have («1,000.000» among whole amounts): a group
            // mark read as the decimal mark, or a digit lost or added.
            if cell.fix.is_none()
                && let Some(d) = column_scale(t, c)
                && v.scale != 0
                && v.scale != d
            {
                out.push(flag("trow_total_decimals").arg("got", v.scale).arg("expected", d));
                continue;
            }
            // An amount, debit or credit total that does not add up is `sub_total_mismatch`.
            if ri != last || matches!(c.role, Role::Amount | Role::Debit | Role::Credit) {
                continue;
            }
            if let Some(want) = expected(t, &t.rows[..ri], c)
                && !want.iter().any(|w| w.same_value(v))
            {
                let diff = v.checked_sub(want[0]).map(|d| d.minor_string()).unwrap_or_default();
                out.push(flag("trow_cell_mismatch").arg("expected", want[0]).impact(diff));
            }
        }
    }
    out
}

fn total_decimals(t: &Table) -> Option<Flag> {
    let p = t.printed_total.as_ref()?;
    p.minor.as_ref()?;
    let col = p.col.as_deref().and_then(|k| t.columns.iter().find(|c| c.key == k))?;
    let scales: Vec<u8> = t
        .rows
        .iter()
        .filter(|r| r.kind == RowKind::Data)
        .filter_map(|r| r.cell(&col.key))
        .filter(|c| !display_text(c).trim().is_empty())
        .filter_map(|c| c.effective().and_then(|v| v.money()))
        .map(|m| m.scale)
        .collect();
    let mut counts = std::collections::BTreeMap::<u8, usize>::new();
    for s in &scales {
        *counts.entry(*s).or_insert(0) += 1;
    }
    let (&d, &n) = counts.iter().max_by_key(|(_, n)| **n)?;
    // A total printed without decimals ("5,736,602") is a style, not a lost digit: only a decimal
    // mark followed by another count of digits than the column's is flagged.
    if scales.len() < MIN_ABOVE || (n as f64) < MOST * scales.len() as f64 || d == 0 || p.scale == 0 || p.scale == d {
        return None;
    }
    Some(
        Flag::new("total_row", "trow_total_decimals")
            .on_table(&t.id)
            .crop(p.crop_ref.as_ref())
            .arg("raw", &p.raw)
            .arg("got", p.scale)
            .arg("expected", d)
            .arg("column", header(col, Lang::Ar)),
    )
}

#[cfg(test)]
mod tests;
