//! Official letters and memos (كتب رسمية، مذكرات). Only the «العدد» (reference number)
//! and «التاريخ» (date) are checked; body text is never flagged and never "corrected".
//! - the date does not read as a date;
//! - the reference has no digits, mixes digit scripts, or holds unreadable characters;
//! - the letter has reference/date lines but neither value was read.

use check_common::{field, field_flag, field_raw};
use linkme::distributed_slice;
use model::{BlockKind, CHECKS, Check, Document, Flag, Reason};
use numparse::{parse_date, script_of};

pub struct Letter;

#[distributed_slice(CHECKS)]
static LETTER: &dyn Check = &Letter;

static REASONS: &[Reason] = &[
    Reason { key: "ltr_bad_date", ar: "تعذّرت قراءة تاريخ الكتاب «{raw}»", en: "Could not read the letter's date “{raw}”" },
    Reason {
        key: "ltr_bad_ref",
        ar: "رقم الكتاب «{raw}» غير واضح؛ قارنه بالأصل",
        en: "The letter's reference number “{raw}” is unclear; compare it with the original",
    },
    Reason {
        key: "ltr_refs_unread",
        ar: "في الكتاب سطرا العدد والتاريخ لكن لم تُقرأ قيمتاهما",
        en: "The letter has reference and date lines, but their values were not read",
    },
];

fn is_letter(doc: &Document) -> bool {
    doc.blocks.iter().any(|b| b.kind == BlockKind::RefLine) || field(doc, "ref_no").is_some() || field(doc, "doc_date").is_some()
}

/// A reference number we can stand behind: some digits, one digit script, and only
/// letters, digits and the usual separators.
pub fn ref_reads(raw: &str) -> bool {
    let s = raw.trim();
    let digits = s.chars().any(|c| numparse::digit_value(c).is_some());
    let one_script = !matches!(script_of(s), Some(Err(())));
    let clean =
        s.chars().all(|c| c.is_alphanumeric() || matches!(c, '/' | '-' | '\\' | '.' | ' ' | '_' | '(' | ')' | ':' | '،' | ',') || numparse::is_bidi_mark(c));
    digits && one_script && clean && !s.contains('\u{FFFD}')
}

impl Check for Letter {
    fn id(&self) -> &'static str {
        "letter"
    }
    fn reasons(&self) -> &'static [Reason] {
        REASONS
    }
    fn run(&self, doc: &Document) -> Vec<Flag> {
        let mut out = Vec::new();
        if !is_letter(doc) {
            return out;
        }
        let date = field(doc, "doc_date");
        let refno = field(doc, "ref_no");
        if let Some(f) = date {
            let raw = field_raw(f);
            if parse_date(raw, true).is_err() && parse_date(raw, false).is_err() {
                out.push(field_flag("letter", "ltr_bad_date", f));
            }
        }
        if let Some(f) = refno
            && !ref_reads(field_raw(f))
        {
            out.push(field_flag("letter", "ltr_bad_ref", f).warn());
        }
        if date.is_none() && refno.is_none() && doc.blocks.iter().any(|b| b.kind == BlockKind::RefLine) {
            out.push(Flag::new("letter", "ltr_refs_unread").warn());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::build::doc;
    use model::{Block, BlockAlign, Field};

    fn letter(fields: &[(&str, &str)]) -> Vec<(String, Option<String>)> {
        let mut d = doc(vec![]);
        d.blocks = vec![
            Block {
                page: 0, kind: BlockKind::RefLine, text: "العدد: ٤٥/ت/٢٠٢٦".into(), bbox: None, align: BlockAlign::Start, table: None, crop_ref: None
            },
            // A body paragraph with odd spelling is never flagged.
            Block {
                page: 0,
                kind: BlockKind::Paragraph,
                text: "نود اعلامكم بان الجنة انهت اعمالها".into(),
                bbox: None,
                align: BlockAlign::Justify,
                table: None,
                crop_ref: None,
            },
        ];
        d.fields = fields.iter().map(|(k, v)| Field { key: (*k).into(), raw: (*v).into(), ..Default::default() }).collect();
        Letter.run(&d).into_iter().map(|f| (f.reason, f.cell)).collect()
    }

    #[test]
    fn readable_reference_and_date() {
        assert!(letter(&[("ref_no", "٤٥/ت/٢٠٢٦"), ("doc_date", "2026/11/04")]).is_empty());
        assert!(letter(&[("ref_no", "ق/123/2026"), ("doc_date", "٤/١١/٢٠٢٦")]).is_empty());
    }

    #[test]
    fn unreadable_values_are_flagged() {
        let r = letter(&[("ref_no", "٤5/ت/2026"), ("doc_date", "2026/13/45")]);
        assert_eq!(r, vec![("ltr_bad_date".into(), Some("field/doc_date".into())), ("ltr_bad_ref".into(), Some("field/ref_no".into()))]);
        assert_eq!(letter(&[("ref_no", "ت/ع")]), vec![("ltr_bad_ref".into(), Some("field/ref_no".into()))]);
        assert_eq!(letter(&[]), vec![("ltr_refs_unread".into(), None)]);
    }
}
