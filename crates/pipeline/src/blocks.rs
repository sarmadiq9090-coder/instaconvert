//! Non-table content (letters, memos, invoices): text lines outside the grids are read
//! line by line (OCR, or the text layer), classified into blocks in reading order, and
//! every word gets a box for the searchable PDF. Text under a stamp is flagged, never
//! guessed; unclear text is flagged with its crop. Named fields are picked from the text.
//!
//! No number may vanish silently from a line: `guard_numbers` cross-checks the digits of every
//! OCR'd line and flags the line when it finds doubt. A false flag costs a glance at the
//! original; a silent loss costs a wrong document.

use image::GrayImage;
use layout::{MarkKind, page_text, under_stamp, word_boxes};
use model::{Block, BlockAlign, BlockKind, CellJob, CropRef, Digits, Field, Flag, Gray, Read, Role, Slot, TextChar, Word};
use ocr_common::{Crop, crop, digit_shaped, indic_shaped, ink_height, number_tokens, read_together, word_spans};

use crate::read;
use crate::text::cell_text;
use crate::validate::parse_value;

#[linkme::distributed_slice(model::REASONS)]
static TEXT_REASONS: &[model::Reason] = &[
    model::Reason {
        key: "pipe_text_number",
        ar: "قد يكون في السطر «{raw}» رقم ناقص أو خاطئ؛ قارنه بالأصل",
        en: "A number in the line “{raw}” may be missing or wrong; compare it with the original",
    },
    model::Reason {
        key: "pipe_text_number_order",
        ar: "الأرقام المتجاورة في السطر «{raw}» قد يكون ترتيبها مختلفًا؛ قارنها بالأصل",
        en: "The numbers next to each other in the line “{raw}” may be in another order; compare them with the original",
    },
    model::Reason {
        key: "pipe_text_unread",
        ar: "في الصفحة {page} سطر مكتوب لم يُقرأ؛ قارنه بالأصل",
        en: "A written line on page {page} could not be read; compare it with the original",
    },
];

/// A reading of a span counts as a number from this confidence (masked reads keep the unmasked
/// probability, so ink that is really letters scores low).
const NUMBER_MIN_P: f32 = 0.5;

/// What the number guard found on a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct LineDoubt {
    /// A number is missing, or readers differ on it.
    number: bool,
    /// Their order in this Arabic line cannot be settled from the ink.
    order: bool,
    /// A second reader read the whole line the same, letter for letter: not unclear, whatever
    /// the first reader's confidence.
    confirmed: bool,
}

fn has_indic(s: &str) -> bool {
    s.chars().any(|c| ('\u{0660}'..='\u{0669}').contains(&c) || ('\u{06F0}'..='\u{06F9}').contains(&c))
}

/// Groups of digits whose order an Arabic line does not settle: numbers alone next to each other,
/// or joined by a dash ("0770-123-4567"). A right-to-left paragraph prints those last group
/// first; a left-to-right block inside it prints them first group first; the ink looks the same.
fn number_order_open(text: &str) -> bool {
    let bare = |w: &str| w.chars().any(ocr_common::is_digit) && !w.chars().any(|c| c.is_alphabetic());
    let words: Vec<&str> = text.split_whitespace().collect();
    has_arabic(text) && (words.windows(2).any(|p| bare(p[0]) && bare(p[1])) || number_tokens(text).iter().any(|t| t.contains('-')))
}

/// Seven or more Arabic-Indic digits in a row: a date or an amount whose separators may have been
/// read as digits (a thin "/" looks like ١, and all three readers can agree on it).
fn indic_run_too_long(text: &str) -> bool {
    let mut run = 0;
    for c in text.chars() {
        run = if ('\u{0660}'..='\u{0669}').contains(&c) || ('\u{06F0}'..='\u{06F9}').contains(&c) { run + 1 } else { 0 };
        if run >= 7 {
            return true;
        }
    }
    false
}

