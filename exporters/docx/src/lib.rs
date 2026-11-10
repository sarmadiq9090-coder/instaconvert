//! Word: hand-written OOXML (no fields, no external links). RTL tables use
//! `w:bidiVisual`; paragraph direction follows its first strong character and only
//! Arabic runs get `w:rtl`. A Review section lists every flag with original,
//! value used, reason, status and (when available) the cell crop. With the Review option
//! off the section still lists every fix (no crops), so the original stays in the file.
//!
//! Letters, memos and invoices: when the document has `blocks`, the body follows them in
//! reading order (letterhead, «العدد/التاريخ» lines, headings, justified paragraphs,
//! tables in place, signature, stamps as images). Text is written as read; it is never
//! "corrected", except for the fixes the user made to its words, which are shaded like a fixed
//! cell, with the original in the Review section. Tables no block points at follow at the end,
//! so nothing is dropped.
//!
//! Text pages (`text.rs`): a paragraph is one Word paragraph (its printed lines joined, no
//! hard breaks), headings found from the layout get Word heading styles, bullet lists are Word
//! lists and numbered items keep their printed numbers (Word would renumber them), each
//! paragraph is right-to-left (`w:bidi`) or not by its first strong character, and runs split
//! by direction (`ooxml::rtl_chars`), Arabic runs tagged `w:rtl` and `w:lang w:bidi`. Tables
//! stay Word tables. Every part is internal: styles and numbering, never fields or links.

mod text;

use std::fmt::Write as _;
use std::io::Write;

use linkme::distributed_slice;
use model::walk::{display_text, header, t};
use model::{Block, BlockAlign, BlockKind, CropRef, Dir, Document, EXPORTERS, ExportOpts, Exporter, RowKind, Table, reason_text};
use ooxml::{Line, Mark, Package, esc, first_strong_rtl, line_text, review_flags, review_texts, review_where, rtl_chars};
use text::{Family, Para, Shape};

pub struct Docx;

#[distributed_slice(EXPORTERS)]
static DOCX: &dyn Exporter = &Docx;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

const OPEN_FILL: &str = "FFE8B3";

/// The language of Arabic runs (Word's default Arabic: every Arabic variant shares its proofing).
const ARABIC_LANG: &str = "ar-SA";
const FIXED_FILL: &str = "D9F2EF";

/// Paragraph look beyond direction.
#[derive(Clone, Copy, Default)]
struct Style {
    bold: bool,
    /// Logical alignment (`start`/`end`/`center`/`both`); `None` = the direction's start.
    jc: Option<&'static str>,
    /// Font size in half-points.
    size: Option<u32>,
    /// Word heading style `Heading{n}`.
    heading: Option<u8>,
    list: Option<ListLook>,
}

/// How a list item is written.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ListLook {
    /// A Word bullet list (`numbering.xml` entry); the printed bullet is the list's glyph.
    Bullet(usize),
    /// The printed number stays in the text, with a hanging indent: Word's own numbering would
    /// renumber "1, 2, 4" as "1, 2, 3".
    Literal,
}

/// Font size (half-points) of heading levels 1..=3.
fn heading_size(level: u8) -> u32 {
    match level {
        1 => 32,
        2 => 28,
        _ => 26,
    }
}

/// One paragraph. `rtl_default` is used when the text has no strong character.
fn p(text: &str, bold: bool, rtl_default: bool) -> String {
    p_styled(text, Style { bold, ..Default::default() }, rtl_default)
}

fn p_styled(text: &str, st: Style, rtl_default: bool) -> String {
    p_runs(text, &[(text.to_string(), None)], st, rtl_default)
}

/// A printed line of a block: a word the user fixed, or one with an open flag, is shaded like
/// such a cell.
fn p_line(line: &Line, st: Style, rtl_default: bool) -> String {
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
    p_runs(&line_text(line), &parts, st, rtl_default)
}

