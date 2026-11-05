//! Method 3, "the page teaches itself": cells that both readers agreed on, with a valid
//! strict format, become glyph templates for this page only. A flagged cell is then read
//! again with them as a third opinion. The result can only become a suggestion or support
//! an existing agreement; it is never applied to a value.

use model::Read;
use ocr_common::Crop;

use crate::glyphs::{Templates, read_with};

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
    let mut t = Templates::default();
    let mut n = 0;
    for (c, raw) in cells {
        let label: Option<String> = raw.chars().filter(|c| !c.is_whitespace()).map(to_label).collect();
        if let Some(l) = label
            && !l.is_empty()
            && t.add_crop(c, &l)
        {
            n += 1;
        }
    }
    (n >= MIN_CELLS).then_some(t)
}

/// The third opinion on one crop, in the page's script.
pub fn third_read(t: &Templates, c: &Crop, indic: bool) -> Read {
    read_with(t, c, TAG, indic)
}