/// A digit stuck to Arabic letters ("١شتراك", "٥٠ر"): a letter read as a digit, or a separator read
/// as a letter. A separator between them is how references are written ("4567/ق").
fn digit_glued_to_letters(text: &str) -> bool {
    text.split_whitespace().any(|w| w.chars().any(ocr_common::is_digit) && has_arabic(w) && !w.contains(['/', '-']))
}

/// A second reader of a whole line: does it find the same numbers? (Order apart: the line's order
/// has its own check, and a reader of pixels knows only left to right.)
fn same_numbers(a: &[String], b: &[String]) -> bool {
    let sorted = |v: &[String]| {
        let mut s = v.to_vec();
        s.sort();
        s
    };
    sorted(a) == sorted(b)
}

/// Word spans of a one-line crop that look like numbers, close neighbours joined.
fn number_spans(c: &Crop, shaped: &dyn Fn(&Crop, u32, u32) -> bool) -> Vec<(u32, u32)> {
    let ink_h = ink_height(c);
    let mut out: Vec<(u32, u32)> = Vec::new();
    for (x0, x1) in word_spans(c).into_iter().filter(|s| shaped(c, s.0, s.1)) {
        match out.last_mut() {
            Some(p) if read_together(*p, (x0, x1), ink_h) => p.1 = x1,
            _ => out.push((x0, x1)),
        }
    }
    out
}

/// Numbers in `reads` that a reader is sure of.
fn sure_tokens(reads: &[&Read]) -> Vec<String> {
    reads.iter().filter(|r| r.p_min >= NUMBER_MIN_P).flat_map(|r| number_tokens(&r.raw)).collect()
}

