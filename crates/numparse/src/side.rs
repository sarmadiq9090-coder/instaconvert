//! Debit/credit markers printed beside an amount: `Dr`/`Cr`/`Debit`/`Credit`, «مدين»/«دائن»,
//! and the single letters `D`/`C`, «م»/«د». A marker says which side the amount is on; what
//! that means for the value depends on the column ([`Sides`]):
//!
//! - a debit or a credit column holds positive amounts: its own marker changes nothing, the
//!   other side's marker is a question ([`Issue::WrongSide`]), never a silent negation;
//! - a balance or a single signed amount column follows the model's balance rule
//!   (balance = previous + credit − debit): `Cr` is positive, `Dr` is negative;
//! - any other column (or no column known): the marker has no meaning there and is flagged
//!   ([`Issue::SideUnknown`]); the value is read the signed way, as it always was.
//!
//! A single letter is accepted only when the column confirms its family (see
//! [`ColumnMarks`]); otherwise it is flagged ([`Issue::UnconfirmedLetter`]).

use model::Role;

#[cfg(doc)]
use crate::amount::Issue;
use crate::amount::{Amount, CurrencyRules, parse_amount_in};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Debit,
    Credit,
}

/// The script a marker is written in: a single letter is confirmed only by its own family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MarkFamily {
    /// Dr, Cr, Debit, Credit, D, C.
    Latin,
    /// مدين, دائن, م, د.
    Arabic,
}

/// A marker found beside an amount.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SideMark {
    pub side: Side,
    pub family: MarkFamily,
    /// `D`, `C`, «م», «د»: needs the column's confirmation.
    pub letter: bool,
}

/// How a column reads side markers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sides {
    /// The column's role; `None` when the caller does not know it.
    pub role: Option<Role>,
    /// Single-letter markers are confirmed for this cell (header or other cells use the family).
    pub letters: bool,
}

impl Sides {
    /// No column known: a marker is flagged, the value is read the signed way (Dr negative).
    pub const UNKNOWN: Sides = Sides { role: None, letters: false };

    pub fn column(role: Role, letters: bool) -> Self {
        Self { role: Some(role), letters }
    }
}

/// (text, side, family, letter, case-insensitive). Longest first within each family.
const TOKENS: &[(&str, Side, MarkFamily, bool, bool)] = &[
    ("credit", Side::Credit, MarkFamily::Latin, false, true),
    ("debit", Side::Debit, MarkFamily::Latin, false, true),
    ("cr.", Side::Credit, MarkFamily::Latin, false, true),
    ("dr.", Side::Debit, MarkFamily::Latin, false, true),
    ("cr", Side::Credit, MarkFamily::Latin, false, true),
    ("dr", Side::Debit, MarkFamily::Latin, false, true),
    ("مدين", Side::Debit, MarkFamily::Arabic, false, false),
    ("دائن", Side::Credit, MarkFamily::Arabic, false, false),
    // Single letters: upper case only ("c" or "d" beside digits is more likely a misread).
    ("C", Side::Credit, MarkFamily::Latin, true, false),
    ("D", Side::Debit, MarkFamily::Latin, true, false),
    ("م", Side::Debit, MarkFamily::Arabic, true, false),
    ("د", Side::Credit, MarkFamily::Arabic, true, false),
];

fn eq(a: &str, tok: &str, ci: bool) -> bool {
    if ci { a.eq_ignore_ascii_case(tok) } else { a == tok }
}

/// Strip one marker from the end (else the start) of `s` (already without spaces or bidi marks).
pub(crate) fn strip_mark(s: &str) -> Option<(String, SideMark)> {
    for &(tok, side, family, letter, ci) in TOKENS {
        let mark = SideMark { side, family, letter };
        if s.len() > tok.len() {
            let cut = s.len() - tok.len();
            if s.is_char_boundary(cut) && eq(&s[cut..], tok, ci) {
                return Some((s[..cut].to_string(), mark));
            }
            if s.is_char_boundary(tok.len()) && eq(&s[..tok.len()], tok, ci) {
                return Some((s[tok.len()..].to_string(), mark));
            }
        }
    }
    None
}

