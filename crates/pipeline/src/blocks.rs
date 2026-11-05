//! Non-table content (letters, memos, invoices): text lines outside the grids are read
//! line by line (OCR, or the text layer), classified into blocks in reading order, and
//! every word gets a box for the searchable PDF. Text under a stamp is flagged, never
//! guessed; unclear text is flagged with its crop. Named fields are picked from the text.

use image::GrayImage;
use layout::{MarkKind, page_text, under_stamp, word_boxes};
use model::{Block, BlockAlign, BlockKind, CellJob, CropRef, Digits, Field, Flag, Role, Slot, TextChar, Word};

use crate::read;
use crate::text::cell_text;
use crate::validate::parse_value;

/// One page's non-table content.
pub(crate) struct PageText {
    pub blocks: Vec<Block>,
    pub words: Vec<Word>,
    pub fields: Vec<Field>,
    pub flags: Vec<Flag>,
    /// Some text segment exists outside the tables.
    pub any_text: bool,
}

fn has_arabic(s: &str) -> bool {
    s.chars().any(|c| ('\u{0621}'..='\u{064A}').contains(&c) || ('\u{0671}'..='\u{06D3}').contains(&c))
}

/// Logical words → their left-to-right visual order (same simplified bidi as the text
/// layer: in an Arabic line word order is reversed, runs of non-Arabic words keep theirs).
/// The transform is its own inverse.
pub(crate) fn visual_order(words: &[&str]) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..words.len()).collect();
    if !words.iter().any(|w| has_arabic(w)) {
        return idx;
    }
    idx.reverse();
    let mut i = 0;
    while i < idx.len() {
        if has_arabic(words[idx[i]]) {
            i += 1;
            continue;
        }
        let j = (i..idx.len()).find(|&k| has_arabic(words[idx[k]])).unwrap_or(idx.len());
        idx[i..j].reverse();
        i = j;
    }
    idx
}

/// Words of `text` with boxes inside `bbox`: real ink spans when their count matches the
/// words, else the box split in proportion to word lengths (visual order).
pub(crate) fn words_in(img: &GrayImage, text: &str, bbox: [u32; 4]) -> Vec<Word> {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() {
        return vec![];
    }
    let order = visual_order(&words);
    let spans = word_boxes(img, bbox);
    let mut boxes: Vec<[u32; 4]> = vec![bbox; words.len()];
    if spans.len() == words.len() {
        for (v, &wi) in order.iter().enumerate() {
            boxes[wi] = spans[v];
        }
    } else {
        let total: usize = words.iter().map(|w| w.chars().count() + 1).sum();
        let mut x = bbox[0] as f32;
        let unit = bbox[2] as f32 / total.max(1) as f32;
        for &wi in &order {
            let wd = unit * (words[wi].chars().count() + 1) as f32;
            boxes[wi] = [x as u32, bbox[1], (wd - unit).max(1.0) as u32, bbox[3]];
            x += wd;
        }
    }
    words.iter().zip(boxes).map(|(t, b)| Word { text: (*t).to_string(), bbox: b, ..Default::default() }).collect()
}

const REF_KEYS: &[&str] = &["رقم", "العدد", "المرجع", "الرقم", "ref", "ref.", "no.", "number", "invoice", "فاتورة", "التاريخ", "date"];

fn starts_with_any(t: &str, keys: &[&str]) -> bool {
    let l = t.to_lowercase();
    keys.iter().any(|k| l.starts_with(k) || l.contains(&format!(" {k}")))
}

