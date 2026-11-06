//! Completeness: zero rows is a hard failure; missing cells, blank rows and rows
//! repeated across a page break are flagged.

use linkme::distributed_slice;
use model::{CHECKS, Check, Document, Flag, Reason, RowKind};

pub struct Completeness;

#[distributed_slice(CHECKS)]
static COMPLETENESS: &dyn Check = &Completeness;

static REASONS: &[Reason] = &[
    Reason { key: "cmp_no_rows", ar: "لم يُعثر على أي جدول أو صف", en: "No table or row was found" },
    Reason { key: "cmp_missing_cell", ar: "الصف ينقصه عمود «{col}»", en: "The row is missing the “{col}” column" },
    Reason { key: "cmp_blank_row", ar: "صف فارغ", en: "Empty row" },
    Reason { key: "cmp_dup_row", ar: "الصف مكرر عند فاصل الصفحات", en: "The row is repeated across a page break" },
    Reason { key: "cmp_page_empty", ar: "لم يُقرأ أي صف من الصفحة {page}", en: "No rows were read from page {page}" },
];

impl Check for Completeness {
    fn id(&self) -> &'static str {
        "completeness"
    }
    fn reasons(&self) -> &'static [Reason] {
        REASONS
    }
    fn run(&self, doc: &Document) -> Vec<Flag> {
        let mut out = Vec::new();
        let data_rows = doc.tables.iter().flat_map(|t| &t.rows).filter(|r| r.kind == RowKind::Data).count();
        // A letter or memo (blocks/fields, no tables) is a valid document, not a failure.
        if data_rows == 0 && doc.tables.is_empty() && (!doc.blocks.is_empty() || !doc.fields.is_empty()) {
            return out;
        }
        if data_rows == 0 {
            out.push(Flag::new("completeness", "cmp_no_rows"));
            return out;
        }
        for t in &doc.tables {
            let rows: Vec<_> = t.rows.iter().filter(|r| r.kind == RowKind::Data).collect();
            for (i, r) in rows.iter().enumerate() {
                let first = r.cells.first().map(|c| model::CellRef::new(&t.id, &r.id, &c.col));
                for c in &t.columns {
                    if r.cell(&c.key).is_none() {
                        out.push(
                            Flag::new("completeness", "cmp_missing_cell")
                                .at(&model::CellRef::new(&t.id, &r.id, &c.key))
                                .arg("col", c.header.as_deref().unwrap_or(&c.key)),
                        );
                    }
                }
                if r.cells.iter().all(|c| c.raw.trim().is_empty()) {
                    if let Some(f) = &first {
                        out.push(Flag::new("completeness", "cmp_blank_row").at(f).warn());
                    }
                    continue;
                }
                if i > 0 {
                    let p = rows[i - 1];
                    let same = p.cells.len() == r.cells.len() && p.cells.iter().zip(&r.cells).all(|(a, b)| a.raw == b.raw);
                    if same
                        && p.page != r.page
                        && let Some(f) = &first
                    {
                        out.push(Flag::new("completeness", "cmp_dup_row").at(f));
                    }
                }
            }
        }
        // Pages that produced nothing while others did (only for multi-page scans).
        if doc.pages.len() > 1 {
            for p in &doc.pages {
                let any = doc.tables.iter().flat_map(|t| &t.rows).any(|r| r.page == p.i);
                if !any {
                    out.push(Flag::new("completeness", "cmp_page_empty").arg("page", p.i + 1).warn());
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::build::{doc, table};
    use model::{Role, Shape};

    #[test]
    fn no_rows_and_dups() {
        assert_eq!(Completeness.run(&doc(vec![])).len(), 1);
        let mut t = table("t0", Shape::NoTotal, &[("a", Role::Amount), ("d", Role::Details)], &[&["1", "x"], &["1", "x"], &["", ""]]);
        t.rows[1].page = 1;
        t.rows[2].cells.pop();
        let r: Vec<_> = Completeness.run(&doc(vec![t])).into_iter().map(|f| f.reason).collect();
        assert_eq!(r, vec!["cmp_dup_row", "cmp_missing_cell", "cmp_blank_row"]);
    }
}
