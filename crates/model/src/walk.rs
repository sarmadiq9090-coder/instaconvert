//! Read-only iteration helpers shared by checks and exporters.

use crate::{Cell, CellRef, Column, Role, Row, RowKind, Table};

pub struct CellView<'a> {
    pub table: &'a Table,
    pub row: &'a Row,
    pub column: &'a Column,
    pub cell: &'a Cell,
}

impl CellView<'_> {
    pub fn cref(&self) -> CellRef {
        CellRef::new(&self.table.id, &self.row.id, &self.column.key)
    }
}

/// Data-row cells whose column has one of `roles`, in table/row order.
pub fn cells_with<'a>(tables: &'a [Table], roles: &'a [Role]) -> impl Iterator<Item = CellView<'a>> + 'a {
    tables.iter().flat_map(move |t| {
        t.rows.iter().filter(|r| r.kind == RowKind::Data).flat_map(move |r| {
            t.columns.iter().filter(|c| roles.contains(&c.role)).filter_map(move |c| r.cell(&c.key).map(|cell| CellView { table: t, row: r, column: c, cell }))
        })
    })
}

/// Text to show for a cell in text outputs: the fixed raw if fixed, else the original raw.
pub fn display_text(c: &Cell) -> &str {
    c.fix.as_ref().map_or(c.raw.as_str(), |f| f.raw.as_str())
}

/// Plain short text for a translatable key with no arguments.
pub fn t(key: &str, lang: crate::Lang) -> String {
    crate::reason_text(key, &Default::default(), lang)
}

/// Header label of a column: the printed header, else the translated role.
pub fn header(c: &Column, lang: crate::Lang) -> String {
    c.header.clone().unwrap_or_else(|| t(crate::role_key(c.role), lang))
}

/// Excel-style column letters (0 → A).
pub fn col_letter(mut i: usize) -> String {
    let mut s = Vec::new();
    loop {
        s.push(b'A' + (i % 26) as u8);
        if i < 26 {
            break;
        }
        i = i / 26 - 1;
    }
    s.reverse();
    String::from_utf8(s).unwrap_or_default()
}
