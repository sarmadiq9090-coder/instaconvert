//! Numbers with no table to hold them. When the grid of a statement is not found (a phone photo
//! of a screen or of paper, a page bent or seen at an angle), its lines go to the text path and
//! every amount, date and balance lands as loose text: no row, no column, no total or running
//! balance to check it against. A number with nothing to check it against is never presented as
//! trustworthy:
//! - the page gets an error (`ntb_table_not_detected`), and the document is never "consistent",
//!   even once it is decided (`model::TABLE_NOT_DETECTED`);
//! - every word with a digit outside the tables on that page, and every cell with a digit in a
//!   table there that cannot check it (no money column, or one row), gets a warning
//!   (`ntb_number_unchecked`, `ntb_cell_unchecked`), so Review and every export mark it, with its crop.
//!
//! A letter or a memo keeps its few numbers (a date, a reference) unflagged here: the page must
//! hold several lines of figures, the way a table torn into lines does. Pure: flags only, never
//! a change.

use linkme::distributed_slice;
use model::walk::display_text;
use model::{BlockKind, CHECKS, CellRef, Check, CropRef, Document, Flag, Reason, RowKind, TABLE_NOT_DETECTED};
use numparse::digit_value;

pub struct NoTable;

#[distributed_slice(CHECKS)]
static NO_TABLE: &dyn Check = &NoTable;

pub const NUMBER_UNCHECKED: &str = "ntb_number_unchecked";
pub const CELL_UNCHECKED: &str = "ntb_cell_unchecked";

static REASONS: &[Reason] = &[
    Reason {
        key: TABLE_NOT_DETECTED,
        ar: "في الصفحة {page} أرقام كثيرة ({n} سطرًا) لكن لم يُعثر على جدول يضمّها، فنُقلت سطرًا سطرًا بلا مجموع ولا رصيد يُطابَق عليه؛ قارن كل رقم فيها بالأصل",
        en: "Page {page} has many numbers ({n} lines) but no table was found to hold them, so they were copied line by line with no total or balance to check them against; compare every number on it with the original",
    },
    Reason {
        key: NUMBER_UNCHECKED,
        ar: "الرقم «{raw}» خارج أي جدول ولا شيء يُطابَق عليه؛ قارنه بالأصل",
        en: "The number “{raw}” is outside any table and nothing checks it; compare it with the original",
    },
    Reason {
        key: CELL_UNCHECKED,
        ar: "الرقم «{raw}» في جدول ناقص بلا مبالغ ولا مجموع يُطابَق عليه؛ قارنه بالأصل",
        en: "The number “{raw}” is in an incomplete table with no amounts or total to check it against; compare it with the original",
    },
];

/// Lines that are numbers alone on a page with no usable table: from this many the page is a
/// table that lost its grid.
pub const MIN_LINES: usize = 4;
/// The same beside a usable table: a box of figures above a statement (account, period, opening
/// balance) is not a torn table, a large piece of one is.
pub const MIN_LINES_BESIDE_A_TABLE: usize = 8;

fn digits(s: &str) -> usize {
    s.chars().filter(|c| digit_value(*c).is_some()).count()
}

/// A printed line of a torn table: a number alone (an amount, a date, a balance: "1,118,000",
/// "12/01/2025", "(750.00)", three digits or more and no more other marks than digits), or a row
/// kept whole with two such numbers or more ("12/01/2025 Invoice 375,000").
pub fn number_line(line: &str) -> bool {
    let d = digits(line);
    let other = line.chars().filter(|c| !c.is_whitespace() && digit_value(*c).is_none()).count();
    (d >= 3 && d >= other) || line.split_whitespace().filter(|w| digits(w) >= 3).count() >= 2
}

/// An amount as printed: digits on both sides of a group or decimal mark, four digits or more
/// ("1,000", "٨٦٠،٠٠٠", "12.50"); not a date, not a reference.
pub fn amount_like(s: &str) -> bool {
    s.split_whitespace().any(|w| {
        let c: Vec<char> = w.chars().collect();
        digits(w) >= 4
            && !w.contains('/')
            && (1..c.len().saturating_sub(1))
                .any(|i| matches!(c[i], ',' | '.' | '٬' | '٫' | '،') && digit_value(c[i - 1]).is_some() && digit_value(c[i + 1]).is_some())
    })
}