/// One paragraph of `parts`; `whole` is their text, which sets the direction.
fn p_runs(whole: &str, parts: &[(String, Option<&str>)], st: Style, rtl_default: bool) -> String {
    // No strong character: a number ("-125,000", "28/04/2025") is a left-to-right paragraph, so
    // its sign stays where it was read; anything else follows the document.
    let numeric = whole.chars().any(|c| c.is_numeric());
    let rtl = first_strong_rtl(whole).unwrap_or(rtl_default && !numeric);
    let jc = match st.jc {
        Some(j) => format!(r#"<w:jc w:val="{j}"/>"#),
        // An LTR paragraph (numbers, Latin) inside an RTL document lines up with the RTL text.
        None if !rtl && rtl_default => r#"<w:jc w:val="end"/>"#.to_string(),
        None => String::new(),
    };
    // pPr children in schema order: pStyle, keepNext, numPr, bidi, ind, jc.
    let mut ppr = String::new();
    if let Some(n) = st.heading {
        let _ = write!(ppr, r#"<w:pStyle w:val="Heading{n}"/><w:keepNext/>"#);
    } else if st.list.is_some() {
        ppr.push_str(r#"<w:pStyle w:val="ListParagraph"/>"#);
    }
    if let Some(ListLook::Bullet(id)) = st.list {
        let _ = write!(ppr, r#"<w:numPr><w:ilvl w:val="0"/><w:numId w:val="{id}"/></w:numPr>"#);
    }
    ppr.push_str(if rtl { "<w:bidi/>" } else { r#"<w:bidi w:val="0"/>"# });
    if st.list == Some(ListLook::Literal) {
        ppr.push_str(r#"<w:ind w:start="720" w:hanging="360"/>"#);
    }
    ppr.push_str(&jc);
    let mut s = format!("<w:p><w:pPr>{ppr}</w:pPr>");
    let all: String = parts.iter().map(|(t, _)| t.as_str()).collect();
    let dirs = rtl_chars(&all, rtl);
    let b = if st.bold { "<w:b/><w:bCs/>" } else { "" };
    let sz = st.size.map(|n| format!(r#"<w:sz w:val="{n}"/><w:szCs w:val="{n}"/>"#)).unwrap_or_default();
    let mut at = 0;
    for (text, fill) in parts {
        let shd = fill.map(|f| format!(r#"<w:shd w:val="clear" w:color="auto" w:fill="{f}"/>"#)).unwrap_or_default();
        let mut run = |ar: bool, txt: &str| {
            // rPr children in schema order: rFonts, b, bCs, sz, szCs, shd, rtl, lang.
            let r = if ar { format!(r#"<w:rtl/><w:lang w:bidi="{ARABIC_LANG}"/>"#) } else { String::new() };
            let _ = write!(
                s,
                r#"<w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:cs="Arial"/>{b}{sz}{shd}{r}</w:rPr><w:t xml:space="preserve">{}</w:t></w:r>"#,
                esc(txt)
            );
        };
        let mut cur = String::new();
        let mut cur_rtl = false;
        for c in text.chars() {
            let r = dirs.get(at).copied().unwrap_or(rtl);
            at += 1;
            if !cur.is_empty() && r != cur_rtl {
                run(cur_rtl, &cur);
                cur.clear();
            }
            cur_rtl = r;
            cur.push(c);
        }
        if !cur.is_empty() {
            run(cur_rtl, &cur);
        }
    }
    s.push_str("</w:p>");
    s
}

fn tbl_start(rtl: bool) -> String {
    let bv = if rtl { "<w:bidiVisual/>" } else { "" };
    format!(
        r#"<w:tbl><w:tblPr>{bv}<w:tblW w:w="5000" w:type="pct"/><w:tblBorders><w:top w:val="single" w:sz="4" w:color="A0A0A0"/><w:bottom w:val="single" w:sz="4" w:color="A0A0A0"/><w:start w:val="single" w:sz="4" w:color="A0A0A0"/><w:end w:val="single" w:sz="4" w:color="A0A0A0"/><w:insideH w:val="single" w:sz="4" w:color="A0A0A0"/><w:insideV w:val="single" w:sz="4" w:color="A0A0A0"/></w:tblBorders></w:tblPr>"#
    )
}

fn tc(inner: &str, fill: Option<&str>) -> String {
    let shd = fill.map(|f| format!(r#"<w:tcPr><w:shd w:val="clear" w:color="auto" w:fill="{f}"/></w:tcPr>"#)).unwrap_or_default();
    format!("<w:tc>{shd}{inner}</w:tc>")
}

/// An inline picture `w`×`h` EMU in its own paragraph.
fn image_xml(rid: &str, id: usize, w: u64, h: u64, jc: Option<&str>, rtl: bool) -> String {
    let ppr = match (jc, rtl) {
        (Some(j), true) => format!(r#"<w:pPr><w:bidi/><w:jc w:val="{j}"/></w:pPr>"#),
        (Some(j), false) => format!(r#"<w:pPr><w:jc w:val="{j}"/></w:pPr>"#),
        (None, true) => "<w:pPr><w:bidi/></w:pPr>".to_string(),
        (None, false) => String::new(),
    };
    format!(
        r#"<w:p>{ppr}<w:r><w:drawing><wp:inline xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"><wp:extent cx="{w}" cy="{h}"/><wp:docPr id="{id}" name="image{id}"/><a:graphic xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:nvPicPr><pic:cNvPr id="{id}" name="image{id}.png"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="{rid}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{w}" cy="{h}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
    )
}

fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    (png.len() > 24 && &png[1..4] == b"PNG")
        .then(|| (u32::from_be_bytes([png[16], png[17], png[18], png[19]]), u32::from_be_bytes([png[20], png[21], png[22], png[23]])))
}

/// The bullet glyphs of Word lists, by `numId - 1`.
#[derive(Default)]
struct Numbering(Vec<char>);

impl Numbering {
    fn bullet(&mut self, glyph: char) -> usize {
        let i = self.0.iter().position(|&g| g == glyph).unwrap_or_else(|| {
            self.0.push(glyph);
            self.0.len() - 1
        });
        i + 1
    }

    fn xml(&self) -> String {
        let mut s = format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:numbering xmlns:w="{W}">"#);
        for (i, g) in self.0.iter().enumerate() {
            let _ = write!(
                s,
                r#"<w:abstractNum w:abstractNumId="{i}"><w:multiLevelType w:val="singleLevel"/><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="bullet"/><w:lvlText w:val="{}"/><w:lvlJc w:val="start"/><w:pPr><w:ind w:start="720" w:hanging="360"/></w:pPr><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:cs="Arial"/></w:rPr></w:lvl></w:abstractNum>"#,
                esc(&g.to_string())
            );
        }
        for i in 0..self.0.len() {
            let _ = write!(s, r#"<w:num w:numId="{}"><w:abstractNumId w:val="{i}"/></w:num>"#, i + 1);
        }
        s.push_str("</w:numbering>");
        s
    }
}

/// Styles the body uses: Normal (with the Arabic language for complex-script text), headings
/// 1–3 (outline levels, so Word's navigation pane lists them) and List Paragraph.
fn styles_xml() -> String {
    let mut s = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles xmlns:w="{W}"><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:cs="Arial"/><w:sz w:val="22"/><w:szCs w:val="22"/><w:lang w:val="en-US" w:eastAsia="en-US" w:bidi="{ARABIC_LANG}"/></w:rPr></w:rPrDefault><w:pPrDefault/></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style>"#
    );
    for n in 1..=3u8 {
        let _ = write!(
            s,
            r#"<w:style w:type="paragraph" w:styleId="Heading{n}"><w:name w:val="heading {n}"/><w:basedOn w:val="Normal"/><w:next w:val="Normal"/><w:uiPriority w:val="9"/><w:qFormat/><w:pPr><w:keepNext/><w:keepLines/><w:spacing w:before="240" w:after="120"/><w:outlineLvl w:val="{}"/></w:pPr><w:rPr><w:b/><w:bCs/><w:sz w:val="{sz}"/><w:szCs w:val="{sz}"/></w:rPr></w:style>"#,
            n - 1,
            sz = heading_size(n)
        );
    }
    s.push_str(r#"<w:style w:type="paragraph" w:styleId="ListParagraph"><w:name w:val="List Paragraph"/><w:basedOn w:val="Normal"/><w:uiPriority w:val="34"/><w:qFormat/><w:pPr><w:ind w:start="720"/><w:contextualSpacing/></w:pPr></w:style></w:styles>"#);
    s
}

/// Pictures collected while writing the body (relationship id, PNG bytes).
#[derive(Default)]
struct Media(Vec<(String, Vec<u8>)>);

impl Media {
    /// Add a picture; returns its paragraph. `max_w` caps the width (EMU), aspect kept.
    fn picture(&mut self, png: Vec<u8>, natural_w: u64, natural_h: u64, max_w: u64, jc: Option<&str>, rtl: bool) -> String {
        let (w, h) = (natural_w.max(1), natural_h.max(1));
        let (w, h) = if w > max_w { (max_w, h * max_w / w) } else { (w, h) };
        let n = self.0.len() + 1;
        let rid = format!("rIdImg{n}");
        let xml = image_xml(&rid, n, w, h.max(1), jc, rtl);
        self.0.push((rid, png));
        xml
    }
}

fn table_xml(doc: &Document, tb: &Table, l: model::Lang, ti: usize, body: &mut String) {
    let rtl = tb.dir == Dir::Rtl;
    if doc.tables.len() > 1 && doc.blocks.is_empty() {
        body.push_str(&p(&reason_text("exp_table", &[("n".to_string(), (ti + 1).to_string())].into(), l), true, rtl));
    }
    body.push_str(&tbl_start(rtl));
    // Column widths by role (A4 text width 9638 twips): serials narrow, dates and amounts
    // wide enough for "28/04/2025" and "1,096,000" on one line, details the rest.
    let weights: Vec<u32> = tb
        .columns
        .iter()
        .map(|c| match c.role {
            model::Role::Serial => 6,
            model::Role::Details => 30,
            model::Role::Date => 15,
            r if r.is_money() => 16,
            _ => 12,
        })
        .collect();
    let sum: u32 = weights.iter().sum::<u32>().max(1);
    body.push_str("<w:tblGrid>");
    for w in &weights {
        let _ = write!(body, r#"<w:gridCol w:w="{}"/>"#, 9638 * w / sum);
    }
    body.push_str("</w:tblGrid>");
    body.push_str("<w:tr><w:trPr><w:tblHeader/></w:trPr>");
    for c in &tb.columns {
        body.push_str(&tc(&p(&header(c, l), true, rtl), Some("DDEFEC")));
    }
    body.push_str("</w:tr>");
    for r in tb.rows.iter().filter(|r| r.kind == RowKind::Data) {
        body.push_str("<w:tr>");
        for c in &tb.columns {
            let cell = r.cell(&c.key);
            let cref = format!("{}/{}/{}", tb.id, r.id, c.key);
            let open = doc.flags.iter().any(|f| f.is_open() && f.cell.as_deref() == Some(&cref));
            let fill = if open {
                Some(OPEN_FILL)
            } else if cell.is_some_and(|c| c.fix.is_some()) {
                Some(FIXED_FILL)
            } else {
                None
            };
            body.push_str(&tc(&p(cell.map(display_text).unwrap_or(""), false, rtl), fill));
        }
        body.push_str("</w:tr>");
    }
    body.push_str("</w:tbl>");
    if let Some(pt) = &tb.printed_total {
        body.push_str(&p(&format!("{}: {}", t("exp_printed_total", l), pt.raw), true, rtl));
    }
    if let Some(w) = &tb.words {
        body.push_str(&p(&w.raw, false, rtl));
    }
}

fn jc_of(a: BlockAlign) -> Option<&'static str> {
    match a {
        BlockAlign::Start => None,
        BlockAlign::Center => Some("center"),
        BlockAlign::End => Some("end"),
        BlockAlign::Justify => Some("both"),
    }
}

/// Text width of the page body (A4 minus 2 cm margins) in EMU.
const BODY_W_EMU: u64 = 6_120_000;

/// Where a block's text goes, and how it is shaped.
struct Out<'a> {
    media: &'a mut Media,
    numbering: &'a mut Numbering,
    body: &'a mut String,
}

fn block_xml(doc: &Document, b: &Block, lines: &[Line], shape: &Shape, opts: &ExportOpts<'_>, rtl_doc: bool, out: &mut Out<'_>) {
    let jc = jc_of(b.align);
    let st = |bold: bool, size: Option<u32>, jc: Option<&'static str>| Style { bold, jc, size, ..Default::default() };
    let style = match b.kind {
        BlockKind::Letterhead => st(true, Some(28), jc.or(Some("center"))),
        BlockKind::Heading => st(true, Some(28), jc),
        BlockKind::RefLine => st(false, None, jc),
        BlockKind::Paragraph => st(false, None, jc),
        BlockKind::Signature => st(true, None, jc.or(Some("end"))),
        BlockKind::Footer => st(false, Some(18), jc.or(Some("center"))),
        BlockKind::Stamp | BlockKind::Image | BlockKind::Table => st(false, None, jc),
    };
    if matches!(b.kind, BlockKind::Stamp | BlockKind::Image | BlockKind::Signature) {
        let crop = b.crop_ref.clone().or_else(|| b.bbox.map(|bb| CropRef { page: b.page, bbox: bb, sha256: None }));
        if let (Some(img), Some(cr)) = (opts.images, crop.as_ref())
            && let Some(png) = img.crop_png(cr)
            && let Some((wpx, hpx)) = png_size(&png)
        {
            // Real size on paper: pixels at the page's dpi.
            let dpi = u64::from(doc.pages.iter().find(|p| p.i == cr.page).map_or(150, |p| p.dpi.max(1)));
            let (w, h) = (u64::from(wpx) * 914_400 / dpi, u64::from(hpx) * 914_400 / dpi);
            let img_jc = style.jc.or(if b.kind == BlockKind::Stamp { Some("center") } else { None });
            out.body.push_str(&out.media.picture(png, w, h, BODY_W_EMU, img_jc, rtl_doc));
            if b.kind != BlockKind::Signature || b.text.trim().is_empty() {
                return;
            }
        }
    }
    if b.text.is_empty() && matches!(b.kind, BlockKind::Stamp | BlockKind::Image) {
        return;
    }
    match shape {
        Shape::Heading(level, line) => {
            let st = Style { bold: true, size: Some(heading_size(*level)), heading: Some(*level), ..style };
            out.body.push_str(&p_line(line, st, rtl_doc));
        }
        Shape::Body(paras) => {
            for para in paras {
                match para {
                    Para::Text(line) => out.body.push_str(&p_line(line, style, rtl_doc)),
                    Para::Item { family, line, marker } => {
                        // A bullet becomes the Word list's own glyph, unless the user fixed it.
                        let plain_marker = line.first().is_some_and(|p| p.mark == Mark::Plain && p.text.len() >= *marker && *marker > 0);
                        let (look, line) = match family {
                            Family::Bullet(g) if plain_marker => {
                                let mut line = line.clone();
                                line[0].text.drain(..*marker);
                                if line[0].text.is_empty() {
                                    line.remove(0);
                                }
                                (ListLook::Bullet(out.numbering.bullet(*g)), line)
                            }
                            _ => (ListLook::Literal, line.clone()),
                        };
                        out.body.push_str(&p_line(&line, Style { list: Some(look), ..style }, rtl_doc));
                    }
                }
            }
        }
        // Each printed line is its own paragraph with the same look.
        Shape::Lines => {
            for line in lines {
                out.body.push_str(&p_line(line, style, rtl_doc));
            }
        }
    }
}

/// How many blocks from the first one sit on the same printed line (same page, boxes
/// overlapping vertically by at least half the shorter one). Tables never join a line.
fn same_line(blocks: &[Block]) -> usize {
    let Some(first) = blocks.first() else { return 0 };
    let Some(a) = first.bbox else { return 1 };
    let overlap = |b: [u32; 4]| {
        let top = a[1].max(b[1]);
        let bottom = (a[1] + a[3]).min(b[1] + b[3]);
        bottom > top && (bottom - top) * 2 >= a[3].min(b[3])
    };
    1 + blocks[1..].iter().take_while(|b| b.kind != BlockKind::Table && b.page == first.page && b.bbox.is_some_and(overlap)).count()
}

/// A borderless one-row table, cells in visual order (with `bidiVisual` in Arabic the
/// first cell is the rightmost, so cells go right-to-left there).
fn side_by_side(doc: &Document, blocks: &[Block], lines: &[Vec<Line>], shapes: &[Shape], opts: &ExportOpts<'_>, rtl_doc: bool, out: &mut Out<'_>) {
    let mut order: Vec<(&Block, (&Vec<Line>, &Shape))> = blocks.iter().zip(lines.iter().zip(shapes)).collect();
    order.sort_by_key(|(b, _)| b.bbox.map_or(0, |x| x[0]));
    if rtl_doc {
        order.reverse();
    }
    let bv = if rtl_doc { "<w:bidiVisual/>" } else { "" };
    out.body.push_str(&format!(
        r#"<w:tbl><w:tblPr>{bv}<w:tblW w:w="5000" w:type="pct"/><w:tblBorders><w:top w:val="nil"/><w:start w:val="nil"/><w:bottom w:val="nil"/><w:end w:val="nil"/><w:insideH w:val="nil"/><w:insideV w:val="nil"/></w:tblBorders></w:tblPr><w:tr>"#
    ));
    for (b, (lines, shape)) in order {
        let mut cell = String::new();
        block_xml(doc, b, lines, shape, opts, rtl_doc, &mut Out { media: out.media, numbering: out.numbering, body: &mut cell });
        if !cell.contains("<w:p>") && !cell.contains("<w:p ") {
            cell.push_str("<w:p/>");
        }
        out.body.push_str(&format!("<w:tc>{cell}</w:tc>"));
    }
    out.body.push_str("</w:tr></w:tbl>");
}

pub fn build(doc: &Document, opts: &ExportOpts<'_>) -> Result<Vec<u8>, String> {
    let l = opts.lang;
    let rtl_doc = l == model::Lang::Ar;
    let mut body = String::new();
    let mut media = Media::default();
    let mut numbering = Numbering::default();
    if doc.blocks.is_empty() {
        if let Some(name) = &doc.source.name {
            body.push_str(&p(name, true, rtl_doc));
        }
        let args = [("n".to_string(), doc.summary.open.to_string()), ("diff".to_string(), doc.summary.diff.clone().unwrap_or_default())].into();
        body.push_str(&p(&reason_text(&doc.summary.match_bar, &args, l), false, rtl_doc));
        for (ti, tb) in doc.tables.iter().enumerate() {
            table_xml(doc, tb, l, ti, &mut body);
        }
    } else {
        let mut used = std::collections::HashSet::new();
        let lines = ooxml::block_lines(doc);
        let shapes = text::shapes(doc, &lines);
        let mut i = 0;
        while i < doc.blocks.len() {
            let b = &doc.blocks[i];
            if b.kind == BlockKind::Table {
                if let Some((ti, tb)) = b.table.as_deref().and_then(|id| doc.tables.iter().enumerate().find(|(_, t)| t.id == id))
                    && used.insert(tb.id.clone())
                {
                    table_xml(doc, tb, l, ti, &mut body);
                }
                i += 1;
                continue;
            }
            // Blocks printed side by side (letterhead: ministry | logo | number and date)
            // become one borderless row, so the header keeps its shape.
            let n = same_line(&doc.blocks[i..]);
            if n >= 2 {
                let mut out = Out { media: &mut media, numbering: &mut numbering, body: &mut body };
                side_by_side(doc, &doc.blocks[i..i + n], &lines[i..i + n], &shapes[i..i + n], opts, rtl_doc, &mut out);
                i += n;
                continue;
            }
            block_xml(doc, b, &lines[i], &shapes[i], opts, rtl_doc, &mut Out { media: &mut media, numbering: &mut numbering, body: &mut body });
            i += 1;
        }
        for (ti, tb) in doc.tables.iter().enumerate().filter(|(_, t)| !used.contains(&t.id)) {
            table_xml(doc, tb, l, ti, &mut body);
        }
    }
    let flags = review_flags(doc, opts.review);
    let args = [("n".to_string(), doc.summary.open.to_string()), ("diff".to_string(), doc.summary.diff.clone().unwrap_or_default())].into();
    let match_line = reason_text(&doc.summary.match_bar, &args, l);
    if !opts.review && flags.is_empty() && !doc.blocks.is_empty() && doc.summary.open > 0 {
        // No Review section to carry it: the open count is still in the file.
        body.push_str(&p(&match_line, false, rtl_doc));
    }
    if opts.review || !flags.is_empty() {
        body.push_str(&p(&t("exp_review", l), true, rtl_doc));
        if flags.is_empty() {
            body.push_str(&p(&t("exp_no_flags", l), false, rtl_doc));
        } else {
            if !doc.blocks.is_empty() {
                body.push_str(&p(&match_line, false, rtl_doc));
            }
            body.push_str(&tbl_start(rtl_doc));
            body.push_str("<w:tr><w:trPr><w:tblHeader/></w:trPr>");
            let heads = ["exp_cell", "exp_original", "exp_value", "exp_reason", "exp_status", "exp_crop"];
            for h in &heads[..if opts.review { 6 } else { 5 }] {
                body.push_str(&tc(&p(&t(h, l), true, rtl_doc), Some("DDEFEC")));
            }
            body.push_str("</w:tr>");
            for fl in flags {
                let (_, orig, used) = review_texts(doc, fl);
                body.push_str("<w:tr>");
                for txt in [review_where(fl, l), orig, used, reason_text(&fl.reason, &fl.args, l), ooxml::status_label(fl, l)] {
                    body.push_str(&tc(&p(&txt, false, rtl_doc), None));
                }
                if opts.review {
                    let mut crop = p("", false, rtl_doc);
                    if let (Some(img), Some(cr)) = (opts.images, fl.crop_ref.as_ref())
                        && let Some(png) = img.crop_png(cr)
                        && let Some((w, h)) = png_size(&png)
                    {
                        // Fit into 2.5 cm wide max, keep aspect.
                        crop = media.picture(png, u64::from(w) * 9525, u64::from(h) * 9525, 900_000, None, false);
                    }
                    body.push_str(&tc(&crop, None));
                }
                body.push_str("</w:tr>");
            }
            body.push_str("</w:tbl>");
        }
    }
    let sect_bidi = if rtl_doc { "<w:bidi/>" } else { "" };
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1134" w:right="1134" w:bottom="1134" w:left="1134" w:header="567" w:footer="567" w:gutter="0"/>{sect_bidi}</w:sectPr></w:body></w:document>"#
    );
    let ct = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>"#;
    let ct = if numbering.0.is_empty() {
        format!("{ct}</Types>")
    } else {
        format!(
            r#"{ct}<Override PartName="/word/numbering.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml"/></Types>"#
        )
    };
    let rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let mut doc_rels = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdStyles" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>"#,
    );
    if !numbering.0.is_empty() {
        doc_rels.push_str(
            r#"<Relationship Id="rIdNumbering" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/>"#,
        );
    }
    for (i, (rid, _)) in media.0.iter().enumerate() {
        let _ = write!(
            doc_rels,
            r#"<Relationship Id="{rid}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image{}.png"/>"#,
            i + 1
        );
    }
    doc_rels.push_str("</Relationships>");
    let mut pkg = Package::new();
    pkg.add("[Content_Types].xml", ct.as_bytes())?;
    pkg.add("_rels/.rels", rels.as_bytes())?;
    pkg.add("word/document.xml", document.as_bytes())?;
    pkg.add("word/_rels/document.xml.rels", doc_rels.as_bytes())?;
    pkg.add("word/styles.xml", styles_xml().as_bytes())?;
    if !numbering.0.is_empty() {
        pkg.add("word/numbering.xml", numbering.xml().as_bytes())?;
    }
    for (i, (_, png)) in media.0.iter().enumerate() {
        pkg.add(&format!("word/media/image{}.png", i + 1), png)?;
    }
    let mut out = Vec::new();
    pkg.finish_into(&mut out)?;
    Ok(out)
}

impl Exporter for Docx {
    fn id(&self) -> &'static str {
        "docx"
    }
    fn ext(&self) -> &'static str {
        "docx"
    }
    fn mime(&self) -> &'static str {
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
    }
    fn order(&self) -> u32 {
        20
    }
    fn export(&self, doc: &Document, opts: &ExportOpts<'_>, out: &mut dyn Write) -> Result<(), String> {
        let b = build(doc, opts)?;
        out.write_all(&b).map_err(|e| e.to_string())
    }
}
