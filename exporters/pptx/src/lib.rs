//! PowerPoint: hand-written PresentationML (no fields, no hyperlinks, no external
//! relationships). One slide per table page; long pages continue on more slides.
//!
//! RTL: LibreOffice ignores `a:tblPr rtl="1"` (prototype `out/lo4`), and PowerPoint would
//! flip a table that has it. So RTL tables are written with their columns already in
//! visual order (first logical column on the right) and no `rtl` table flag; Arabic
//! paragraphs get `a:pPr rtl="1" algn="r"`. Text is written as printed (`display_text`), with
//! the user's fixes to words highlighted like a fixed cell; the original is on a Review slide.

mod parts;

use std::fmt::Write as _;
use std::io::Write;

use linkme::distributed_slice;
use model::walk::{display_text, header, t};
use model::{BlockAlign, BlockKind, CropRef, Dir, Document, EXPORTERS, ExportOpts, Exporter, Lang, REASONS, Reason, Role, RowKind, Table, reason_text};
use ooxml::{Line, Mark, Package, esc, first_strong_rtl, line_text, review_flags, review_texts, review_where, runs};

pub struct Pptx;

#[distributed_slice(EXPORTERS)]
static PPTX: &dyn Exporter = &Pptx;

static PPTX_REASONS: &[Reason] = &[Reason { key: "pptx_page", ar: "صفحة {n}", en: "Page {n}" }, Reason { key: "pptx_cont", ar: "(تابع)", en: "(continued)" }];

#[distributed_slice(REASONS)]
static PPTX_REASONS_REG: &[Reason] = PPTX_REASONS;

/// Slide size 16:9 in EMU (tables).
pub const SLIDE_W: i64 = 12_192_000;
pub const SLIDE_H: i64 = 6_858_000;
/// A4 portrait in EMU (letters, memos, invoices: documents with `blocks`).
pub const A4_W: i64 = 7_560_000;
pub const A4_H: i64 = 10_692_000;

/// Slide size of the whole presentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Geo {
    pub w: i64,
    pub h: i64,
}

impl Geo {
    pub fn for_doc(doc: &Document) -> Self {
        if doc.blocks.is_empty() { Geo { w: SLIDE_W, h: SLIDE_H } } else { Geo { w: A4_W, h: A4_H } }
    }
    /// Data rows that fit under the title with room for the footer.
    pub fn rows_per_slide(self) -> usize {
        (((self.h - TABLE_Y - 822_960) / ROW_H) as usize).saturating_sub(1).max(4)
    }
}

/// One slide: its XML and the pictures it embeds (`rId2`… in order; `rId1` is the layout).
pub struct Slide {
    pub xml: String,
    pub pictures: Vec<Vec<u8>>,
}
const MARGIN: i64 = 457_200;
const ROW_H: i64 = 342_900;
const TABLE_Y: i64 = 868_680;
const REVIEW_ROWS_PER_SLIDE: usize = 10;

const HEAD_FILL: &str = "DDEFEC";
const OPEN_FILL: &str = "FFE8B3";
const FIXED_FILL: &str = "D9F2EF";

/// How a paragraph is aligned when its text has no strong direction (numbers, dates).
#[derive(Clone, Copy)]
enum Align {
    /// Follow the container direction (`r` in RTL containers, `l` otherwise).
    Natural,
    Right,
}

/// One DrawingML paragraph. Direction = first strong character; only Arabic runs carry
/// an Arabic `lang` and the complex-script font.
fn para(text: &str, bold: bool, rtl_container: bool, align: Align, size: u32) -> String {
    para_parts(text, &[(text.to_string(), None)], bold, rtl_container, align, size)
}

