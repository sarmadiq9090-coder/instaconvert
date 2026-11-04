//! Hand-written OOXML helpers. Rules found by the prototypes (dev/exporters-ui.md):
//! - paragraph direction = first strong character (like `dir=auto`);
//! - only Arabic runs get `w:rtl` (whole-paragraph rtl flipped "-125000" to "125000-");
//! - never emit fields or external relationships; strip XML-1.0-illegal characters.

use std::io::{Cursor, Write};

pub fn is_arabic(c: char) -> bool {
    matches!(c, '\u{0600}'..='\u{06FF}' | '\u{0750}'..='\u{077F}' | '\u{08A0}'..='\u{08FF}' | '\u{FB50}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}')
        && !matches!(c, '\u{0660}'..='\u{0669}' | '\u{06F0}'..='\u{06F9}' | '\u{066B}' | '\u{066C}')
}

/// Is the first strong character right-to-left?
pub fn first_strong_rtl(s: &str) -> Option<bool> {
    s.chars().find_map(|c| {
        if is_arabic(c) {
            Some(true)
        } else if c.is_alphabetic() {
            Some(false)
        } else {
            None
        }
    })
}

/// XML text escaping that also drops characters XML 1.0 forbids.
pub fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            '\t' | '\n' | '\r' => o.push(c),
            c if (c as u32) < 0x20 || matches!(c, '\u{FFFE}' | '\u{FFFF}') => {}
            c => o.push(c),
        }
    }
    o
}

/// Split text into (is_arabic, text) runs. Neutral characters join the current run.
pub fn runs(s: &str) -> Vec<(bool, String)> {
    let base = first_strong_rtl(s).unwrap_or(false);
    let mut out: Vec<(bool, String)> = Vec::new();
    for c in s.chars() {
        let k = if is_arabic(c) {
            Some(true)
        } else if c.is_alphanumeric() {
            Some(false)
        } else {
            None
        };
        match (k, out.last_mut()) {
            (Some(k), Some(last)) if last.0 != k => out.push((k, c.to_string())),
            (_, Some(last)) => last.1.push(c),
            (k, None) => out.push((k.unwrap_or(base), c.to_string())),
        }
    }
    out
}

/// A zip package built in memory, then copied to any writer.
pub struct Package {
    zip: zip::ZipWriter<Cursor<Vec<u8>>>,
}

impl Default for Package {
    fn default() -> Self {
        Self::new()
    }
}

impl Package {
    pub fn new() -> Self {
        Self { zip: zip::ZipWriter::new(Cursor::new(Vec::new())) }
    }

    pub fn add(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        self.zip.start_file(name, o).map_err(|e| e.to_string())?;
        self.zip.write_all(bytes).map_err(|e| e.to_string())
    }

    pub fn finish_into(self, out: &mut dyn Write) -> Result<(), String> {
        let c = self.zip.finish().map_err(|e| e.to_string())?;
        out.write_all(&c.into_inner()).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bidi_runs() {
        assert_eq!(first_strong_rtl("123 إيداع"), Some(true));
        assert_eq!(first_strong_rtl("Transfer to شركة"), Some(false));
        assert_eq!(first_strong_rtl("٥٨٩"), None, "digits are not strong");
        let r = runs("Transfer to شركة النور");
        assert_eq!(r, vec![(false, "Transfer to ".into()), (true, "شركة النور".into())]);
    }

    #[test]
    fn escaping() {
        assert_eq!(esc("a<b&\u{1}c\"'"), "a&lt;b&amp;c&quot;&apos;");
    }
}