/// Cross-check the digits of each OCR'd line (`reads[i]` for `segs[i]`) with a second reader.
///
/// - The line reader already read number spans of Arabic lines with two readers; a difference
///   comes as `alts`.
/// - Latin lines (and lines read as nothing): v5-ar over the whole line, one run per line.
/// - Arabic-Indic numbers alone on a line: their own readers on the spans shaped like numbers;
///   each number must be read the same by one of them.
/// - More number-shaped ink than numbers in the read: those spans are read, and a number
///   found there that the line lacks is a loss. No run when the counts match.
fn guard_numbers(page: u32, dpi: u32, img: &GrayImage, segs: &[[u32; 4]], reads: &[Read]) -> Vec<LineDoubt> {
    let gray = Gray { w: img.width(), h: img.height(), px: img.as_raw() };
    let mut out = vec![LineDoubt::default(); segs.len()];
    let tokens: Vec<Vec<String>> = reads.iter().map(|r| number_tokens(&r.raw)).collect();
    let mut whole: Vec<CellJob> = Vec::new();
    let mut indic: Vec<(usize, u32, u32)> = Vec::new();
    let mut western: Vec<(usize, u32, u32)> = Vec::new();
    for (i, r) in reads.iter().enumerate() {
        out[i].number = !r.alts.is_empty() || indic_run_too_long(&r.raw) || digit_glued_to_letters(&r.raw);
        out[i].order = number_order_open(&r.raw);
        if !has_arabic(&r.raw) && !has_indic(&r.raw) {
            whole.push(CellJob { idx: i, bbox: segs[i], role: Role::Date });
            continue;
        }
        let Some(c) = crop(&gray, segs[i]) else { continue };
        if !has_arabic(&r.raw) {
            indic.extend(number_spans(&c, &indic_shaped).into_iter().map(|(a, b)| (i, a, b)));
        }
        let shaped = number_spans(&c, &digit_shaped);
        if tokens[i].len() < shaped.len() {
            western.extend(shaped.into_iter().map(|(a, b)| (i, a, b)));
        }
    }
    let span_jobs = |list: &[(usize, u32, u32)], role: Role| -> Vec<CellJob> {
        list.iter().enumerate().map(|(k, &(i, a, b))| CellJob { idx: k, bbox: [segs[i][0] + a, segs[i][1], b - a, segs[i][3]], role }).collect()
    };
    let by_line = |list: &[(usize, u32, u32)], by_cell: &[Vec<Read>], i: usize| -> Vec<Read> {
        list.iter().zip(by_cell).filter(|(s, _)| s.0 == i).flat_map(|(_, v)| v.iter().cloned()).collect()
    };
    if !whole.is_empty() {
        let r = crate::read::run(&[Slot::NumB], page, dpi, img, &whole, Digits::Western);
        // No second reader: numbers it should have checked stay in doubt.
        if !r.missing.is_empty() {
            for j in whole.iter().filter(|j| !tokens[j.idx].is_empty()) {
                out[j.idx].number = true;
            }
        }
        for j in &whole {
            let Some(second) = r.by_cell.get(j.idx).and_then(|v| v.first()) else { continue };
            let found = number_tokens(&second.raw);
            // A line read as nothing: specks read as digits only with little confidence.
            let doubt = if tokens[j.idx].is_empty() { second.p_min >= NUMBER_MIN_P && !found.is_empty() } else { !same_numbers(&tokens[j.idx], &found) };
            out[j.idx].number |= doubt;
            let letters = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_lowercase();
            out[j.idx].confirmed = !reads[j.idx].raw.trim().is_empty() && letters(&reads[j.idx].raw) == letters(&second.raw);
        }
    }
    if !indic.is_empty() {
        let r = crate::read::run(&[Slot::IndicA, Slot::IndicB], page, dpi, img, &span_jobs(&indic, Role::Amount), Digits::Indic);
        for (i, doubt) in out.iter_mut().enumerate().filter(|(i, _)| !has_arabic(&reads[*i].raw) && has_indic(&reads[*i].raw)) {
            let second = by_line(&indic, &r.by_cell, i);
            let found: Vec<String> = second.iter().flat_map(|x| number_tokens(&x.raw)).collect();
            doubt.number |= tokens[i].iter().any(|t| !found.contains(t));
        }
    }
    if !western.is_empty() {
        let jobs = span_jobs(&western, Role::Date);
        let a = crate::read::run(&[Slot::NumA], page, dpi, img, &jobs, Digits::Western);
        let b = crate::read::run(&[Slot::IndicA], page, dpi, img, &jobs, Digits::Indic);
        for (i, doubt) in out.iter_mut().enumerate() {
            let (ra, rb) = (by_line(&western, &a.by_cell, i), by_line(&western, &b.by_cell, i));
            if western.iter().all(|s| s.0 != i) {
                continue;
            }
            let found = sure_tokens(&ra.iter().collect::<Vec<_>>());
            // v6 knows no Arabic-Indic digits: a line that lost those shows only in their reader.
            let found = if found.is_empty() { sure_tokens(&rb.iter().collect::<Vec<_>>()) } else { found };
            doubt.number |= found.iter().any(|t| !tokens[i].contains(t));
        }
    }
    out
}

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

/// Ink in `seg` that no character of the layer stands on: a word drawn as a picture or as
/// outlines, or glyphs the file gives no Unicode for, beside text the layer has.
fn ink_without_text(img: &GrayImage, chars: &[TextChar], seg: [u32; 4]) -> bool {
    let [_, sy, _, sh] = seg.map(|v| v as f32);
    let on_line: Vec<&TextChar> = chars.iter().filter(|c| !c.ch.is_whitespace() && c.bbox[1] < sy + sh && c.bbox[1] + c.bbox[3] > sy).collect();
    word_boxes(img, seg).iter().any(|b| {
        let [bx, _, bw, _] = b.map(|v| v as f32);
        !on_line.iter().any(|c| c.bbox[0] <= bx + bw && c.bbox[0] + c.bbox[2] >= bx)
    })
}