/// Read the text outside `grids` on one page and build its blocks (without table blocks).
pub(crate) fn page_text_blocks(page: u32, dpi: u32, img: &GrayImage, chars: &[TextChar], grids: &[[u32; 4]]) -> PageText {
    let (lines, marks) = page_text(img, grids);
    let (w, h) = (img.width(), img.height());
    let mut out = PageText { blocks: vec![], words: vec![], fields: vec![], flags: vec![], any_text: false };
    // Read every segment: from the text layer when present, else with the Text reader.
    let segs: Vec<[u32; 4]> = lines.iter().flat_map(|l| l.segments.iter().copied()).collect();
    let texts: Vec<(String, f32)> = if !chars.is_empty() {
        segs.iter().map(|b| (cell_text(chars, *b), 1.0)).collect()
    } else if segs.is_empty() || model::engine(Slot::Text).is_none() {
        vec![(String::new(), 0.0); segs.len()]
    } else {
        let jobs: Vec<CellJob> = segs.iter().enumerate().map(|(i, b)| CellJob { idx: i, bbox: *b, role: Role::Details }).collect();
        let r = read::run(&[Slot::Text], page, dpi, img, &jobs, Digits::Western);
        (0..segs.len()).map(|i| r.by_cell.get(i).and_then(|v| v.first()).map(|x| (x.raw.clone(), x.p_min)).unwrap_or_default()).collect()
    };
    // Content margins for alignment.
    let (left, right) = segs.iter().fold((w, 0), |(a, b), s| (a.min(s[0]), b.max(s[0] + s[2])));
    let mid = (left + right) / 2;
    let page_rtl = texts.iter().filter(|t| has_arabic(&t.0)).count() * 2 >= texts.iter().filter(|t| !t.0.is_empty()).count();
    let first_grid_y = grids.iter().map(|g| g[1]).min().unwrap_or(h);
    let mut raw_blocks: Vec<(Block, u32)> = Vec::new(); // (block, line height)
    let mut si = 0;
    for l in &lines {
        for seg in &l.segments {
            let (text, p) = texts.get(si).cloned().unwrap_or_default();
            si += 1;
            if text.trim().is_empty() {
                continue;
            }
            out.any_text = true;
            let crop = CropRef { page, bbox: *seg, sha256: None };
            let rtl = has_arabic(&text);
            let cx = seg[0] + seg[2] / 2;
            let align = if cx.abs_diff(mid) < w / 20 && seg[2] < (right - left) * 4 / 5 {
                BlockAlign::Center
            } else if (seg[0] + seg[2]).abs_diff(right) < w / 25 {
                if rtl { BlockAlign::Start } else { BlockAlign::End }
            } else if seg[0].abs_diff(left) < w / 25 {
                if rtl { BlockAlign::End } else { BlockAlign::Start }
            } else {
                BlockAlign::Start
            };
            let short = text.split_whitespace().count() <= 8;
            let kind = if seg[1] + seg[3] > h * 93 / 100 {
                BlockKind::Footer
            } else if short && starts_with_any(&text, REF_KEYS) {
                BlockKind::RefLine
            } else if seg[1] < h / 8 && seg[1] < first_grid_y {
                BlockKind::Letterhead
            } else if short && align == BlockAlign::Center {
                BlockKind::Heading
            } else {
                BlockKind::Paragraph
            };
            if under_stamp(&marks, *seg) {
                out.flags.push(Flag::new("pipeline", "pipe_text_stamp").arg("raw", &text).arg("page", page + 1).crop(Some(&crop)).warn());
            } else if chars.is_empty() && p < crate::assemble::TAU_TEXT {
                out.flags.push(Flag::new("pipeline", "pipe_text_unclear").arg("raw", &text).crop(Some(&crop)).warn());
            }
            out.words.extend(words_in(img, &text, *seg));
            raw_blocks.push((Block { page, kind, text, bbox: Some(*seg), align, table: None, crop_ref: Some(crop) }, l.x_height));
        }
    }
    // Consecutive paragraph lines with a small gap and overlapping extent form one block.
    let mut blocks: Vec<Block> = Vec::new();
    let mut last_h = 0u32;
    for (b, lh) in raw_blocks {
        if let Some(prev) = blocks.last_mut()
            && prev.kind == BlockKind::Paragraph
            && b.kind == BlockKind::Paragraph
            && let (Some(pb), Some(bb)) = (prev.bbox, b.bbox)
            && bb[1] >= pb[1] + pb[3]
            && bb[1] - (pb[1] + pb[3]) < lh.max(last_h) * 2
            && bb[0] < pb[0] + pb[2]
            && pb[0] < bb[0] + bb[2]
        {
            prev.text = format!("{}\n{}", prev.text, b.text);
            let u = [pb[0].min(bb[0]), pb[1], (pb[0] + pb[2]).max(bb[0] + bb[2]) - pb[0].min(bb[0]), bb[1] + bb[3] - pb[1]];
            prev.bbox = Some(u);
            prev.crop_ref = Some(CropRef { page, bbox: u, sha256: None });
            if prev.text.lines().count() >= 3 {
                prev.align = BlockAlign::Justify;
            }
            last_h = lh;
            continue;
        }
        last_h = lh;
        blocks.push(b);
    }
    for m in &marks {
        let kind = match m.kind {
            MarkKind::Stamp => BlockKind::Stamp,
            MarkKind::Signature => BlockKind::Signature,
            MarkKind::Image => BlockKind::Image,
        };
        let crop = CropRef { page, bbox: m.bbox, sha256: None };
        blocks.push(Block { page, kind, text: String::new(), bbox: Some(m.bbox), align: BlockAlign::Start, table: None, crop_ref: Some(crop) });
    }
    out.fields = fields_from(&blocks);
    let _ = page_rtl;
    out.blocks = blocks;
    out
}

/// Reading order: per page, blocks are grouped into horizontal bands (a block joins the
/// band whose vertical extent it overlaps), bands top to bottom, and inside a band
/// right-to-left on an Arabic page, left-to-right otherwise. (Grouping first keeps the
/// order total; a pairwise "same band" comparator is not transitive.)
pub(crate) fn sort_blocks(blocks: &mut Vec<Block>, rtl: bool) {
    let bb = |b: &Block| b.bbox.unwrap_or_default();
    blocks.sort_by_key(|b| (b.page, bb(b)[1], bb(b)[0]));
    let mut bands: Vec<(u32, u32, u32, Vec<Block>)> = Vec::new(); // (page, top, bottom, blocks)
    for b in blocks.drain(..) {
        let r = bb(&b);
        match bands.last_mut() {
            Some((pg, _, bottom, v)) if *pg == b.page && r[1] < *bottom => {
                *bottom = (*bottom).max(r[1] + r[3]);
                v.push(b);
            }
            _ => bands.push((b.page, r[1], r[1] + r[3], vec![b])),
        }
    }
    for (_, _, _, mut v) in bands {
        if rtl {
            v.sort_by_key(|b| std::cmp::Reverse(bb(b)[0] + bb(b)[2]));
        } else {
            v.sort_by_key(|b| bb(b)[0]);
        }
        blocks.extend(v);
    }
}

