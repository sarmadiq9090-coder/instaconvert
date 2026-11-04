//! Port of tafket src/normalize.ts (docs/SPEC.md §1). String-only, no floats.
//! Kept byte-for-byte compatible with tafket: the shared vectors live in tests/normalize-vectors.json.
#[derive(Debug, PartialEq, Eq)]
pub enum NormError {
    Empty,
    InvalidFormat,
    Negative,
    TooLarge,
}
impl NormError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Empty => "EMPTY",
            Self::InvalidFormat => "INVALID_FORMAT",
            Self::Negative => "NEGATIVE",
            Self::TooLarge => "TOO_LARGE",
        }
    }
}
#[derive(Debug, PartialEq, Eq)]
pub struct Normalized {
    pub integer: String,
    pub fraction: String,
}
impl Normalized {
    pub fn cleaned(&self) -> String {
        if self.fraction.is_empty() { self.integer.clone() } else { format!("{}.{}", self.integer, self.fraction) }
    }
}
pub const MAX_INTEGER_DIGITS: usize = 15;
// exactly the TS SPACES set — NOT char::is_whitespace
const SPACES: [char; 7] = [' ', '\u{00A0}', '\u{2009}', '\u{202F}', '\t', '\r', '\n'];

pub fn normalize_number(input: &str) -> Result<Normalized, NormError> {
    let mut s = String::with_capacity(input.len());
    for c in input.chars() {
        if SPACES.contains(&c) {
            continue;
        }
        let c = match c {
            '\u{0660}'..='\u{0669}' => char::from(b'0' + (c as u32 - 0x0660) as u8),
            '\u{06F0}'..='\u{06F9}' => char::from(b'0' + (c as u32 - 0x06F0) as u8),
            ',' | '\u{066C}' => continue,
            '\u{066B}' => '.',
            c => c,
        };
        s.push(c);
    }
    if input.chars().all(|c| SPACES.contains(&c)) {
        return Err(NormError::Empty);
    }
    if s.starts_with('-') || s.starts_with('\u{2212}') {
        return Err(NormError::Negative);
    }
    let s = s.strip_prefix('+').unwrap_or(&s);
    let (int, frac) = match s.split_once('.') {
        Some((a, b)) => (a, b),
        None => (s, ""),
    };
    let valid = int.bytes().all(|b| b.is_ascii_digit())
        && frac.bytes().all(|b| b.is_ascii_digit())
        && (!int.is_empty() || !frac.is_empty())
        && !(int.is_empty() && !s.contains('.'))
        && !(int.is_empty() && frac.is_empty());
    if !valid || s.is_empty() {
        return Err(NormError::InvalidFormat);
    }
    let integer = {
        let t = int.trim_start_matches('0');
        if t.is_empty() { "0".to_string() } else { t.to_string() }
    };
    let fraction = frac.trim_end_matches('0').to_string();
    if integer.len() > MAX_INTEGER_DIGITS {
        return Err(NormError::TooLarge);
    }
    Ok(Normalized { integer, fraction })
}
