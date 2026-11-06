//! A text-layer page is never read from its pixels, so writing its layer does not cover (a line or
//! a number drawn as a picture) would be lost. That ink alone goes to the line readers: the layer
//! stays the authority wherever it has a character, and a page the layer covers loads no reader.
//!
//! A line whose read shows a digit keeps it visible and always carries a flag of its own. Ink that
//! gives nothing usable (a logo, a signature) is counted, not flagged line by line: one open flag
//! per page.

use image::GrayImage;
use layout::word_boxes;
use model::{Read, TextChar};
use ocr_common::is_digit;

use crate::blocks::{LineDoubt, NUMBER_MIN_P, guard_numbers, has_arabic, number_order_open, read_lines, visual_order};
use crate::text::cell_text;

/// Letters read from ink with less confidence than this are not a reading: on a line of their own
/// they count as nothing usable. Next to layer text the bar is `TAU_TEXT`, so that noise beside a
/// word never enters a line the layer read well.
const USABLE_MIN_P: f32 = NUMBER_MIN_P;

/// Totals for one page: counts and confidence only, never text.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct InkStats {
    /// Lines with ink the layer does not cover.
    pub uncovered: u32,
    /// Of those, lines where a reader sees a digit in that ink.
    pub with_digit: u32,
    /// Lines where only letters were read from it.
    pub letters: u32,
    /// Of `letters`, lines flagged as unclear.
    pub unclear: u32,
    /// Lines where it gave nothing usable.
    pub unusable: u32,
    /// Sum and number of the line readers' confidences on that ink, for a mean.
    pub p_sum: f32,
    pub reads: u32,
}

impl InkStats {
    pub fn add(&mut self, o: &InkStats) {
        self.uncovered += o.uncovered;
        self.with_digit += o.with_digit;
        self.letters += o.letters;
        self.unclear += o.unclear;
        self.unusable += o.unusable;
        self.p_sum += o.p_sum;
        self.reads += o.reads;
    }
}

/// Ink to read: its tight box, and the box given to the readers.
struct Hole {
    tight: [u32; 4],
    read: [u32; 4],
}

/// What a text-layer page's segments hold once the holes in its layer are filled.
pub(crate) struct LayerText {
    /// Per segment: its text and the confidence to judge it by.
    pub texts: Vec<(String, f32)>,
    pub doubts: Vec<LineDoubt>,
    /// Ink that gave nothing usable.
    pub unread: Vec<[u32; 4]>,
    pub stats: InkStats,
}

/// Runs of ink words in `seg` that no character of the layer lies on.
fn holes_in(img: &GrayImage, chars: &[TextChar], seg: [u32; 4], layer: &str) -> Vec<Hole> {
    let on = |w: &[u32; 4], c: &TextChar| {
        let [x, y, cw, ch] = c.bbox;
        let [wx, wy, ww, wh] = w.map(|v| v as f32);
        !c.ch.is_whitespace() && !c.ch.is_control() && x < wx + ww && wx < x + cw && y < wy + wh && wy < y + ch
    };
    if layer.is_empty() {
        return vec![Hole { tight: seg, read: seg }];
    }
    let mut runs: Vec<[u32; 4]> = Vec::new();
    let mut open = false;
    for w in word_boxes(img, seg) {
        if chars.iter().any(|c| on(&w, c)) {
            open = false;
        } else if let (true, Some(r)) = (open, runs.last_mut()) {
            r[2] = w[0] + w[2] - r[0];
        } else {
            runs.push(w);
            open = true;
        }
    }
    let read = |t: [u32; 4]| {
        // Word gaps are wider than this, so the box does not reach the neighbouring word.
        let x0 = t[0].saturating_sub(3).max(seg[0]);
        let x1 = (t[0] + t[2] + 3).min(seg[0] + seg[2]);
        [x0, seg[1], x1 - x0, seg[3]]
    };
    runs.into_iter().map(|t| Hole { tight: t, read: read(t) }).collect()
}

/// `text` as characters over `b`, in visual order, with a space at each end so that it stays
/// separate words from the layer's. `y` and `h` are those of the line's layer characters.
fn place_in_layer(out: &mut Vec<TextChar>, b: [u32; 4], text: &str, y: f32, h: f32) {
    let words: Vec<&str> = text.split_whitespace().collect();
    let visual: Vec<String> =
        visual_order(&words).into_iter().map(|i| if has_arabic(words[i]) { words[i].chars().rev().collect() } else { words[i].to_string() }).collect();
    let visual: Vec<char> = visual.join(" ").chars().collect();
    let (x0, w) = (b[0] as f32, b[2] as f32);
    let cw = w / visual.len().max(1) as f32;
    out.push(TextChar { ch: ' ', bbox: [x0 - 0.05, y, 0.0, h] });
    for (i, ch) in visual.into_iter().enumerate() {
        out.push(TextChar { ch, bbox: [x0 + i as f32 * cw, y, cw * 0.95, h] });
    }
    out.push(TextChar { ch: ' ', bbox: [x0 + w - 0.05, y, 0.0, h] });
}

