//! Logical text from positioned text-layer characters (visual order in, logical out).

use model::TextChar;
use unicode_normalization::UnicodeNormalization;

fn is_rtl_char(c: char) -> bool {
    matches!(c, '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}')
        && !matches!(c, '\u{0660}'..='\u{0669}' | '\u{06F0}'..='\u{06F9}' | '\u{066B}' | '\u{066C}')
}

/// Characters whose centre lies inside `bbox`, as one logical string. Lines are
/// joined by a space. Within a line: words are split on gaps, Arabic words read
/// right-to-left, numbers and Latin left-to-right, and word order follows the
/// line's direction: RTL when it has any Arabic letter (simplified UBA).
pub fn cell_text(chars: &[TextChar], bbox: [u32; 4]) -> String {
    let [x, y, w, h] = bbox.map(|v| v as f32);
    let mut inside: Vec<&TextChar> = chars
        .iter()
        .filter(|c| {
            let cx = c.bbox[0] + c.bbox[2] / 2.0;
            let cy = c.bbox[1] + c.bbox[3] / 2.0;
            cx >= x && cx <= x + w && cy >= y && cy <= y + h && !c.ch.is_control()
        })
        .collect();
    if inside.is_empty() {
        return String::new();
    }
    // Lines: cluster by vertical centre.
    inside.sort_by(|a, b| (a.bbox[1] + a.bbox[3] / 2.0).total_cmp(&(b.bbox[1] + b.bbox[3] / 2.0)));
    let mut lines: Vec<Vec<&TextChar>> = Vec::new();
    for c in inside {
        let cy = c.bbox[1] + c.bbox[3] / 2.0;
        match lines.last_mut() {
            Some(l) if (cy - (l[0].bbox[1] + l[0].bbox[3] / 2.0)).abs() < l[0].bbox[3].max(c.bbox[3]) * 0.5 => l.push(c),
            _ => lines.push(vec![c]),
        }
    }
    let out: Vec<String> = lines.into_iter().map(line_text).filter(|s| !s.is_empty()).collect();
    out.join(" ").nfkc().collect::<String>().trim().to_string()
}

fn line_text(mut l: Vec<&TextChar>) -> String {
    l.sort_by(|a, b| a.bbox[0].total_cmp(&b.bbox[0]));
    let hgt = l.iter().map(|c| c.bbox[3]).fold(0.0f32, f32::max).max(1.0);
    // Words by horizontal gaps (explicit spaces also split).
    let mut words: Vec<Vec<char>> = Vec::new();
    let mut last_end: Option<f32> = None;
    for c in &l {
        if c.ch == ' ' {
            words.push(Vec::new());
            last_end = None;
            continue;
        }
        let gap = last_end.is_some_and(|e| c.bbox[0] - e > hgt * 0.25);
        if gap || words.is_empty() {
            words.push(Vec::new());
        }
        words.last_mut().unwrap().push(c.ch);
        last_end = Some(c.bbox[0] + c.bbox[2]);
    }
    words.retain(|w| !w.is_empty());
    // Each word: chars are in visual (left→right) order. Arabic words are reversed into logical order.
    let rtl_word = |w: &Vec<char>| w.iter().any(|c| is_rtl_char(*c));
    // Any Arabic letter makes it an RTL paragraph (the cells of an Arabic statement);
    // both orders then display identically in an RTL cell.
    let line_rtl = l.iter().any(|c| is_rtl_char(c.ch));
    let mut ws: Vec<(bool, String)> = words
        .iter()
        .map(|w| {
            let r = rtl_word(w);
            let s: String = if r { w.iter().rev().collect() } else { w.iter().collect() };
            (r, s)
        })
        .collect();
    if line_rtl {
        ws.reverse(); // visual left→right becomes logical right→left …
        // … but runs of LTR words keep their left→right order.
        let mut i = 0;
        while i < ws.len() {
            if ws[i].0 {
                i += 1;
                continue;
            }
            let j = (i..ws.len()).find(|&k| ws[k].0).unwrap_or(ws.len());
            ws[i..j].reverse();
            i = j;
        }
    } else {
        let mut i = 0;
        while i < ws.len() {
            if !ws[i].0 {
                i += 1;
                continue;
            }
            let j = (i..ws.len()).find(|&k| !ws[k].0).unwrap_or(ws.len());
            ws[i..j].reverse();
            i = j;
        }
    }
    ws.into_iter().map(|w| w.1).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lay out `visual` (left→right glyph order) at 10 px per char.
    fn chars(visual: &str) -> Vec<TextChar> {
        visual.chars().enumerate().map(|(i, ch)| TextChar { ch, bbox: [10.0 * i as f32, 0.0, 9.0, 12.0] }).collect()
    }

    #[test]
    fn visual_to_logical() {
        // Visual order of the logical "إيداع 589,000" in an RTL line: "589,000 عاديإ".
        assert_eq!(cell_text(&chars("589,000 عاديإ"), [0, 0, 1000, 20]), "إيداع 589,000");
        assert_eq!(cell_text(&chars("1,234.50"), [0, 0, 1000, 20]), "1,234.50");
        // Mixed: logical "اشتراك Microsoft 365" displays as "Microsoft 365 كارتشا".
        assert_eq!(cell_text(&chars("Microsoft 365 كارتشا"), [0, 0, 1000, 20]), "اشتراك Microsoft 365");
        assert_eq!(cell_text(&chars("Transfer to ءامس"), [0, 0, 1000, 20]), "سماء Transfer to");
    }

    #[test]
    fn presentation_forms_are_normalised() {
        // U+FEE1 U+FEE3 (meem forms) → م م after NFKC.
        let s = cell_text(&chars("\u{FEE1}"), [0, 0, 100, 20]);
        assert_eq!(s, "م");
    }
}
