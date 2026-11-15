//! A reading joins the document as one more reader.
//!
//! - A cell the local readers read keeps its `raw` and `value`; the online reading is appended
//!   to `reads`. `checks/online` compares them and raises the flags.
//! - A page no local reader found a table on can gain tables from the answer. Those cells have
//!   only an online read, an image beside them (the cell's box, or the whole page when the
//!   provider gives no positions), and `checks/online` keeps each number open until the user decides.
//! - `Cell::fix` is never written here: only `model::apply_decision` does that.
//!
//! The caller re-runs the checks afterwards.

use model::{Block, BlockAlign, BlockKind, Cell, Column, CropRef, Document, Page, Privacy, Read, ReaderInfo, Role, Row, RowKind, Table, Value};

use crate::READER_PREFIX;
use crate::answer::{PageReading, ReadTable, ReadWord};

/// The images are about to leave: say so in the document first, so a failure later cannot leave
/// it claiming they stayed on the PC.
pub fn mark_sent(doc: &mut Document, provider: &str, privacy: Privacy) {
    doc.provider = Some(provider.to_string());
    doc.privacy = privacy;
}

/// The reading is in: mark the mode and the reader.
pub fn mark_read(doc: &mut Document, reader_id: &str) {
    doc.mode = model::Mode::Online;
    if !doc.readers.iter().any(|r| r.id == reader_id) {
        doc.readers.push(ReaderInfo { id: reader_id.to_string(), sha256: None });
    }
}

fn online_table_id(page: u32, i: usize) -> String {
    format!("online{page}x{i}")
}

/// Merge one page's reading (replacing an earlier reading of that page by the same reader).
pub fn apply_page(doc: &mut Document, page: u32, reader_id: &str, reading: &PageReading) {
    // An answer pasted twice replaces the first one.
    let prefix = format!("online{page}x");
    doc.tables.retain(|t| !t.id.starts_with(&prefix));
    doc.blocks.retain(|b| b.table.as_deref().is_none_or(|t| !t.starts_with(&prefix)));
    for t in &mut doc.tables {
        for r in t.rows.iter_mut().filter(|r| r.page == page) {
            for c in &mut r.cells {
                c.reads.retain(|x| x.reader != reader_id);
            }
        }
    }
    let local: Vec<usize> = doc.tables.iter().enumerate().filter(|(_, t)| t.rows.iter().any(|r| r.page == page)).map(|(i, _)| i).collect();
    if local.is_empty() {
        add_tables(doc, page, reader_id, reading);
    } else if !reading.words.is_empty() {
        for i in local {
            attach_by_position(&mut doc.tables[i], page, reader_id, &reading.words);
        }
    } else {
        for (n, i) in local.into_iter().enumerate() {
            if let Some(answer) = reading.tables.get(n) {
                attach_by_index(&mut doc.tables[i], page, reader_id, answer);
            }
        }
    }
}

fn centre_in(w: &ReadWord, b: &[u32; 4]) -> bool {
    let (x, y) = (w.bbox[0].saturating_add(w.bbox[2] / 2), w.bbox[1].saturating_add(w.bbox[3] / 2));
    x >= b[0] && y >= b[1] && x < b[0].saturating_add(b[2]) && y < b[1].saturating_add(b[3])
}

/// Each local cell reads the provider's words whose centre lies in its box.
fn attach_by_position(t: &mut Table, page: u32, reader_id: &str, words: &[ReadWord]) {
    for r in t.rows.iter_mut().filter(|r| r.page == page) {
        for c in &mut r.cells {
            let Some(crop) = c.crop_ref.as_ref().filter(|x| x.page == page) else { continue };
            let inside: Vec<&ReadWord> = words.iter().filter(|w| centre_in(w, &crop.bbox)).collect();
            let raw = inside.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
            let p_min = inside.iter().map(|w| w.conf).fold(1.0f32, f32::min);
            c.reads.push(Read { reader: reader_id.to_string(), raw, p_min: if inside.is_empty() { 0.0 } else { p_min }, alts: Vec::new() });
        }
    }
}

fn digits(s: &str) -> String {
    s.chars().filter_map(numparse::digit_value).map(|(d, _)| char::from(b'0' + d)).collect()
}

