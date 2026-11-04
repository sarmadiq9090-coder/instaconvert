//! Digit scripts and bidi control characters.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DigitScript {
    Western,
    /// U+0660..U+0669 (Arabic-Indic, used in Iraq and the Gulf).
    ArabicIndic,
    /// U+06F0..U+06F9 (Extended Arabic-Indic, Persian/Urdu).
    Extended,
}

pub fn digit_value(c: char) -> Option<(u8, DigitScript)> {
    match c {
        '0'..='9' => Some((c as u8 - b'0', DigitScript::Western)),
        '\u{0660}'..='\u{0669}' => Some(((c as u32 - 0x0660) as u8, DigitScript::ArabicIndic)),
        '\u{06F0}'..='\u{06F9}' => Some(((c as u32 - 0x06F0) as u8, DigitScript::Extended)),
        _ => None,
    }
}

/// The digit script of a token, or `None` if it has no digits; `Some(Err(()))` when mixed.
pub fn script_of(s: &str) -> Option<Result<DigitScript, ()>> {
    let mut seen: Option<DigitScript> = None;
    for c in s.chars() {
        if let Some((_, sc)) = digit_value(c) {
            match seen {
                None => seen = Some(sc),
                Some(x) if x != sc => return Some(Err(())),
                _ => {}
            }
        }
    }
    seen.map(Ok)
}

/// LRM, RLM, ALM, embeddings/overrides and isolates.
pub fn is_bidi_mark(c: char) -> bool {
    matches!(c, '\u{200E}' | '\u{200F}' | '\u{061C}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

pub fn has_bidi_marks(s: &str) -> bool {
    s.chars().any(is_bidi_mark)
}
