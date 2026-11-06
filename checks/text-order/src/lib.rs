//! Text-layer order. PDF text layers often store Arabic in visual order or digits
//! reversed ("000521" for 125000). Only pages read from a text layer are checked:
//! - the page's order score is low and it was not re-read with OCR;
//! - an amount that starts with a zero (a reversed number): flagged with the reversed
//!   reading as a suggestion, never applied;
//! - Arabic words that start with a letter that can only end a word (ة، ى): visual order;
//! - Arabic presentation forms (ﻻ ﺍ …): the layer stores shapes, not letters.

use std::collections::BTreeSet;

use linkme::distributed_slice;
use model::walk::display_text;
use model::{CHECKS, Check, Document, Flag, Reason, Role, RowKind, SourceKind};
use numparse::{CurrencyRules, parse_amount};

pub struct TextOrder;

#[distributed_slice(CHECKS)]
static TEXT_ORDER: &dyn Check = &TextOrder;

static REASONS: &[Reason] = &[
    Reason {
        key: "txo_low_score",
        ar: "ترتيب طبقة النص في الصفحة {page} غير موثوق (الدرجة {score}) ولم يُعَد قراءتها؛ راجع الأرقام",
        en: "The text-layer order on page {page} is unreliable (score {score}) and it was not re-read; check the numbers",
    },
    Reason {
        key: "txo_reversed",
        ar: "الرقم «{raw}» يبدأ بصفر: قد تكون أرقامه معكوسة («{alt}»)",
        en: "“{raw}” starts with a zero: its digits may be reversed (“{alt}”)",
    },
    Reason {
        key: "txo_visual_order",
        ar: "النص العربي في هذا الجدول يبدو مخزّنًا بترتيب معكوس ({n} كلمات)؛ راجع التفاصيل",
        en: "The Arabic text in this table looks stored in reverse order ({n} words); check the details",
    },
    Reason {
        key: "txo_presentation_forms",
        ar: "طبقة النص تحفظ أشكال الحروف العربية لا الحروف نفسها ({n} خلايا)؛ قد يتعذّر البحث والنسخ",
        en: "The text layer stores Arabic letter shapes, not letters ({n} cells); search and copy may not work",
    },
];

/// Letters that never start an Arabic word.
fn final_only(c: char) -> bool {
    matches!(c, 'ة' | 'ى')
}

fn presentation_form(c: char) -> bool {
    matches!(c, '\u{FB50}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}') && c != '\u{FEFF}'
}

fn arabic_letter(c: char) -> bool {
    matches!(c, '\u{0621}'..='\u{064A}')
}

/// "000521" → "125000", "00.521" → "125.00", "000,521" → "125,000": an integer part that
/// starts with 0 and has more than one digit. Returns the reversed text.
pub fn reversed_reading(raw: &str) -> Option<String> {
    let s = raw.trim();
    let int: String = s.chars().take_while(|c| !matches!(c, '.' | '٫')).filter(|c| c.is_ascii_digit() || ('٠'..='٩').contains(c)).collect();
    let first = s.chars().find(|c| c.is_ascii_digit() || ('٠'..='٩').contains(c))?;
    if !(first == '0' || first == '٠') || int.chars().count() < 2 || int.chars().all(|c| c == '0' || c == '٠') {
        return None;
    }
    if !s.chars().all(|c| c.is_ascii_digit() || ('٠'..='٩').contains(&c) || matches!(c, ',' | '.' | '٬' | '٫')) {
        return None;
    }
    Some(s.chars().rev().collect())
}