/// The digits of each number in `text`, whatever their script: "١٢٥٬٠٠٠" and "125,000" agree.
fn number_digits(text: &str) -> Vec<String> {
    number_tokens(text).iter().map(|t| t.chars().filter_map(numparse::digit_value).map(|(d, _)| char::from(b'0' + d)).collect()).collect()
}

/// Read one-line segments with the Text reader, cross-check their numbers and look for slips at
/// their edges: per segment, (text, confidence), the number guard's doubt and a confirmed slip.
/// `None` when the Text reader is missing or failed.
#[allow(clippy::type_complexity)]
fn ocr_lines(page: u32, dpi: u32, img: &GrayImage, segs: &[[u32; 4]]) -> Option<(Vec<(String, f32)>, Vec<LineDoubt>, Vec<Option<crate::spans::SpanFix>>)> {
    let jobs: Vec<CellJob> = segs.iter().enumerate().map(|(i, b)| CellJob { idx: i, bbox: *b, role: Role::Details }).collect();
    let r = read::run(&[Slot::Text], page, dpi, img, &jobs, Digits::Western);
    if !r.missing.is_empty() {
        return None;
    }
    let reads: Vec<Read> = (0..segs.len())
        .map(|i| r.by_cell.get(i).and_then(|v| v.first()).cloned().unwrap_or(Read { reader: String::new(), raw: String::new(), p_min: 0.0, alts: vec![] }))
        .collect();
    let doubts = guard_numbers(page, dpi, img, segs, &reads);
    // A slip at a line's edge is read again with that edge trimmed.
    let slips = {
        use rayon::prelude::*;
        segs.par_iter().zip(&reads).map(|(b, r)| crate::spans::reread(page, dpi, img, *b, r)).collect()
    };
    Some((reads.into_iter().map(|x| (x.raw, x.p_min)).collect(), doubts, slips))
}