/// One paragraph of `parts` (text, highlight); `whole` is their text, which sets the direction.
fn para_parts(whole: &str, parts: &[(String, Option<&str>)], bold: bool, rtl_container: bool, align: Align, size: u32) -> String {
    let rtl = first_strong_rtl(whole).unwrap_or(false);
    let algn = match (rtl, align) {
        (true, _) | (_, Align::Right) => "r",
        (false, Align::Natural) if rtl_container => "r",
        _ => "l",
    };
    let rtl_attr = if rtl { r#" rtl="1""# } else { "" };
    let mut s = format!(r#"<a:p><a:pPr algn="{algn}"{rtl_attr}/>"#);
    let b = if bold { r#" b="1""# } else { "" };
    for (text, mark) in parts {
        let hl = mark.map(|c| format!(r#"<a:highlight><a:srgbClr val="{c}"/></a:highlight>"#)).unwrap_or_default();
        for (ar, txt) in runs(text) {
            let lang = if ar { "ar-IQ" } else { "en-US" };
            let _ = write!(
                s,
                r#"<a:r><a:rPr lang="{lang}" sz="{size}"{b} dirty="0">{hl}<a:latin typeface="Calibri"/><a:cs typeface="Arial"/></a:rPr><a:t>{}</a:t></a:r>"#,
                esc(&txt)
            );
        }
    }
    let _ = write!(s, r#"<a:endParaRPr lang="en-US" sz="{size}" dirty="0"/></a:p>"#);
    s
}

fn border() -> String {
    let ln = |tag: &str| format!(r#"<a:{tag} w="6350"><a:solidFill><a:srgbClr val="A0A0A0"/></a:solidFill></a:{tag}>"#);
    format!("{}{}{}{}", ln("lnL"), ln("lnR"), ln("lnT"), ln("lnB"))
}

fn tc(p: &str, fill: Option<&str>) -> String {
    let fill = fill.map(|f| format!(r#"<a:solidFill><a:srgbClr val="{f}"/></a:solidFill>"#)).unwrap_or_default();
    format!(
        r#"<a:tc><a:txBody><a:bodyPr/><a:lstStyle/>{p}</a:txBody><a:tcPr marL="45720" marR="45720" marT="22860" marB="22860" anchor="ctr">{}{fill}</a:tcPr></a:tc>"#,
        border()
    )
}

/// A table graphic frame. `widths` are relative weights; `rows` already in visual order.
fn table_frame(geo: Geo, id: u32, widths: &[i64], rows: &[String], y: i64) -> String {
    table_frame_at(id, widths, rows, MARGIN, y, geo.w - 2 * MARGIN, ROW_H)
}

fn table_frame_at(id: u32, widths: &[i64], rows: &[String], x: i64, y: i64, total_w: i64, row_h: i64) -> String {
    let sum: i64 = widths.iter().sum::<i64>().max(1);
    let mut cols: Vec<i64> = widths.iter().map(|w| total_w * w / sum).collect();
    // Absorb rounding in the last column so the grid adds up exactly.
    if let Some(last) = cols.last_mut() {
        *last += total_w - widths.iter().map(|w| total_w * w / sum).sum::<i64>();
    }
    let grid: String = cols.iter().map(|w| format!(r#"<a:gridCol w="{w}"/>"#)).collect();
    let body: String = rows.iter().map(|r| format!(r#"<a:tr h="{row_h}">{r}</a:tr>"#)).collect();
    let h = row_h * rows.len() as i64;
    format!(
        r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{id}" name="Table {id}"/><p:cNvGraphicFramePr><a:graphicFrameLocks noGrp="1"/></p:cNvGraphicFramePr><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{total_w}" cy="{h}"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl><a:tblPr firstRow="1"/><a:tblGrid>{grid}</a:tblGrid>{body}</a:tbl></a:graphicData></a:graphic></p:graphicFrame>"#
    )
}

fn text_box(geo: Geo, id: u32, y: i64, h: i64, paras: &str) -> String {
    text_box_at(id, MARGIN, y, geo.w - 2 * MARGIN, h, paras)
}

fn text_box_at(id: u32, x: i64, y: i64, w: i64, h: i64, paras: &str) -> String {
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="Text {id}"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:noFill/></p:spPr><p:txBody><a:bodyPr wrap="square" rtlCol="0" anchor="t"><a:normAutofit/></a:bodyPr><a:lstStyle/>{paras}</p:txBody></p:sp>"#
    )
}

fn slide_xml(shapes: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sld xmlns:a="{A}" xmlns:r="{R}" xmlns:p="{P}"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>{shapes}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>"#,
        A = parts::A,
        R = parts::R,
        P = parts::P
    )
}

/// Column indices in visual (left-to-right on the slide) order.
pub fn visual_order(n: usize, dir: Dir) -> Vec<usize> {
    let mut v: Vec<usize> = (0..n).collect();
    if dir == Dir::Rtl {
        v.reverse();
    }
    v
}

fn weight(role: Role) -> i64 {
    if role == Role::Details { 3 } else { 1 }
}

/// Data rows of a table grouped by page, each page cut into slide-sized chunks.
fn chunks(tb: &Table, per_slide: usize) -> Vec<(u32, bool, Vec<&model::Row>)> {
    let mut pages: Vec<(u32, Vec<&model::Row>)> = Vec::new();
    for r in tb.rows.iter().filter(|r| r.kind == RowKind::Data) {
        match pages.last_mut() {
            Some((p, v)) if *p == r.page => v.push(r),
            _ => pages.push((r.page, vec![r])),
        }
    }
    let mut out = Vec::new();
    for (p, rows) in pages {
        for (i, c) in rows.chunks(per_slide).enumerate() {
            out.push((p, i > 0, c.to_vec()));
        }
    }
    out
}

fn summary_line(doc: &Document, l: Lang) -> String {
    let args = [("n".to_string(), doc.summary.open.to_string()), ("diff".to_string(), doc.summary.diff.clone().unwrap_or_default())].into();
    format!("{}: {}", model::APP_NAME, reason_text(&doc.summary.match_bar, &args, l))
}

fn title_para(text: &str, rtl_doc: bool) -> String {
    para(text, true, rtl_doc, Align::Natural, 2000)
}

/// Slides for one table (one per page, continued when long). `title_prefix` names it.
fn table_slides(doc: &Document, ti: usize, geo: Geo, l: Lang, out: &mut Vec<Slide>) {
    let tb = &doc.tables[ti];
    let rtl_doc = l == Lang::Ar;
    let rtl = tb.dir == Dir::Rtl;
    let order = visual_order(tb.columns.len(), tb.dir);
    let widths: Vec<i64> = order.iter().map(|&i| weight(tb.columns[i].role)).collect();
    let head = head_row(tb, &order, l, 1100);
    let parts_ = chunks(tb, geo.rows_per_slide());
    let n = parts_.len();
    for (si, (page, cont, rows)) in parts_.into_iter().enumerate() {
        let mut title = Vec::new();
        if let Some(name) = &doc.source.name {
            title.push(name.clone());
        }
        if doc.tables.len() > 1 {
            title.push(reason_text("exp_table", &[("n".to_string(), (ti + 1).to_string())].into(), l));
        }
        title.push(reason_text("pptx_page", &[("n".to_string(), (page + 1).to_string())].into(), l));
        if cont {
            title.push(t("pptx_cont", l));
        }
        let mut trs = vec![head.clone()];
        trs.extend(rows.iter().map(|r| data_row(doc, tb, r, &order, rtl, 1100)));
        let mut shapes = text_box(geo, 2, 228_600, 548_640, &title_para(&title.join(" — "), rtl_doc));
        shapes.push_str(&table_frame(geo, 3, &widths, &trs, TABLE_Y));
        if si + 1 == n {
            let mut foot = String::new();
            if let Some(pt) = &tb.printed_total {
                foot.push_str(&para(&format!("{}: {}", t("exp_printed_total", l), pt.raw), true, rtl_doc, Align::Natural, 1200));
            }
            if let Some(w) = &tb.words {
                foot.push_str(&para(&w.raw, false, rtl_doc, Align::Natural, 1200));
            }
            foot.push_str(&para(&summary_line(doc, l), false, rtl_doc, Align::Natural, 1200));
            let y = TABLE_Y + ROW_H * trs.len() as i64 + 114_300;
            shapes.push_str(&text_box(geo, 4, y.min(geo.h - 822_960), 731_520, &foot));
        }
        out.push(Slide { xml: slide_xml(&shapes), pictures: vec![] });
    }
}

fn head_row(tb: &Table, order: &[usize], l: Lang, size: u32) -> String {
    let rtl = tb.dir == Dir::Rtl;
    order.iter().map(|&i| tc(&para(&header(&tb.columns[i], l), true, rtl, Align::Natural, size), Some(HEAD_FILL))).collect()
}

fn data_row(doc: &Document, tb: &Table, r: &model::Row, order: &[usize], rtl: bool, size: u32) -> String {
    let mut tr = String::new();
    for &ci in order {
        let col = &tb.columns[ci];
        let cell = r.cell(&col.key);
        let cref = format!("{}/{}/{}", tb.id, r.id, col.key);
        let open = doc.flags.iter().any(|f| f.is_open() && f.cell.as_deref() == Some(&cref));
        let fill = if open {
            Some(OPEN_FILL)
        } else if cell.is_some_and(|c| c.fix.is_some()) {
            Some(FIXED_FILL)
        } else {
            None
        };
        let align = if col.role.is_money() || col.role == Role::Quantity { Align::Right } else { Align::Natural };
        tr.push_str(&tc(&para(cell.map(display_text).unwrap_or(""), false, rtl, align, size), fill));
    }
    tr
}

/// A paragraph with the block's alignment (logical: start = right in Arabic).
fn block_para(text: &str, bold: bool, align: BlockAlign, size: u32) -> String {
    block_para_parts(text, &[(text.to_string(), None)], bold, align, size)
}

/// A printed line of a block: a word the user fixed, or one with an open flag, is highlighted
/// like such a cell.
fn line_para(line: &Line, bold: bool, align: BlockAlign, size: u32) -> String {
    let parts: Vec<(String, Option<&str>)> = line
        .iter()
        .map(|x| {
            let fill = match x.mark {
                Mark::Plain => None,
                Mark::Fixed => Some(FIXED_FILL),
                Mark::Open => Some(OPEN_FILL),
            };
            (x.text.clone(), fill)
        })
        .collect();
    block_para_parts(&line_text(line), &parts, bold, align, size)
}

fn block_para_parts(text: &str, parts: &[(String, Option<&str>)], bold: bool, align: BlockAlign, size: u32) -> String {
    let rtl = first_strong_rtl(text).unwrap_or(false);
    let algn = match (align, rtl) {
        (BlockAlign::Start, true) | (BlockAlign::End, false) => "r",
        (BlockAlign::Start, false) | (BlockAlign::End, true) => "l",
        (BlockAlign::Center, _) => "ctr",
        (BlockAlign::Justify, _) => "just",
    };
    let p = para_parts(text, parts, bold, rtl, Align::Natural, size);
    // Swap in the block's alignment (para() picked one from the text direction).
    let start = p.find("algn=\"").map_or(0, |i| i + 6);
    let end = p[start..].find('"').map_or(start, |i| start + i);
    format!("{}{algn}{}", &p[..start], &p[end..])
}

fn picture(id: u32, rid: usize, x: i64, y: i64, w: i64, h: i64) -> String {
    format!(
        r#"<p:pic><p:nvPicPr><p:cNvPr id="{id}" name="Picture {id}"/><p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rId{rid}"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#
    )
}

/// Tables longer than this are not squeezed into their box on a letter page; they get
/// their own slides after the page.
const MAX_ROWS_IN_PLACE: usize = 25;

/// Letters, memos, invoices: one A4 slide per page, each block at its box.
fn page_slides(doc: &Document, opts: &ExportOpts<'_>, geo: Geo, out: &mut Vec<Slide>) -> Vec<usize> {
    let mut pages: Vec<u32> = doc.blocks.iter().map(|b| b.page).collect();
    pages.sort_unstable();
    pages.dedup();
    let mut later = Vec::new();
    let mut placed = std::collections::HashSet::new();
    let block_text = ooxml::block_lines(doc);
    let last = pages.last().copied();
    for pg in pages {
        let (pw, ph) = doc.pages.iter().find(|p| p.i == pg).filter(|p| p.width > 0 && p.height > 0).map_or((1240, 1754), |p| (p.width, p.height));
        let (kx, ky) = (geo.w as f64 / f64::from(pw), geo.h as f64 / f64::from(ph));
        let emu = |b: [u32; 4]| -> (i64, i64, i64, i64) {
            ((f64::from(b[0]) * kx) as i64, (f64::from(b[1]) * ky) as i64, (f64::from(b[2]) * kx).max(1.0) as i64, (f64::from(b[3]) * ky).max(1.0) as i64)
        };
        let mut shapes = String::new();
        let mut pictures = Vec::new();
        let mut id = 2u32;
        // Blocks without a box flow from the top, one under the other.
        let mut flow_y = MARGIN;
        for (b, printed) in doc.blocks.iter().zip(&block_text).filter(|(b, _)| b.page == pg) {
            let lines = b.text.split('\n').count().max(1) as i64;
            let (x, y, w, h) = match b.bbox {
                Some(bb) => emu(bb),
                None => (MARGIN, flow_y, geo.w - 2 * MARGIN, 320_040 * lines),
            };
            flow_y = flow_y.max(y + h + 91_440);
            id += 1;
            match b.kind {
                BlockKind::Table => {
                    let Some((ti, tb)) = b.table.as_deref().and_then(|t| doc.tables.iter().enumerate().find(|(_, x)| x.id == t)) else { continue };
                    placed.insert(ti);
                    let data: Vec<_> = tb.rows.iter().filter(|r| r.kind == RowKind::Data).collect();
                    if data.len() > MAX_ROWS_IN_PLACE {
                        later.push(ti);
                        continue;
                    }
                    let order = visual_order(tb.columns.len(), tb.dir);
                    let widths: Vec<i64> = order.iter().map(|&i| weight(tb.columns[i].role)).collect();
                    let mut trs = vec![head_row(tb, &order, opts.lang, 900)];
                    trs.extend(data.iter().map(|r| data_row(doc, tb, r, &order, tb.dir == Dir::Rtl, 900)));
                    let row_h = (h / trs.len() as i64).max(228_600);
                    shapes.push_str(&table_frame_at(id, &widths, &trs, x, y, w, row_h));
                    let mut below = y + row_h * trs.len() as i64 + 91_440;
                    // The printed total and the amount in words belong with the table (they
                    // are what the checks compared), as on the statement slides.
                    let mut foot = String::new();
                    if let Some(pt) = &tb.printed_total {
                        foot.push_str(&block_para(&format!("{}: {}", t("exp_printed_total", opts.lang), pt.raw), true, BlockAlign::Start, 1000));
                    }
                    if let Some(wd) = tb.words.as_ref().filter(|w| !w.raw.trim().is_empty()) {
                        foot.push_str(&block_para(&wd.raw, false, BlockAlign::Start, 1000));
                    }
                    if !foot.is_empty() {
                        id += 1;
                        let fh = 274_320 * i64::from(u8::from(tb.printed_total.is_some()) + u8::from(tb.words.is_some()));
                        shapes.push_str(&text_box_at(id, x, below, w, fh, &foot));
                        below += fh + 91_440;
                    }
                    flow_y = flow_y.max(below);
                }
                BlockKind::Stamp | BlockKind::Image | BlockKind::Signature => {
                    let crop = b.crop_ref.clone().or_else(|| b.bbox.map(|bb| CropRef { page: b.page, bbox: bb, sha256: None }));
                    let mut text_y = y;
                    if let (Some(img), Some(cr)) = (opts.images, crop.as_ref())
                        && let Some(png) = img.crop_png(cr)
                    {
                        let (cx, cy, cw, ch) = emu(cr.bbox);
                        pictures.push(png);
                        shapes.push_str(&picture(id, pictures.len() + 1, cx, cy, cw, ch));
                        id += 1;
                        // The picture already shows the signature: its typed text goes under it.
                        text_y = cy + ch;
                    }
                    if !b.text.trim().is_empty() {
                        let ps: String = printed.iter().map(|t| line_para(t, b.kind == BlockKind::Signature, b.align, 1100)).collect();
                        let th = 320_040 * lines;
                        shapes.push_str(&text_box_at(id, x, text_y, w, th, &ps));
                        flow_y = flow_y.max(text_y + th + 91_440);
                    }
                }
                kind => {
                    let (bold, size) = match kind {
                        BlockKind::Letterhead | BlockKind::Heading => (true, 1400),
                        BlockKind::Footer => (false, 900),
                        _ => (false, 1100),
                    };
                    let ps: String = printed.iter().map(|t| line_para(t, bold, b.align, size)).collect();
                    shapes.push_str(&text_box_at(id, x, y, w, h, &ps));
                }
            }
        }
        // Tables have this line under them; a page of text has no other place for the open count.
        if Some(pg) == last && doc.summary.open > 0 {
            id += 1;
            let line = block_para(&summary_line(doc, opts.lang), false, BlockAlign::Start, 900);
            shapes.push_str(&text_box_at(id, MARGIN, geo.h - 365_760, geo.w - 2 * MARGIN, 274_320, &line));
        }
        out.push(Slide { xml: slide_xml(&shapes), pictures });
    }
    // Tables no block points at, then the long ones, get table slides.
    let mut rest: Vec<usize> = (0..doc.tables.len()).filter(|i| !placed.contains(i)).collect();
    rest.extend(later);
    rest
}

fn review_slides(doc: &Document, flags: &[&model::Flag], geo: Geo, l: Lang, out: &mut Vec<Slide>) {
    let rtl_doc = l == Lang::Ar;
    let keys = ["exp_cell", "exp_original", "exp_value", "exp_reason", "exp_status"];
    let dir = if rtl_doc { Dir::Rtl } else { Dir::Ltr };
    let order = visual_order(keys.len(), dir);
    let w = [2, 2, 2, 5, 2];
    let widths: Vec<i64> = order.iter().map(|&i| w[i]).collect();
    let head: String = order.iter().map(|&i| tc(&para(&t(keys[i], l), true, rtl_doc, Align::Natural, 1100), Some(HEAD_FILL))).collect();
    let total = flags.len().div_ceil(REVIEW_ROWS_PER_SLIDE);
    for (si, flags) in flags.chunks(REVIEW_ROWS_PER_SLIDE).enumerate() {
        let mut trs = vec![head.clone()];
        for fl in flags {
            let (_, orig, used) = review_texts(doc, fl);
            let vals = [review_where(fl, l), orig, used, reason_text(&fl.reason, &fl.args, l), ooxml::status_label(fl, l)];
            let fill = if fl.is_open() { Some(OPEN_FILL) } else { None };
            let tr: String = order.iter().map(|&i| tc(&para(&vals[i], false, rtl_doc, Align::Natural, 1000), if i == 4 { fill } else { None })).collect();
            trs.push(tr);
        }
        let mut title = t("exp_review", l);
        if total > 1 {
            let _ = write!(title, " {}/{}", si + 1, total);
        }
        let mut shapes = text_box(geo, 2, 228_600, 548_640, &title_para(&title, rtl_doc));
        shapes.push_str(&table_frame(geo, 3, &widths, &trs, TABLE_Y));
        out.push(Slide { xml: slide_xml(&shapes), pictures: vec![] });
    }
}

/// All slides, in order.
pub fn slides(doc: &Document, opts: &ExportOpts<'_>) -> (Geo, Vec<Slide>) {
    let l = opts.lang;
    let geo = Geo::for_doc(doc);
    let mut out = Vec::new();
    let tables: Vec<usize> = if doc.blocks.is_empty() { (0..doc.tables.len()).collect() } else { page_slides(doc, opts, geo, &mut out) };
    for ti in tables {
        table_slides(doc, ti, geo, l, &mut out);
    }
    // With the Review option off the slides still list every fix, so the original stays in the file.
    let flags = review_flags(doc, opts.review);
    if !flags.is_empty() {
        review_slides(doc, &flags, geo, l, &mut out);
    }
    if out.is_empty() {
        // A presentation needs a slide: say there was nothing (the Match bar line says why).
        let shapes = text_box(geo, 2, 228_600, 1_097_280, &title_para(&summary_line(doc, l), l == Lang::Ar));
        out.push(Slide { xml: slide_xml(&shapes), pictures: vec![] });
    }
    (geo, out)
}

pub fn build(doc: &Document, opts: &ExportOpts<'_>) -> Result<Vec<u8>, String> {
    let (geo, slides) = slides(doc, opts);
    let mut pkg = Package::new();
    pkg.add("[Content_Types].xml", parts::content_types(slides.len()).as_bytes())?;
    pkg.add("_rels/.rels", parts::ROOT_RELS.as_bytes())?;
    pkg.add("ppt/presentation.xml", parts::presentation(slides.len(), geo).as_bytes())?;
    pkg.add("ppt/_rels/presentation.xml.rels", parts::presentation_rels(slides.len()).as_bytes())?;
    pkg.add("ppt/slideMasters/slideMaster1.xml", parts::MASTER.as_bytes())?;
    pkg.add("ppt/slideMasters/_rels/slideMaster1.xml.rels", parts::MASTER_RELS.as_bytes())?;
    pkg.add("ppt/slideLayouts/slideLayout1.xml", parts::LAYOUT.as_bytes())?;
    pkg.add("ppt/slideLayouts/_rels/slideLayout1.xml.rels", parts::LAYOUT_RELS.as_bytes())?;
    pkg.add("ppt/theme/theme1.xml", parts::THEME.as_bytes())?;
    let mut media = 0usize;
    for (i, s) in slides.iter().enumerate() {
        pkg.add(&format!("ppt/slides/slide{}.xml", i + 1), s.xml.as_bytes())?;
        let mut names = Vec::new();
        for png in &s.pictures {
            media += 1;
            let name = format!("image{media}.png");
            pkg.add(&format!("ppt/media/{name}"), png)?;
            names.push(name);
        }
        pkg.add(&format!("ppt/slides/_rels/slide{}.xml.rels", i + 1), parts::slide_rels(&names).as_bytes())?;
    }
    let mut out = Vec::new();
    pkg.finish_into(&mut out)?;
    Ok(out)
}

impl Exporter for Pptx {
    fn id(&self) -> &'static str {
        "pptx"
    }
    fn ext(&self) -> &'static str {
        "pptx"
    }
    fn mime(&self) -> &'static str {
        "application/vnd.openxmlformats-officedocument.presentationml.presentation"
    }
    fn order(&self) -> u32 {
        30
    }
    fn export(&self, doc: &Document, opts: &ExportOpts<'_>, out: &mut dyn Write) -> Result<(), String> {
        let b = build(doc, opts)?;
        out.write_all(&b).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rtl_visual_order_reverses() {
        assert_eq!(visual_order(3, Dir::Rtl), vec![2, 1, 0]);
        assert_eq!(visual_order(3, Dir::Ltr), vec![0, 1, 2]);
    }

    #[test]
    fn paragraph_direction_per_text() {
        let p = para("إيداع نقدي", false, true, Align::Natural, 1100);
        assert!(p.contains(r#"rtl="1""#) && p.contains(r#"algn="r""#));
        let n = para("-125,000", false, true, Align::Right, 1100);
        assert!(!n.contains(r#"rtl="1""#), "numbers stay LTR so the sign is not flipped");
    }
}