fn text_block(k: BlockKind) -> bool {
    !matches!(k, BlockKind::Table | BlockKind::Stamp | BlockKind::Image | BlockKind::Signature)
}

/// A table that can check its numbers: two data rows or more and a money column.
fn usable(doc: &Document, id: &str) -> bool {
    doc.table(id).is_some_and(|t| t.rows.iter().filter(|r| r.kind == RowKind::Data).count() >= 2 && t.columns.iter().any(|c| c.role.is_money()))
}

fn holds(b: [u32; 4], w: [u32; 4]) -> bool {
    let (b, w) = (b.map(u64::from), w.map(u64::from));
    let (cx, cy) = (2 * w[0] + w[2], 2 * w[1] + w[3]);
    cx >= 2 * b[0] && cx < 2 * (b[0] + b[2]) && cy >= 2 * b[1] && cy < 2 * (b[1] + b[3])
}

/// The tables shown on page `p` that cannot check their numbers.
fn unusable_on(doc: &Document, p: u32) -> impl Iterator<Item = &model::Table> {
    let mut ids: Vec<&str> = doc.blocks.iter().filter(|b| b.page == p).filter_map(|b| b.table.as_deref()).collect();
    ids.sort_unstable();
    ids.dedup();
    ids.into_iter().filter(move |id| !usable(doc, id)).filter_map(move |id| doc.table(id))
}

/// Pages whose numbers lost their table: (page, lines of figures). The lines are the loose text's,
/// and the rows with an amount in tables that cannot check it (amounts read into a details
/// column, a one-row table): a piece of a table torn apart. A table of dates or references alone
/// (a schedule) is no statement.
pub fn pages_without_table(doc: &Document) -> Vec<(u32, usize)> {
    let mut pages: Vec<u32> = doc.blocks.iter().map(|b| b.page).collect();
    pages.sort_unstable();
    pages.dedup();
    pages
        .into_iter()
        .filter_map(|p| {
            let on = || doc.blocks.iter().filter(move |b| b.page == p);
            let loose = on().filter(|b| b.table.is_none() && text_block(b.kind)).flat_map(|b| b.text.lines()).filter(|l| number_line(l)).count();
            let rows = unusable_on(doc, p).flat_map(|t| &t.rows).filter(|r| r.cells.iter().any(|c| amount_like(display_text(c)))).count();
            let lines = loose + rows;
            let beside = on().filter_map(|b| b.table.as_deref()).any(|id| usable(doc, id));
            (lines >= if beside { MIN_LINES_BESIDE_A_TABLE } else { MIN_LINES }).then_some((p, lines))
        })
        .collect()
}

impl Check for NoTable {
    fn id(&self) -> &'static str {
        "no-table"
    }
    fn reasons(&self) -> &'static [Reason] {
        REASONS
    }
    fn run(&self, doc: &Document) -> Vec<Flag> {
        let mut out = Vec::new();
        for (p, lines) in pages_without_table(doc) {
            out.push(Flag::new("no-table", TABLE_NOT_DETECTED).arg("page", p + 1).arg("n", lines));
            let tables: Vec<[u32; 4]> =
                doc.blocks.iter().filter(|b| b.page == p && (b.table.is_some() || b.kind == BlockKind::Table)).filter_map(|b| b.bbox).collect();
            let Some(page) = doc.pages.iter().find(|x| x.i == p) else { continue };
            for (i, w) in page.words.iter().enumerate() {
                // A word the user fixed is the user's own reading.
                if w.fix.is_some() || digits(&w.text) == 0 || tables.iter().any(|b| holds(*b, w.bbox)) {
                    continue;
                }
                let crop = CropRef { page: p, bbox: w.bbox, sha256: None };
                out.push(Flag::new("no-table", NUMBER_UNCHECKED).arg("raw", &w.text).on_table(&format!("word/{p}/{i}")).crop(Some(&crop)).warn());
            }
            // The cells of tables that cannot check them hold loose figures too.
            for t in unusable_on(doc, p) {
                for r in &t.rows {
                    for c in r.cells.iter().filter(|c| c.fix.is_none() && digits(&c.raw) > 0) {
                        let at = CellRef::new(&t.id, &r.id, &c.col);
                        out.push(Flag::new("no-table", CELL_UNCHECKED).arg("raw", &c.raw).at(&at).crop(c.crop_ref.as_ref()).warn());
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests;
