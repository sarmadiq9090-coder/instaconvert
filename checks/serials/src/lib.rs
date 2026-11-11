//! Serial numbers: a gap means a dropped row, a repeat means a duplicated row.
//!
//! Every reader can make the same digit misread («٤» read «١»), which voting cannot see. When
//! one serial breaks a run that its neighbours keep (12, 13, 11, 15) and differs from the
//! expected one in a single digit, that cell is named with the expected serial as a suggestion,
//! instead of a "back" flag on it and a "gap" flag on the right cell after it. Long numbers
//! (12–19 digits: card or account numbers) in a column where the others pass the Luhn check
//! digit flag the one that does not.

use linkme::distributed_slice;
use model::walk::{cells_with, display_text};
use model::{CHECKS, Check, Document, Flag, Reason, Role, RowKind, Table};
use numparse::{digit_value, is_bidi_mark, parse_int};

pub struct Serials;

#[distributed_slice(CHECKS)]
static SERIALS: &dyn Check = &Serials;

static REASONS: &[Reason] = &[
    Reason { key: "ser_unparsed", ar: "تعذّرت قراءة التسلسل «{raw}»", en: "Could not read the serial number “{raw}”" },
    Reason {
        key: "ser_gap", ar: "قفزة في التسلسل من {prev} إلى {cur}: قد يكون صف مفقود", en: "Serial jumps from {prev} to {cur}: a row may be missing"
    },
    Reason { key: "ser_dup", ar: "التسلسل {cur} مكرر: قد يكون صف مكرر", en: "Serial {cur} appears twice: a row may be duplicated" },
    Reason { key: "ser_back", ar: "التسلسل يعود من {prev} إلى {cur}", en: "Serial goes back from {prev} to {cur}" },
    Reason {
        key: "ser_digit",
        ar: "التسلسل «{raw}» يكسر التتابع بين {prev} و{next}: الأرجح {alt} (رقم قُرئ خطأ)",
        en: "Serial “{raw}” breaks the run between {prev} and {next}: probably {alt} (a misread digit)",
    },
    Reason {
        key: "ser_check_digit",
        ar: "الرقم «{raw}» لا يجتاز رقم التحقق (Luhn) بخلاف بقية العمود: قد يكون فيه رقم قُرئ خطأ",
        en: "“{raw}” fails the Luhn check digit while the rest of the column passes: a digit may be misread",
    },
];

/// The serial text with one digit changed to make `want`, in the same digit script, when `raw`
/// and `want` (padded to the same length) differ in exactly one digit: (text, read, wanted).
fn one_digit_off(raw: &str, want: u64) -> Option<(String, char, char)> {
    let chars: Vec<char> = raw.chars().collect();
    let pos: Vec<usize> = (0..chars.len()).filter(|i| digit_value(chars[*i]).is_some()).collect();
    let w = format!("{want:0>width$}", width = pos.len());
    if w.len() != pos.len() {
        return None;
    }
    let diff: Vec<(usize, u8)> =
        pos.iter().zip(w.bytes()).filter(|(i, b)| digit_value(chars[**i]).map(|d| d.0) != Some(b - b'0')).map(|(i, b)| (*i, b - b'0')).collect();
    let [(i, d)] = diff[..] else { return None };
    let base = chars[i] as u32 - u32::from(digit_value(chars[i])?.0);
    let new = char::from_u32(base + u32::from(d))?;
    let text = chars.iter().enumerate().map(|(j, c)| if j == i { new } else { *c }).collect();
    Some((text, chars[i], new))
}

fn luhn(digits: &[u8]) -> bool {
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(i, d)| {
            if i % 2 == 1 {
                let x = u32::from(*d) * 2;
                if x > 9 { x - 9 } else { x }
            } else {
                u32::from(*d)
            }
        })
        .sum();
    sum.is_multiple_of(10)
}

/// Long digit strings (card, account numbers) checked by Luhn when the rest of the column passes.
fn check_digits(t: &Table, out: &mut Vec<Flag>) {
    for col in t.columns.iter().filter(|c| matches!(c.role, Role::Serial | Role::Other | Role::Details)) {
        let mut cells = Vec::new();
        for r in t.rows.iter().filter(|r| r.kind == RowKind::Data) {
            let Some(c) = r.cell(&col.key) else { continue };
            let raw = display_text(c).trim();
            if raw.is_empty() {
                continue;
            }
            let s: Vec<char> = raw.chars().filter(|c| !c.is_whitespace() && *c != '-' && !is_bidi_mark(*c)).collect();
            let digits: Option<Vec<u8>> = s.iter().map(|c| digit_value(*c).map(|d| d.0)).collect();
            match digits {
                Some(d) if (12..=19).contains(&d.len()) => cells.push((r, c, raw, luhn(&d))),
                _ => return,
            }
        }
        let pass = cells.iter().filter(|x| x.3).count();
        let fail = cells.len() - pass;
        if pass < 3 || fail == 0 || fail * 3 >= cells.len() {
            continue;
        }
        for (r, c, raw, _) in cells.into_iter().filter(|x| !x.3) {
            out.push(Flag::new("serials", "ser_check_digit").at(&model::CellRef::new(&t.id, &r.id, &col.key)).crop(c.crop_ref.as_ref()).arg("raw", raw));
        }
    }
}