/// The value after a label: text after ':' if any, else after the label words.
fn after_label<'a>(t: &'a str, label: &str) -> Option<&'a str> {
    let l = t.to_lowercase();
    let i = l.find(&label.to_lowercase())?;
    let rest = &t[i + label.len()..];
    let rest = rest.trim_start_matches([':', '：', ' ', '.', '#']);
    let v = rest.split_whitespace().next()?;
    Some(v.trim_end_matches(['،', ',', '.']))
}

/// Reference number, date and invoice fields from ref lines and headings. The raw text is
/// kept exactly; `value` is set only when the strict parsers accept it.
pub(crate) fn fields_from(blocks: &[Block]) -> Vec<Field> {
    let mut out: Vec<Field> = Vec::new();
    let mut put = |key: &str, raw: &str, b: &Block, role: Option<Role>| {
        if raw.is_empty() || out.iter().any(|f| f.key == key) {
            return;
        }
        let value = role.and_then(|r| parse_value(r, raw, None, true));
        out.push(Field { key: key.into(), raw: raw.into(), value, crop_ref: b.crop_ref.clone(), ..Default::default() });
    };
    for b in blocks.iter().filter(|b| matches!(b.kind, BlockKind::RefLine | BlockKind::Heading | BlockKind::Letterhead | BlockKind::Paragraph)) {
        for line in b.text.lines() {
            let l = line.to_lowercase();
            if l.contains("فاتورة") || l.contains("invoice") {
                for k in ["رقم الفاتورة", "invoice no", "invoice #", "invoice number"] {
                    if let Some(v) = after_label(line, k) {
                        put("invoice_no", v, b, None);
                    }
                }
                for k in ["تاريخ الفاتورة", "invoice date"] {
                    if let Some(v) = after_label(line, k) {
                        put("invoice_date", v, b, Some(Role::Date));
                    }
                }
            }
            for k in ["العدد", "المرجع", "الرقم", "ref. no", "ref no", "ref."] {
                if let Some(v) = after_label(line, k)
                    && v.chars().any(|c| c.is_numeric())
                {
                    put("ref_no", v, b, None);
                }
            }
            for k in ["التاريخ", "date"] {
                if let Some(v) = after_label(line, k)
                    && v.chars().any(|c| c.is_numeric())
                    && !l.contains("invoice")
                    && !l.contains("الفاتورة")
                {
                    put("doc_date", v, b, Some(Role::Date));
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visual_order_is_an_involution() {
        let w = ["اشتراك", "Microsoft", "365", "شهري"];
        let v = visual_order(&w);
        assert_eq!(v.iter().map(|&i| w[i]).collect::<Vec<_>>(), vec!["شهري", "Microsoft", "365", "اشتراك"]);
        assert_eq!(visual_order(&["Office", "furniture"]), vec![0, 1]);
    }

    #[test]
    fn reading_order_is_total_and_rtl() {
        let b = |x: u32, y: u32, w: u32, h: u32| Block {
            page: 0,
            kind: BlockKind::Paragraph,
            text: format!("{x}"),
            bbox: Some([x, y, w, h]),
            align: BlockAlign::Start,
            table: None,
            crop_ref: None,
        };
        // A tall block overlapping two short ones that do not overlap each other.
        let mut v = vec![b(0, 0, 100, 100), b(500, 0, 100, 20), b(300, 60, 100, 20), b(0, 300, 50, 20)];
        sort_blocks(&mut v, true);
        assert_eq!(v.iter().map(|x| x.text.as_str()).collect::<Vec<_>>(), vec!["500", "300", "0", "0"]);
        let mut many: Vec<Block> = (0..200u32).map(|i| b((i * 37) % 900, (i * 53) % 700, 40 + i % 90, 10 + i % 60)).collect();
        sort_blocks(&mut many, false);
        assert_eq!(many.len(), 200);
    }

    #[test]
    fn fields_from_ref_lines() {
        let b = |t: &str| Block { page: 0, kind: BlockKind::RefLine, text: t.into(), bbox: None, align: BlockAlign::Start, table: None, crop_ref: None };
        let f = fields_from(&[b("العدد: 1452/ق/7"), b("التاريخ: 12/03/2024"), b("Invoice No: INV-0042")]);
        let get = |k: &str| f.iter().find(|x| x.key == k).map(|x| x.raw.clone());
        assert_eq!(get("ref_no").as_deref(), Some("1452/ق/7"));
        assert_eq!(get("doc_date").as_deref(), Some("12/03/2024"));
        assert!(f.iter().find(|x| x.key == "doc_date").unwrap().value.is_some());
        assert_eq!(get("invoice_no").as_deref(), Some("INV-0042"));
    }
}