/// Read the text outside `grids` on one page and build its blocks (without table blocks).
pub(crate) fn page_text_blocks(page: u32, dpi: u32, img: &GrayImage, chars: &[TextChar], grids: &[[u32; 4]]) -> PageText {
    let (lines, marks) = page_text(img, grids);
    let (w, h) = (img.width(), img.height());
    let mut out = PageText { blocks: vec![], words: vec![], fields: vec![], flags: vec![], any_text: false };
    let segs: Vec<[u32; 4]> = lines.iter().flat_map(|l| l.segments.iter().copied()).collect();
    let mut doubts = vec![LineDoubt::default(); segs.len()];
    let mut slips: Vec<Option<crate::spans::SpanFix>> = vec![None; segs.len()];
    // Read every segment: from the text layer when present, else with the Text reader. A line the
    // layer has no text for still shows ink (text drawn as a picture or as outlines, a pasted scan,
    // a logo): it is read like a scan, never dropped as if it were blank.
    let mut texts: Vec<(String, f32)> = segs.iter().map(|b| if chars.is_empty() { (String::new(), 0.0) } else { (cell_text(chars, *b), 1.0) }).collect();
    let ocr: Vec<bool> = texts.iter().map(|t| t.0.trim().is_empty()).collect();
    // A line the layer has text for, with ink beside it that no character stands on, is read too:
    // a number found only in the ink puts the line in doubt. The layer's text stays.
    let partial: Vec<usize> = if chars.is_empty() { vec![] } else { (0..segs.len()).filter(|&i| !ocr[i] && ink_without_text(img, chars, segs[i])).collect() };
    if !partial.is_empty() {
        let jobs: Vec<CellJob> = partial.iter().enumerate().map(|(k, &i)| CellJob { idx: k, bbox: segs[i], role: Role::Details }).collect();
        let r = read::run(&[Slot::Text], page, dpi, img, &jobs, Digits::Western);
        for (k, &i) in partial.iter().enumerate() {
            let have = number_digits(&texts[i].0);
            // No reader to look at the ink: the line cannot be said to be whole.
            doubts[i].number = !r.missing.is_empty()
                || r.by_cell.get(k).and_then(|v| v.first()).is_some_and(|x| number_digits(&x.raw).iter().any(|d| !d.is_empty() && !have.contains(d)));
        }
    }
    let todo: Vec<usize> = (0..segs.len()).filter(|&i| ocr[i]).collect();
    let sub: Vec<[u32; 4]> = todo.iter().map(|&i| segs[i]).collect();
    match (!todo.is_empty()).then(|| ocr_lines(page, dpi, img, &sub)).flatten() {
        Some((t, d, s)) => {
            for (k, &i) in todo.iter().enumerate() {
                texts[i] = t[k].clone();
                doubts[i] = d[k];
                slips[i] = s[k].clone();
            }
        }
        // No reader for them, or it failed: each line stays an open question, never a blank.
        None => {
            for &i in &todo {
                let crop = CropRef { page, bbox: segs[i], sha256: None };
                out.flags.push(Flag::new("pipeline", "pipe_text_unread").arg("page", page + 1).crop(Some(&crop)).warn());
            }
        }
    }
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
            let doubt = doubts.get(si).copied().unwrap_or_default();
            si += 1;
            let crop = CropRef { page, bbox: *seg, sha256: None };
            if doubt.number {
                out.flags.push(Flag::new("pipeline", "pipe_text_number").arg("raw", &text).crop(Some(&crop)).warn());
            }
            if doubt.order {
                out.flags.push(Flag::new("pipeline", "pipe_text_number_order").arg("raw", &text).crop(Some(&crop)).warn());
            }
            if text.trim().is_empty() {
                continue;
            }
            out.any_text = true;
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
            } else if ocr.get(si - 1).copied().unwrap_or(false) && p < crate::assemble::TAU_TEXT && !doubt.confirmed {
                out.flags.push(Flag::new("pipeline", "pipe_text_unclear").arg("raw", &text).crop(Some(&crop)).warn());
            }
            if let Some(f) = slips.get(si - 1).and_then(Option::as_ref) {
                out.flags.push(f.line_flag(page, &text, out.words.len(), &crop));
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
    fn number_order_is_open_only_for_groups_in_an_arabic_line() {
        assert!(number_order_open("الهاتف 0770 123 4567 الرسمي"));
        assert!(number_order_open("الهاتف 0770-123-4567 الرسمي"));
        assert!(!number_order_open("من 12/03/2025 إلى 15/03/2025"));
        assert!(!number_order_open("اشتراك Microsoft 365 بمبلغ 1,000"));
        assert!(!number_order_open("الفاتورة INV-117 صدرت"));
        assert!(!number_order_open("Call 0770 123 4567 today"));
    }

    #[test]
    fn digits_glued_to_letters_are_in_doubt() {
        assert!(digit_glued_to_letters("١شتراك Microsoft"));
        assert!(digit_glued_to_letters("٥٠ر ١٣٬٧٨١ دينار"));
        assert!(!digit_glued_to_letters("العدد 4567/ق"));
        assert!(!digit_glued_to_letters("بمبلغ 125,000 دينار"));
    }

    #[test]
    fn long_arabic_indic_runs_are_in_doubt() {
        assert!(indic_run_too_long("مدة العقد ١٥٠١٢٠٢٣"));
        assert!(!indic_run_too_long("١٥/٠١/٢٠٢٣ ٨٧٠٬٦٤٨"));
        assert!(!indic_run_too_long("07701234567"));
    }

    #[test]
    fn numbers_compare_whatever_the_order() {
        let t = |s: &str| number_tokens(s);
        assert!(same_numbers(&t("A 12 B 34"), &t("34 12")));
        assert!(!same_numbers(&t("A 12 B 34"), &t("34")));
        assert!(!same_numbers(&t("125,000"), &t("125.000")));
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