/// The counterpart of a printed marker (`Dr` → `Cr`, `DEBIT` → `CREDIT`, «مدين» → «دائن»),
/// keeping its case. `None` if `tok` is no marker.
pub(crate) fn counterpart(tok: &str) -> Option<String> {
    let lower = tok.to_ascii_lowercase();
    let other = match lower.as_str() {
        "dr" => "cr",
        "cr" => "dr",
        "dr." => "cr.",
        "cr." => "dr.",
        "debit" => "credit",
        "credit" => "debit",
        "مدين" => return Some("دائن".into()),
        "دائن" => return Some("مدين".into()),
        "م" => return Some("د".into()),
        "د" => return Some("م".into()),
        "c" if tok == "C" => return Some("D".into()),
        "d" if tok == "D" => return Some("C".into()),
        _ => return None,
    };
    // Same case pattern as printed: "Dr" → "Cr", "DR" → "CR", "dr" → "cr", "Debit" → "Credit".
    let first_upper = tok.chars().next().is_some_and(|c| c.is_ascii_uppercase());
    let all_upper = tok.chars().filter(char::is_ascii_alphabetic).all(|c| c.is_ascii_uppercase());
    Some(if all_upper {
        other.to_ascii_uppercase()
    } else if first_upper {
        let mut c = other.chars();
        c.next().map(|f| f.to_ascii_uppercase().to_string() + c.as_str()).unwrap_or_default()
    } else {
        other.to_string()
    })
}

/// A marker word at the start of `s` (not followed by another letter): its length in bytes.
pub(crate) fn mark_at_start(s: &str) -> Option<usize> {
    TOKENS.iter().map(|t| t.0.len()).find(|&n| {
        s.is_char_boundary(n.min(s.len()))
            && n <= s.len()
            && TOKENS.iter().any(|(t, _, _, _, ci)| t.len() == n && eq(&s[..n], t, *ci))
            && !s[n..].chars().next().is_some_and(|c| c.is_alphabetic() || c == '.')
    })
}

/// A marker word at the end of `s` (not preceded by another letter): its length in bytes.
pub(crate) fn mark_at_end(s: &str) -> Option<usize> {
    TOKENS.iter().map(|t| t.0.len()).find(|&n| {
        n <= s.len()
            && s.is_char_boundary(s.len() - n)
            && TOKENS.iter().any(|(t, _, _, _, ci)| t.len() == n && eq(&s[s.len() - n..], t, *ci))
            && !s[..s.len() - n].chars().next_back().is_some_and(|c| c.is_alphabetic() || c == '.')
    })
}

/// The side of a printed marker token (exact, as [`strip_mark`] would match it).
pub(crate) fn side_of(tok: &str) -> Option<Side> {
    TOKENS.iter().find(|(t, _, _, _, ci)| eq(tok, t, *ci)).map(|x| x.1)
}

/// The marker a cell's text carries, if the text is an amount.
pub fn side_mark(raw: &str) -> Option<SideMark> {
    parse_amount_in(raw, CurrencyRules { decimals: 6 }, Sides::UNKNOWN).ok().and_then(|a: Amount| a.side)
}

fn header_families(h: &str) -> [bool; 2] {
    let lower = h.to_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let has = |w: &str| words.contains(&w);
    let latin = words.iter().any(|w| matches!(*w, "dr" | "cr" | "debit" | "credit" | "debits" | "credits")) || (has("d") && has("c"));
    let arabic = words.iter().map(|w| w.strip_prefix("ال").filter(|r| r.chars().count() >= 3).unwrap_or(w)).any(|w| matches!(w, "مدين" | "دائن"))
        || (has("م") && has("د"));
    [latin, arabic]
}