/// A line's layer text with what was read from its holes, by position, through the same ordering
/// as the layer's own text. `None` when the two cannot be ordered: Arabic read beside a layer text
/// with none says nothing about the line's direction.
fn merged(chars: &[TextChar], seg: [u32; 4], layer: &str, gaps: &[([u32; 4], String)]) -> Option<String> {
    if !has_arabic(layer) && gaps.iter().any(|g| has_arabic(&g.1)) {
        return None;
    }
    let [sx, sy, sw, sh] = seg.map(|v| v as f32);
    let centre_in = |c: &&TextChar| {
        let (cx, cy) = (c.bbox[0] + c.bbox[2] / 2.0, c.bbox[1] + c.bbox[3] / 2.0);
        cx >= sx && cx <= sx + sw && cy >= sy && cy <= sy + sh
    };
    let mut all: Vec<TextChar> = chars.iter().filter(centre_in).cloned().collect();
    let first = all.iter().find(|c| !c.ch.is_whitespace())?;
    let (y, h) = (first.bbox[1], first.bbox[3]);
    for (b, text) in gaps {
        place_in_layer(&mut all, *b, text, y, h);
    }
    Some(cell_text(&all, seg))
}

/// Read each of `segs` from the layer, and the ink it does not cover with the line readers.
pub(crate) fn layer_text(page: u32, dpi: u32, img: &GrayImage, chars: &[TextChar], segs: &[[u32; 4]]) -> LayerText {
    let layer: Vec<String> = segs.iter().map(|b| cell_text(chars, *b)).collect();
    let holes: Vec<Vec<Hole>> = segs.iter().zip(&layer).map(|(s, l)| holes_in(img, chars, *s, l)).collect();
    let boxes: Vec<[u32; 4]> = holes.iter().flatten().map(|h| h.read).collect();
    let mut out = LayerText { texts: Vec::new(), doubts: Vec::new(), unread: Vec::new(), stats: InkStats::default() };
    // A page the layer covers stops here: no reader is loaded for it.
    let (reads, doubts): (Vec<Read>, Vec<LineDoubt>) = if boxes.is_empty() {
        (vec![], vec![])
    } else {
        let reads = read_lines(page, dpi, img, &boxes);
        let doubts = guard_numbers(page, dpi, img, &boxes, &reads);
        (reads, doubts)
    };
    let mut next = reads.iter().zip(&doubts);
    for ((seg, layer), holes) in segs.iter().zip(layer).zip(&holes) {
        let alone = layer.is_empty();
        if holes.is_empty() {
            out.texts.push((layer, 1.0));
            out.doubts.push(LineDoubt::default());
            continue;
        }
        out.stats.uncovered += 1;
        let mut gaps: Vec<([u32; 4], String)> = Vec::new();
        let mut doubt = LineDoubt::default();
        let (mut p, mut digit) = (1.0f32, false);
        for hole in holes {
            let Some((r, d)) = next.next() else { break };
            let raw = r.raw.trim();
            if !raw.is_empty() {
                out.stats.p_sum += r.p_min;
                out.stats.reads += 1;
            }
            // Nothing from the line reader, but a second reader sees a number: that is what shows.
            let shown = if raw.is_empty() { d.seen.as_deref().unwrap_or("") } else { raw };
            let sees_number = d.number || shown.chars().any(is_digit);
            let bar = if alone { USABLE_MIN_P } else { crate::assemble::TAU_TEXT };
            if shown.is_empty() || (!sees_number && r.p_min < bar) {
                out.unread.push(hole.read);
                continue;
            }
            digit |= sees_number;
            p = p.min(r.p_min);
            doubt.number |= d.number;
            doubt.confirmed |= d.confirmed;
            gaps.push((hole.tight, shown.to_string()));
        }
        let text = match gaps.as_slice() {
            [] => layer,
            [(_, only)] if alone => only.clone(),
            _ => match merged(chars, *seg, &layer, &gaps) {
                Some(m) => m,
                None => {
                    // Kept apart, and said so.
                    doubt.from_ink = true;
                    std::iter::once(layer).chain(gaps.iter().map(|g| g.1.clone())).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n")
                }
            },
        };
        doubt.order = number_order_open(&text);
        doubt.from_ink |= digit;
        // A number flag says more than an unclear flag on the same line.
        let judged = if digit { 1.0 } else { p };
        match (gaps.is_empty(), digit) {
            (true, _) => out.stats.unusable += 1,
            (false, true) => out.stats.with_digit += 1,
            (false, false) => {
                out.stats.letters += 1;
                out.stats.unclear += u32::from(judged < crate::assemble::TAU_TEXT && !doubt.confirmed);
            }
        }
        out.texts.push((text, judged));
        out.doubts.push(doubt);
    }
    out
}