impl Check for Serials {
    fn id(&self) -> &'static str {
        "serials"
    }
    fn reasons(&self) -> &'static [Reason] {
        REASONS
    }
    fn run(&self, doc: &Document) -> Vec<Flag> {
        let mut out = Vec::new();
        for t in &doc.tables {
            check_digits(t, &mut out);
            let views: Vec<_> = cells_with(std::slice::from_ref(t), &[Role::Serial]).collect();
            let num = |i: usize| -> Option<u64> {
                let v = views.get(i)?;
                parse_int(v.cell.fix.as_ref().map_or(v.cell.raw.as_str(), |x| x.raw.as_str())).map(|x| x.0)
            };
            let mut prev: Option<u64> = None;
            let mut seen = std::collections::HashSet::new();
            for (i, v) in views.iter().enumerate() {
                let f = |k: &str| Flag::new("serials", k).at(&v.cref()).crop(v.cell.crop_ref.as_ref()).arg("raw", &v.cell.raw);
                let raw = v.cell.fix.as_ref().map_or(v.cell.raw.as_str(), |x| x.raw.as_str());
                let Some(n) = num(i) else {
                    out.push(f("ser_unparsed"));
                    prev = None;
                    continue;
                };
                // One digit off inside a run its neighbours keep: name this cell, not the next.
                if let (Some(p), Some(nx)) = (prev, num(i + 1))
                    && nx == p + 2
                    && n != p + 1
                    && n != nx
                    && let Some((text, got, want)) = one_digit_off(raw, p + 1)
                {
                    let mut fl = f("ser_digit").arg("prev", p).arg("next", nx).arg("alt", &text).suggest(text).arg("suggestion_int", p + 1);
                    fl.confusable = vec![got.to_string(), want.to_string()];
                    out.push(fl);
                    seen.insert(p + 1);
                    prev = Some(p + 1);
                    continue;
                }
                if !seen.insert(n) {
                    out.push(f("ser_dup").arg("cur", n));
                } else if let Some(p) = prev {
                    if n > p + 1 {
                        out.push(f("ser_gap").arg("prev", p).arg("cur", n));
                    } else if n <= p {
                        out.push(f("ser_back").arg("prev", p).arg("cur", n));
                    }
                }
                prev = Some(n);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::Shape;
    use model::build::{doc, table};

    #[test]
    fn gaps_and_dups() {
        let d = doc(vec![table("t0", Shape::NoTotal, &[("s", Role::Serial)], &[&["1"], &["2"], &["4"], &["4"], &["x"], &["6"]])]);
        let r: Vec<_> = Serials.run(&d).into_iter().map(|f| f.reason).collect();
        assert_eq!(r, vec!["ser_gap", "ser_dup", "ser_unparsed"]);
    }

    fn serials(vals: &[&str]) -> Vec<Flag> {
        let rows: Vec<[&str; 1]> = vals.iter().map(|v| [*v]).collect();
        let rr: Vec<&[&str]> = rows.iter().map(|r| &r[..]).collect();
        Serials.run(&doc(vec![table("t0", Shape::NoTotal, &[("s", Role::Serial)], &rr)]))
    }

    /// The digit 4 read as 1: one flag on that cell, with the expected serial in its own digits.
    #[test]
    fn one_misread_digit_is_named() {
        for (vals, want, got) in [(&["12", "13", "11", "15"], "14", "1"), (&["١٢", "١٣", "١١", "١٥"], "١٤", "١")] {
            let f = serials(vals);
            assert_eq!(f.len(), 1, "{f:?}");
            assert_eq!((f[0].reason.as_str(), f[0].cell.as_deref(), f[0].suggestion.as_deref()), ("ser_digit", Some("t0/r2/s"), Some(want)));
            assert_eq!(f[0].args["suggestion_int"], "14");
            assert_eq!(f[0].confusable[0], got);
        }
        // Two digits off is a real break: the usual flags.
        let r: Vec<_> = serials(&["12", "13", "41", "15"]).into_iter().map(|f| f.reason).collect();
        assert_eq!(r, vec!["ser_gap", "ser_back"]);
    }

    #[test]
    fn luhn_check_digit() {
        // Synthetic 16-digit numbers: three pass, one has a misread digit.
        let f = serials(&["4000000000000002", "4111111111111111", "5555555555554444", "4111111111111141"]);
        let r: Vec<_> = f.iter().map(|f| (f.reason.as_str(), f.cell.as_deref())).filter(|x| x.0 == "ser_check_digit").collect();
        assert_eq!(r, vec![("ser_check_digit", Some("t0/r3/s"))]);
        let f = serials(&["٤٠٠٠٠٠٠٠٠٠٠٠٠٠٠٢", "٤١١١١١١١١١١١١١١١", "٥٥٥٥٥٥٥٥٥٥٥٥٤٤٤٤", "٤١١١١١١١١١١١١١٤١"]);
        assert_eq!(f.iter().filter(|f| f.reason == "ser_check_digit").count(), 1);
    }
}