/// A provider with no positions: its table lines up with the local one only if the sizes allow
/// it and at least half of the local cells that hold digits or text match. Columns may come
/// mirrored (right-to-left tables) and rows may have extra lines at the start. If it does not
/// line up, nothing is attached: `checks/online` then notes the table was not compared.
fn attach_by_index(t: &mut Table, page: u32, reader_id: &str, answer: &ReadTable) {
    let rows: Vec<usize> = t.rows.iter().enumerate().filter(|(_, r)| r.page == page && r.kind == RowKind::Data).map(|(i, _)| i).collect();
    let width = t.columns.len();
    if rows.is_empty() || answer.rows.len() < rows.len() || answer.rows.first().is_none_or(|r| r.len() != width) {
        return;
    }
    let slack = (answer.rows.len() - rows.len()).min(4);
    let key = |s: &str| {
        let d = digits(s);
        if d.is_empty() { s.trim().to_string() } else { d }
    };
    let cell_at = |ri: usize, c: usize, off: usize, rev: bool| &answer.rows[ri + off][if rev { width - 1 - c } else { c }].text;
    let mut best: Option<(usize, usize, bool)> = None;
    let mut filled = 0usize;
    for rev in [false, true] {
        for off in 0..=slack {
            let (mut same, mut total) = (0usize, 0usize);
            for (ri, &i) in rows.iter().enumerate() {
                for (c, col) in t.columns.iter().enumerate() {
                    let Some(cell) = t.rows[i].cell(&col.key) else { continue };
                    if cell.raw.trim().is_empty() {
                        continue;
                    }
                    total += 1;
                    if key(&cell.raw) == key(cell_at(ri, c, off, rev)) {
                        same += 1;
                    }
                }
            }
            filled = filled.max(total);
            if best.is_none_or(|b| same > b.0) {
                best = Some((same, off, rev));
            }
        }
    }
    let Some((same, off, rev)) = best else { return };
    if same == 0 || same * 2 < filled {
        return;
    }
    let order: Vec<String> = t.columns.iter().map(|c| c.key.clone()).collect();
    for (ri, &i) in rows.iter().enumerate() {
        for (c, k) in order.iter().enumerate() {
            let raw = answer.rows[ri + off][if rev { width - 1 - c } else { c }].text.clone();
            let conf = answer.rows[ri + off][if rev { width - 1 - c } else { c }].conf;
            if let Some(cell) = t.rows[i].cells.iter_mut().find(|x| &x.col == k) {
                cell.reads.push(Read { reader: reader_id.to_string(), raw, p_min: conf.unwrap_or(0.0), alts: Vec::new() });
            }
        }
    }
}

/// The role of a column nobody named: by its printed heading, else by what its cells parse as.
fn column_role(header: &str, cells: &[&str]) -> Role {
    if let Some(r) = pipeline::role_from_header(header) {
        return r;
    }
    let filled: Vec<&&str> = cells.iter().filter(|c| !c.trim().is_empty()).collect();
    if filled.is_empty() {
        return Role::Other;
    }
    let share = |role: Role| filled.iter().filter(|c| pipeline::parse_value(role, c, None, true).is_some()).count() * 10 >= filled.len() * 7;
    if share(Role::Date) {
        Role::Date
    } else if share(Role::Amount) {
        Role::Amount
    } else {
        Role::Details
    }
}