fn fam(f: MarkFamily) -> usize {
    match f {
        MarkFamily::Latin => 0,
        MarkFamily::Arabic => 1,
    }
}

fn sd(s: Side) -> usize {
    match s {
        Side::Debit => 0,
        Side::Credit => 1,
    }
}

/// What a column's header and cells say about side markers. Read once per column, then asked
/// per cell ([`ColumnMarks::sides`]), leaving the cell itself out.
///
/// A single letter of a family (`D`/`C` Latin, «م»/«د» Arabic) is confirmed when:
/// - the header names that family (`Dr/Cr`, `D/C`, `Debit`, «مدين», «م/د» …), or
/// - another cell of the column carries a word marker of that family (`Cr`, «دائن»), or
/// - the other cells use both letters of the family (a `D`/`C` column), or
/// - at least two other cells, and half of the column's other amounts, carry its letters.
///
/// Otherwise the letter is unconfirmed and flagged: «م» beside a number may mean metres.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ColumnMarks {
    header: [bool; 2],
    words: [usize; 2],
    letters: [[usize; 2]; 2],
    amounts: usize,
}

impl ColumnMarks {
    pub fn scan<'a>(header: Option<&str>, raws: impl IntoIterator<Item = &'a str>) -> Self {
        let mut m = ColumnMarks { header: header.map_or([false; 2], header_families), ..Default::default() };
        for r in raws {
            m.add(r, 1);
        }
        m
    }

    fn add(&mut self, raw: &str, n: isize) {
        let Ok(a) = parse_amount_in(raw, CurrencyRules { decimals: 6 }, Sides::UNKNOWN) else { return };
        let bump = |x: &mut usize| *x = x.saturating_add_signed(n);
        bump(&mut self.amounts);
        match a.side {
            Some(k) if k.letter => bump(&mut self.letters[fam(k.family)][sd(k.side)]),
            Some(k) => bump(&mut self.words[fam(k.family)]),
            None => {}
        }
    }

    /// Whether a single-letter marker in `raw` is confirmed by the rest of the column.
    pub fn letters_ok(&self, raw: &str) -> bool {
        let Some(k) = side_mark(raw).filter(|k| k.letter) else { return true };
        let mut o = self.clone();
        o.add(raw, -1);
        let f = fam(k.family);
        let [d, c] = o.letters[f];
        o.header[f] || o.words[f] > 0 || (d > 0 && c > 0) || (d + c >= 2 && (d + c) * 2 >= o.amounts)
    }

    /// The [`Sides`] to parse `raw` with in a column of this role.
    pub fn sides(&self, role: Role, raw: &str) -> Sides {
        Sides::column(role, self.letters_ok(raw))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counterparts_keep_the_case() {
        assert_eq!(counterpart("Dr").as_deref(), Some("Cr"));
        assert_eq!(counterpart("CR").as_deref(), Some("DR"));
        assert_eq!(counterpart("cr.").as_deref(), Some("dr."));
        assert_eq!(counterpart("Debit").as_deref(), Some("Credit"));
        assert_eq!(counterpart("مدين").as_deref(), Some("دائن"));
        assert_eq!(counterpart("C").as_deref(), Some("D"));
        assert_eq!(counterpart("c"), None);
        assert_eq!(counterpart("USD"), None);
    }

    #[test]
    fn headers_name_a_family() {
        assert_eq!(header_families("Balance (Dr/Cr)"), [true, false]);
        assert_eq!(header_families("Amount D/C"), [true, false]);
        assert_eq!(header_families("الرصيد م/د"), [false, true]);
        assert_eq!(header_families("الرصيد (مدين/دائن)"), [false, true]);
        assert_eq!(header_families("المدين"), [false, true]);
        assert_eq!(header_families("Balance"), [false, false]);
        assert_eq!(header_families("Credit card fee"), [true, false]);
    }
}