impl Check for TextOrder {
    fn id(&self) -> &'static str {
        "text-order"
    }
    fn reasons(&self) -> &'static [Reason] {
        REASONS
    }
    fn run(&self, doc: &Document) -> Vec<Flag> {
        let mut out = Vec::new();
        let text_pages: BTreeSet<u32> = doc.pages.iter().filter(|p| p.text_order.is_some() || doc.source.kind == SourceKind::Text).map(|p| p.i).collect();
        if text_pages.is_empty() && doc.source.kind != SourceKind::Text {
            return out;
        }
        for p in &doc.pages {
            if let Some(to) = &p.text_order
                && to.score < 0.9
                && !to.fallback_ocr
            {
                out.push(Flag::new("text-order", "txo_low_score").arg("page", p.i + 1).arg("score", format!("{:.2}", to.score)));
            }
        }
        let on_text_page = |page: u32| doc.pages.is_empty() || text_pages.contains(&page);
        for t in &doc.tables {
            let (mut words, mut reversed, mut forms) = (0usize, 0usize, 0usize);
            for r in t.rows.iter().filter(|r| r.kind == RowKind::Data && on_text_page(r.page)) {
                for c in &t.columns {
                    let Some(cell) = r.cell(&c.key) else { continue };
                    let raw = display_text(cell);
                    if raw.chars().any(presentation_form) {
                        forms += 1;
                    }
                    if c.role.is_money()
                        && cell.fix.is_none()
                        && let Some(alt) = reversed_reading(raw)
                        && let Ok(a) = parse_amount(&alt, CurrencyRules::for_code(c.cur.as_deref().or(Some("ANY"))))
                    {
                        let cref = model::CellRef::new(&t.id, &r.id, &c.key);
                        out.push(
                            Flag::new("text-order", "txo_reversed")
                                .at(&cref)
                                .crop(cell.crop_ref.as_ref())
                                .arg("raw", raw)
                                .arg("alt", &alt)
                                .suggest(alt.clone())
                                .arg("suggestion_minor", a.money.minor)
                                .arg("suggestion_scale", a.money.scale),
                        );
                    }
                    if matches!(c.role, Role::Details | Role::Other) {
                        for w in raw.split_whitespace() {
                            let letters: Vec<char> = w.chars().filter(|c| arabic_letter(*c)).collect();
                            if letters.len() < 2 {
                                continue;
                            }
                            words += 1;
                            if final_only(letters[0]) {
                                reversed += 1;
                            }
                        }
                    }
                }
            }
            if reversed >= 3 && reversed * 5 >= words {
                out.push(Flag::new("text-order", "txo_visual_order").on_table(&t.id).arg("n", reversed).warn());
            }
            if forms > 0 {
                out.push(Flag::new("text-order", "txo_presentation_forms").on_table(&t.id).arg("n", forms).warn());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::build::{doc, table};
    use model::{Page, Shape, TextOrder as To};

    fn text_doc(rows: &[&[&str]], score: f32) -> Document {
        let mut d = doc(vec![table("t0", Shape::NoTotal, &[("details", Role::Details), ("amount", Role::Amount)], rows)]);
        d.source.kind = SourceKind::Text;
        d.pages = vec![Page { i: 0, dpi: 150, text_order: Some(To { score, fallback_ocr: false }), ..Default::default() }];
        d
    }

    #[test]
    fn reversed_numbers() {
        assert_eq!(reversed_reading("000521").as_deref(), Some("125000"));
        assert_eq!(reversed_reading("000,521").as_deref(), Some("125,000"));
        assert_eq!(reversed_reading("05.31").as_deref(), Some("13.50"));
        assert_eq!(reversed_reading("0.50"), None, "a real amount below one");
        assert_eq!(reversed_reading("125000"), None);
        assert_eq!(reversed_reading("0"), None);
        let f = TextOrder.run(&text_doc(&[&["إيداع", "000521"]], 0.95));
        assert_eq!(f.len(), 1);
        assert_eq!((f[0].reason.as_str(), f[0].suggestion.as_deref()), ("txo_reversed", Some("125000")));
        assert_eq!(f[0].args["suggestion_minor"], "125000");
    }

    #[test]
    fn visual_order_arabic_and_low_score() {
        // "شركة النور" stored reversed reads "ةكرش رونلا".
        let rows: Vec<[&str; 2]> = vec![["ةكرش رونلا", "1"], ["ىفشتسم ةمصاعلا", "2"], ["ةعماج دادغب", "3"]];
        let rr: Vec<&[&str]> = rows.iter().map(|r| &r[..]).collect();
        let f: Vec<String> = TextOrder.run(&text_doc(&rr, 0.5)).into_iter().map(|f| f.reason).collect();
        assert_eq!(f, vec!["txo_low_score", "txo_visual_order"]);
        // Normal text, good score: nothing.
        assert!(TextOrder.run(&text_doc(&[&["شركة النور", "1"], &["مستشفى العاصمة", "2"]], 0.99)).is_empty());
    }

    #[test]
    fn scans_are_not_checked() {
        let mut d = text_doc(&[&["إيداع", "000521"]], 0.1);
        d.source.kind = SourceKind::Scan;
        d.pages[0].text_order = None;
        assert!(TextOrder.run(&d).is_empty());
    }
}
