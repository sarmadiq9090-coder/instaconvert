//! Method 3, "the page teaches itself": cells that both readers agreed on, with a valid
//! strict format, become glyph templates for this page only. A flagged cell is then read
//! again with them as a third opinion. The result can only become a suggestion or support
//! an existing agreement; it is never applied to a value. High-accuracy mode also reads the
//! agreed cells with them, each without its own glyphs (`read_alone`).

use std::ops::Range;

use model::Read;
use ocr_common::Crop;

use crate::VOC;
use crate::glyphs::{Templates, read_with, read_without};

pub const TAG: &str = "page-templates@v1";
/// Fewer accepted cells than this: no templates (too little to learn from).
pub const MIN_CELLS: usize = 8;

/// Printed digit/separator → Western label (both scripts).
pub fn to_label(c: char) -> Option<char> {
    match c {
        '0'..='9' | ',' | '.' | '/' | '-' => Some(c),
        '\u{0660}'..='\u{0669}' => char::from_u32('0' as u32 + (c as u32 - 0x0660)),
        '\u{066C}' => Some(','),
        '\u{066B}' => Some('.'),
        _ => None,
    }
}

/// Templates from accepted cells: `(crop, printed text)`. `None` when too few cells match.
pub fn page_templates<'a>(cells: impl IntoIterator<Item = (&'a Crop, &'a str)>) -> Option<Templates> {
    taught_templates(cells).map(|(t, _)| t)
}

/// [`page_templates`], and for each input cell the template rows it taught (empty if none).
pub fn taught_templates<'a>(cells: impl IntoIterator<Item = (&'a Crop, &'a str)>) -> Option<(Templates, Vec<Range<usize>>)> {
    let mut t = Templates::default();
    let mut n = 0;
    let mut taught = Vec::new();
    for (c, raw) in cells {
        let before = t.len();
        let label: Option<String> = raw.chars().filter(|c| !c.is_whitespace()).map(to_label).collect();
        if let Some(l) = label
            && !l.is_empty()
            && t.add_crop(c, &l)
        {
            n += 1;
        }
        taught.push(before..t.len());
    }
    (n >= MIN_CELLS).then_some((t, taught))
}

/// Whether `t` has seen every character of `raw` (in Western form), so a read with `t` could
/// have produced it at all.
pub fn can_read(t: &Templates, raw: &str) -> bool {
    raw.chars().all(|ch| VOC.iter().position(|v| *v == ch).is_some_and(|i| t.y.contains(&(i as u8))))
}

/// The third opinion on one crop, in the page's script.
pub fn third_read(t: &Templates, c: &Crop, indic: bool) -> Read {
    read_with(t, c, TAG, indic)
}

/// Whether `t` without the rows in `skip` has seen every character of `raw` (in Western form).
pub fn can_read_without(t: &Templates, raw: &str, skip: Range<usize>) -> bool {
    let seen = |i: usize| t.y.iter().enumerate().any(|(row, y)| !skip.contains(&row) && usize::from(*y) == i);
    raw.chars().all(|ch| VOC.iter().position(|v| *v == ch).is_some_and(seen))
}

/// The third opinion on a cell that may have taught `t`, without its own glyphs (`skip`, from
/// [`taught_templates`]): a cell asked about itself would only ever repeat its own label.
pub fn read_alone(t: &Templates, c: &Crop, indic: bool, skip: Range<usize>) -> Read {
    read_without(t, c, TAG, indic, skip)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_template_set_can_only_read_what_it_has_seen() {
        let mut t = Templates::default();
        for ch in ['1', '3', ','] {
            t.push([0.0; crate::glyphs::D], VOC.iter().position(|v| *v == ch).unwrap() as u8);
        }
        assert!(can_read(&t, "1,331"));
        assert!(!can_read(&t, "1,231"), "no template for 2");
        assert!(!can_read(&t, "x"));
    }

    /// One blob `w` wide on a white crop: a one-glyph cell.
    fn blob(w: u32) -> Crop {
        let (cw, ch) = (60u32, 50u32);
        let mut px = vec![255u8; (cw * ch) as usize];
        for y in 10..40 {
            for x in 10..10 + w {
                px[(y * cw + x) as usize] = 0;
            }
        }
        Crop { w: cw, h: ch, px }
    }

    #[test]
    fn a_cell_does_not_vote_on_its_own_glyphs() {
        let (thin, wide) = (blob(5), blob(30));
        // A wide block taught under the label 1; the other wide blocks are labelled 2.
        let cells: Vec<(&Crop, &str)> = (0..9).map(|_| (&thin, "1")).chain((0..5).map(|_| (&wide, "2"))).chain([(&wide, "1")]).collect();
        let (t, taught) = taught_templates(cells).unwrap();
        let own = taught[14].clone();
        assert_eq!(own.len(), 1);
        assert_eq!(read_alone(&t, &wide, false, own.clone()).raw, "2", "the other wide glyphs answer");
        assert!(can_read_without(&t, "12", own));
        assert!(!can_read_without(&t, "1", 0..t.len()), "nothing left to read with");
        assert_eq!(read_alone(&t, &wide, false, 0..t.len()).raw, "", "no templates, no read");
    }
}