fn add_tables(doc: &mut Document, page: u32, reader_id: &str, reading: &PageReading) {
    let dims: Option<&Page> = doc.pages.iter().find(|p| p.i == page);
    let whole = dims.map(|p| [0, 0, p.width, p.height]);
    let mut added = Vec::new();
    for (ti, a) in reading.tables.iter().enumerate() {
        let width = a.rows.first().map_or(0, Vec::len);
        let head = a.header_rows.min(a.rows.len());
        if width == 0 || a.rows.len() == head {
            continue;
        }
        let body = &a.rows[head..];
        let columns: Vec<Column> = (0..width)
            .map(|c| {
                let header = a.rows[..head].iter().map(|r| r[c].text.as_str()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
                let cells: Vec<&str> = body.iter().map(|r| r[c].text.as_str()).collect();
                let role = column_role(&header, &cells);
                Column { key: format!("c{c}"), role, cur: None, header: (!header.is_empty()).then_some(header) }
            })
            .collect();
        let rows: Vec<Row> = body
            .iter()
            .enumerate()
            .map(|(i, r)| Row {
                id: format!("r{i}"),
                page,
                kind: RowKind::Data,
                cells: r
                    .iter()
                    .zip(&columns)
                    .map(|(c, col)| {
                        let value: Option<Value> = pipeline::parse_value(col.role, &c.text, None, true);
                        let bbox = c.bbox.or(whole);
                        Cell {
                            col: col.key.clone(),
                            raw: c.text.clone(),
                            value,
                            crop_ref: bbox.map(|bbox| CropRef { page, bbox, sha256: None }),
                            reads: vec![Read { reader: reader_id.to_string(), raw: c.text.clone(), p_min: c.conf.unwrap_or(0.0), alts: Vec::new() }],
                            fix: None,
                            ink: None,
                        }
                    })
                    .collect(),
            })
            .collect();
        let id = online_table_id(page, ti);
        added.push(id.clone());
        doc.tables.push(Table { id, columns, rows, ..Default::default() });
    }
    // Documents with blocks are exported from the blocks: a table not among them would vanish.
    if !doc.blocks.is_empty() {
        let at = doc.blocks.iter().rposition(|b| b.page <= page).map_or(0, |i| i + 1);
        for (n, id) in added.into_iter().enumerate() {
            doc.blocks.insert(
                at + n,
                Block { page, kind: BlockKind::Table, text: String::new(), bbox: None, align: BlockAlign::Start, table: Some(id), crop_ref: None },
            );
        }
    }
}

/// `true` when this read came from an online reader.
pub fn is_online_read(r: &Read) -> bool {
    r.reader.starts_with(READER_PREFIX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::answer::ReadCell;
    use model::build::{doc, table};
    use model::{Page, Shape};

    const R: &str = "online-test";

    fn local() -> Document {
        let mut t = table("t0", Shape::NoTotal, &[("details", Role::Details), ("amount", Role::Amount)], &[&["cash", "10.00"], &["fee", "2.50"]]);
        for (i, r) in t.rows.iter_mut().enumerate() {
            for (j, c) in r.cells.iter_mut().enumerate() {
                c.crop_ref = Some(CropRef { page: 0, bbox: [j as u32 * 100, i as u32 * 20, 100, 20], sha256: None });
            }
        }
        let mut d = doc(vec![t]);
        d.pages.push(Page { i: 0, dpi: 150, width: 200, height: 40, ..Default::default() });
        d
    }

    fn txt(s: &str) -> ReadCell {
        ReadCell { text: s.into(), bbox: None, conf: None }
    }

    #[test]
    fn words_become_reads_and_values_stay() {
        let mut d = local();
        let before = d.tables[0].rows[0].cells[1].clone();
        let r = PageReading {
            words: vec![
                ReadWord { text: "13.00".into(), bbox: [120, 2, 40, 10], conf: 0.75 },
                ReadWord { text: "2.50".into(), bbox: [120, 22, 40, 10], conf: 0.99 },
            ],
            ..Default::default()
        };
        apply_page(&mut d, 0, R, &r);
        let c = &d.tables[0].rows[0].cells[1];
        assert_eq!((c.raw.as_str(), &c.value, &c.fix, &c.crop_ref), (before.raw.as_str(), &before.value, &before.fix, &before.crop_ref));
        assert_eq!(c.reads.last().unwrap().raw, "13.00");
        assert_eq!(c.reads.last().unwrap().p_min, 0.75);
        // A cell with no word gets an empty reading, not a guess.
        let empty = &d.tables[0].rows[0].cells[0];
        assert_eq!((empty.reads.last().unwrap().raw.as_str(), empty.reads.last().unwrap().p_min), ("", 0.0));
    }

    #[test]
    fn tables_line_up_by_index_also_mirrored_and_with_a_heading() {
        let mut d = local();
        let a = ReadTable { rows: vec![vec![txt("Amount"), txt("Details")], vec![txt("10.00"), txt("cash")], vec![txt("9.50"), txt("fee")]], header_rows: 1 };
        apply_page(&mut d, 0, R, &PageReading { tables: vec![a], ..Default::default() });
        let rows = &d.tables[0].rows;
        assert_eq!(rows[0].cells[1].reads.last().unwrap().raw, "10.00");
        assert_eq!(rows[1].cells[1].reads.last().unwrap().raw, "9.50");
        assert_eq!(rows[1].cells[0].reads.last().unwrap().raw, "fee");
        assert_eq!(rows[1].cells[1].raw, "2.50", "the local value stays");
    }

    #[test]
    fn a_table_that_does_not_line_up_adds_nothing() {
        for a in [
            ReadTable { rows: vec![vec![txt("x"), txt("y")]], header_rows: 0 },
            ReadTable { rows: vec![vec![txt("a")], vec![txt("b")]], header_rows: 0 },
            ReadTable { rows: vec![vec![txt("q"), txt("1")], vec![txt("w"), txt("2")]], header_rows: 0 },
        ] {
            let mut d = local();
            apply_page(&mut d, 0, R, &PageReading { tables: vec![a], ..Default::default() });
            assert!(d.tables[0].rows.iter().flat_map(|r| &r.cells).all(|c| c.reads.iter().all(|r| r.reader != R)));
        }
    }

    #[test]
    fn a_second_paste_replaces_the_first() {
        let mut d = local();
        let a = |v: &str| ReadTable { rows: vec![vec![txt("cash"), txt(v)], vec![txt("fee"), txt("2.50")]], header_rows: 0 };
        apply_page(&mut d, 0, R, &PageReading { tables: vec![a("11.00")], ..Default::default() });
        apply_page(&mut d, 0, R, &PageReading { tables: vec![a("12.00")], ..Default::default() });
        let reads: Vec<&str> = d.tables[0].rows[0].cells[1].reads.iter().filter(|r| r.reader == R).map(|r| r.raw.as_str()).collect();
        assert_eq!(reads, ["12.00"]);
    }

    #[test]
    fn a_page_without_a_table_gains_one_with_an_image_beside_each_value() {
        let mut d = local();
        d.tables.clear();
        d.blocks.push(Block { page: 0, kind: BlockKind::Paragraph, text: "x".into(), bbox: None, align: BlockAlign::Start, table: None, crop_ref: None });
        let a = ReadTable { rows: vec![vec![txt("Date"), txt("Amount")], vec![txt("2026-01-02"), txt("10.00")]], header_rows: 1 };
        apply_page(&mut d, 0, R, &PageReading { tables: vec![a.clone()], ..Default::default() });
        let t = &d.tables[0];
        assert_eq!(t.id, "online0x0");
        assert_eq!((t.columns[0].role, t.columns[1].role), (Role::Date, Role::Amount));
        let c = &t.rows[0].cells[1];
        assert_eq!(c.value, Some(Value::Money { minor: "1000".into(), scale: 2 }));
        assert_eq!(c.crop_ref.as_ref().unwrap().bbox, [0, 0, 200, 40], "the whole page, no invented box");
        assert_eq!(c.reads[0].reader, R);
        assert!(d.blocks.iter().any(|b| b.table.as_deref() == Some("online0x0")), "exports from blocks keep it");
        // Pasted again: still one.
        apply_page(&mut d, 0, R, &PageReading { tables: vec![a], ..Default::default() });
        assert_eq!(d.tables.len(), 1);
        assert_eq!(d.blocks.iter().filter(|b| b.table.is_some()).count(), 1);
    }

    #[test]
    fn marks() {
        let mut d = local();
        mark_sent(&mut d, "gemini", Privacy::Public);
        assert_eq!((d.provider.as_deref(), d.privacy, d.mode), (Some("gemini"), Privacy::Public, model::Mode::Fast));
        mark_read(&mut d, "online-gemini");
        mark_read(&mut d, "online-gemini");
        assert_eq!(d.mode, model::Mode::Online);
        assert_eq!(d.readers.iter().filter(|r| r.id == "online-gemini").count(), 1);
    }
}
