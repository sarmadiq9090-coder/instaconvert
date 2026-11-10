//! Hand-written OOXML helpers. Rules found by the prototypes (dev/exporters-ui.md):
//! - paragraph direction = first strong character (like `dir=auto`);
//! - only Arabic runs get `w:rtl` (whole-paragraph rtl flipped "-125000" to "125000-");
//! - never emit fields or external relationships; strip XML-1.0-illegal characters.

mod blocks;

use std::io::{Cursor, Write};

use model::Reason;

pub use blocks::{Line, Mark, Piece, block_lines, line_text};

/// Labels for named fields and the words the exporters share for them.
static FIELD_REASONS: &[Reason] = &[
    Reason { key: "exp_fields", ar: "الحقول", en: "Fields" },
    Reason { key: "exp_note", ar: "ملاحظة", en: "Note" },
    Reason { key: "exp_text", ar: "النص", en: "Text" },
    Reason { key: "exp_field", ar: "الحقل", en: "Field" },
    Reason { key: "exp_where", ar: "الموضع", en: "Where" },
    Reason { key: "exp_checked", ar: "راجعها المستخدم", en: "Checked by the user" },
    Reason { key: "exp_at_page", ar: "الصفحة {p}", en: "Page {p}" },
    Reason { key: "exp_at_row", ar: "الصفحة {p}، الصف {r}", en: "Page {p}, row {r}" },
    Reason { key: "exp_at_word", ar: "كلمة في الصفحة {p}", en: "Word on page {p}" },
    Reason { key: "fld_ref_no", ar: "العدد", en: "Reference no." },
    Reason { key: "fld_doc_date", ar: "التاريخ", en: "Date" },
    Reason { key: "fld_invoice_no", ar: "رقم الفاتورة", en: "Invoice no." },
    Reason { key: "fld_invoice_date", ar: "تاريخ الفاتورة", en: "Invoice date" },
    Reason { key: "fld_subtotal", ar: "المجموع قبل الضريبة", en: "Subtotal" },
    Reason { key: "fld_vat", ar: "الضريبة", en: "VAT" },
    Reason { key: "fld_vat_rate", ar: "نسبة الضريبة", en: "VAT rate" },
    Reason { key: "fld_total", ar: "الإجمالي", en: "Total" },
    Reason { key: "fld_words", ar: "المبلغ كتابةً", en: "Amount in words" },
];

#[linkme::distributed_slice(model::REASONS)]
static FIELD_REASONS_REG: &[Reason] = FIELD_REASONS;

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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Bidi {
    R,
    L,
    /// Digits with the signs and separators that belong to them.
    Num,
    Neutral,
}

fn is_digit(c: char) -> bool {
    c.is_ascii_digit() || matches!(c, '\u{0660}'..='\u{0669}' | '\u{06F0}'..='\u{06F9}')
}

/// Which characters of a paragraph go in right-to-left runs (`w:rtl`), for a paragraph whose
/// direction is `para_rtl`. A small form of the Unicode bidi rules (UAX #9 W4, W7, N1, N2):
/// - Arabic letters, RLM and ALM are strong right-to-left; other letters and LRM strong
///   left-to-right;
/// - a number (digits, the `, . ٫ ٬ / :` between them, a sign right before it and `% ٪` right
///   after it) is never right-to-left, so "-125,000" keeps its sign where it was read;
/// - spaces and punctuation take the direction of the strong text on both sides when it
///   agrees, else the paragraph's (a number counts as right-to-left next to Arabic, and as
///   left-to-right after Latin text).
pub fn rtl_chars(s: &str, para_rtl: bool) -> Vec<bool> {
    let cs: Vec<char> = s.chars().collect();
    let mut k: Vec<Bidi> = cs
        .iter()
        .map(|&c| match c {
            '\u{200F}' | '\u{061C}' => Bidi::R,
            '\u{200E}' => Bidi::L,
            c if is_digit(c) => Bidi::Num,
            // The Arabic percent sign belongs to its number (joined below).
            '\u{066A}' => Bidi::Neutral,
            c if is_arabic(c) => Bidi::R,
            c if c.is_alphabetic() => Bidi::L,
            _ => Bidi::Neutral,
        })
        .collect();
    for i in 0..cs.len() {
        if k[i] != Bidi::Neutral {
            continue;
        }
        let next_digit = cs.get(i + 1).copied().is_some_and(is_digit);
        let prev_num = i > 0 && k[i - 1] == Bidi::Num;
        let joins = match cs[i] {
            ',' | '.' | '\u{066B}' | '\u{066C}' | '/' | ':' => prev_num && next_digit,
            '-' | '+' | '\u{2212}' => next_digit,
            '%' | '\u{066A}' => prev_num,
            _ => false,
        };
        if joins {
            k[i] = Bidi::Num;
        }
    }
    // For the spaces around it a number is right-to-left, unless Latin text comes before it.
    let mut strong = if para_rtl { Bidi::R } else { Bidi::L };
    let infl: Vec<Bidi> = k
        .iter()
        .map(|&x| match x {
            Bidi::R | Bidi::L => {
                strong = x;
                x
            }
            Bidi::Num if strong == Bidi::L => Bidi::L,
            Bidi::Num => Bidi::R,
            Bidi::Neutral => Bidi::Neutral,
        })
        .collect();
    let edge = if para_rtl { Bidi::R } else { Bidi::L };
    let mut out = vec![false; cs.len()];
    let mut i = 0;
    while i < cs.len() {
        if k[i] != Bidi::Neutral {
            out[i] = k[i] == Bidi::R;
            i += 1;
            continue;
        }
        let start = i;
        while i < cs.len() && k[i] == Bidi::Neutral {
            i += 1;
        }
        let before = start.checked_sub(1).map_or(edge, |j| infl[j]);
        let after = infl.get(i).copied().unwrap_or(edge);
        let r = if before == after { before == Bidi::R } else { para_rtl };
        out[start..i].iter_mut().for_each(|x| *x = r);
    }
    out
}

/// Split a paragraph into (right-to-left, text) runs by [`rtl_chars`].
pub fn bidi_runs(s: &str, para_rtl: bool) -> Vec<(bool, String)> {
    let mut out: Vec<(bool, String)> = Vec::new();
    for (c, r) in s.chars().zip(rtl_chars(s, para_rtl)) {
        match out.last_mut() {
            Some(last) if last.0 == r => last.1.push(c),
            _ => out.push((r, c.to_string())),
        }
    }
    out
}

/// What a Review row shows for a flag: (where, original as read, value used). Works for
/// cells, fields (`field/<key>`) and words (`word/<page>/<index>`); the value used is the
/// fix when there is one, so the original is always next to it.
/// The Status column of a Review row: "Note / ملاحظة" for an info note (never a
/// decision to make), else the decision ("no decision", accepted, kept, edited).
pub fn status_label(f: &model::Flag, l: model::Lang) -> String {
    let key = if f.severity == model::Severity::Info {
        "exp_note"
    } else if f.status == model::FlagStatus::Kept && whole_page(f).is_some() {
        // Nothing was read there, so no original was kept: the user looked at the page.
        "exp_checked"
    } else {
        model::status_key(&f.status)
    };
    model::walk::t(key, l)
}

/// True when the flag's target (cell, field or word) carries a fix.
pub fn has_fix(doc: &model::Document, f: &model::Flag) -> bool {
    use model::Target;
    match f.target() {
        Some(Target::Cell(r)) => doc.cell(&r).is_some_and(|c| c.fix.is_some()),
        Some(Target::Field(k)) => doc.fields.iter().any(|x| x.key == k && x.fix.is_some()),
        Some(Target::Word(p, i)) => doc.pages.iter().find(|pg| pg.i == p).and_then(|pg| pg.words.get(i)).is_some_and(|w| w.fix.is_some()),
        None => false,
    }
}

/// The page a flag about a whole page is on (0-based): no target and no crop, its page in the
/// arguments (`pipe_page_unread`, `pipe_page_turned`, `pipe_read_poor` …).
pub fn whole_page(f: &model::Flag) -> Option<u32> {
    if f.cell.is_some() || f.crop_ref.is_some() {
        return None;
    }
    f.args.get("page")?.parse::<u32>().ok()?.checked_sub(1)
}

/// The flags a Review part lists. With the Review option off it still lists every fix, so the
/// original of a changed value never leaves the file (every fix has a flag:
/// `model::apply_decision`), and every open flag about a whole page, which has no cell to
/// highlight: a page that was not read is never left out without a word.
pub fn review_flags(doc: &model::Document, review: bool) -> Vec<&model::Flag> {
    doc.flags.iter().filter(|f| review || has_fix(doc, f) || (f.is_open() && whole_page(f).is_some())).collect()
}

/// Where a Review row points, for the reader: a cell or table keeps its reference, the rest say
/// their page or name (a flag on the whole document says nothing).
pub fn review_where(f: &model::Flag, l: model::Lang) -> String {
    use model::{Target, reason_text, walk::t};
    let at = |key: &str, p: u32| reason_text(key, &[("p".to_string(), (p + 1).to_string())].into(), l);
    match f.target() {
        Some(Target::Word(p, _)) => at("exp_at_word", p),
        Some(Target::Field(k)) => {
            let key = format!("fld_{k}");
            let label = t(&key, l);
            if label == key { k } else { label }
        }
        Some(Target::Cell(_)) => f.cell.clone().unwrap_or_default(),
        None => match (&f.cell, whole_page(f), &f.crop_ref) {
            (Some(c), _, _) => c.clone(),
            (None, Some(p), _) => at("exp_at_page", p),
            (None, None, Some(c)) => at("exp_at_page", c.page),
            (None, None, None) => String::new(),
        },
    }
}

/// Where a fix is, for a reader with no references to follow: its page, and its row in a table.
pub fn fix_where(doc: &model::Document, f: &model::Flag, l: model::Lang) -> String {
    use model::{Target, reason_text};
    if let Some(Target::Cell(r)) = f.target()
        && let Some(tb) = doc.table(&r.table)
        && let Some(ri) = tb.rows.iter().filter(|x| x.kind == model::RowKind::Data).position(|x| x.id == r.row)
    {
        let row = tb.rows.iter().find(|x| x.id == r.row);
        let page = row.and_then(|x| x.cell(&r.col)).and_then(|c| c.crop_ref.as_ref()).map(|c| c.page).or(row.map(|x| x.page)).unwrap_or(0);
        return reason_text("exp_at_row", &[("p".to_string(), (page + 1).to_string()), ("r".to_string(), (ri + 1).to_string())].into(), l);
    }
    review_where(f, l)
}

pub fn review_texts(doc: &model::Document, f: &model::Flag) -> (String, String, String) {
    use model::Target;
    let at = f.cell.clone().unwrap_or_default();
    match f.target() {
        Some(Target::Cell(r)) => match doc.cell(&r) {
            Some(c) => (at, c.raw.clone(), model::walk::display_text(c).to_string()),
            None => (at, String::new(), String::new()),
        },
        Some(Target::Field(k)) => match doc.fields.iter().find(|x| x.key == k) {
            Some(x) => (at, x.raw.clone(), x.fix.as_ref().map_or(x.raw.clone(), |fx| fx.raw.clone())),
            None => (at, String::new(), String::new()),
        },
        Some(Target::Word(p, i)) => match doc.pages.iter().find(|pg| pg.i == p).and_then(|pg| pg.words.get(i)) {
            Some(w) => (at, w.text.clone(), w.fix.as_ref().map_or(w.text.clone(), |fx| fx.raw.clone())),
            None => (at, String::new(), String::new()),
        },
        None => (at, String::new(), String::new()),
    }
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
    fn with_review_off_only_fixes_are_listed() {
        use model::build::{doc, table};
        let mut d = doc(vec![table("t0", model::Shape::NoTotal, &[("a", model::Role::Amount)], &[&["25,000"], &["1,0O0"]])]);
        let mut open = model::Flag::new("numbers", "num_unparsed").at(&model::CellRef::new("t0", "r1", "a"));
        open.id = "f0".into();
        d.flags.push(open);
        assert_eq!(review_flags(&d, true).len(), 1);
        assert!(review_flags(&d, false).is_empty(), "no fix yet");
        model::user_edit(&mut d, "t0/r0/a", "26,000".into(), model::Value::Money { minor: "26000".into(), scale: 0 }).unwrap();
        let kept = review_flags(&d, false);
        assert_eq!(kept.iter().map(|f| f.cell.as_deref().unwrap()).collect::<Vec<_>>(), ["t0/r0/a"]);
        assert_eq!(review_texts(&d, kept[0]).1, "25,000");
        assert_eq!(review_flags(&d, true).len(), 2);
    }

    #[test]
    fn bidi_runs() {
        assert_eq!(first_strong_rtl("123 إيداع"), Some(true));
        assert_eq!(first_strong_rtl("Transfer to شركة"), Some(false));
        assert_eq!(first_strong_rtl("٥٨٩"), None, "digits are not strong");
        let r = runs("Transfer to شركة النور");
        assert_eq!(r, vec![(false, "Transfer to ".into()), (true, "شركة النور".into())]);
    }

    /// Mixed Arabic and English: each run gets its own direction, numbers are never
    /// right-to-left, and spaces and punctuation follow the text around them.
    #[test]
    fn mixed_runs_by_direction() {
        let r = |s: &str, rtl: bool| crate::bidi_runs(s, rtl);
        assert_eq!(r("Transfer to شركة النور", false), vec![(false, "Transfer to ".into()), (true, "شركة النور".into())]);
        // In an Arabic paragraph the spaces between Arabic and Latin words are Arabic.
        assert_eq!(r("شركة ABC للتجارة", true), vec![(true, "شركة ".into()), (false, "ABC".into()), (true, " للتجارة".into())]);
        // A number and its sign stay one left-to-right run; the space before it is Arabic.
        assert_eq!(r("المبلغ -125,000 دينار", true), vec![(true, "المبلغ ".into()), (false, "-125,000".into()), (true, " دينار".into())]);
        assert_eq!(r("بنسبة ١٥٫٥٪ فقط", true), vec![(true, "بنسبة ".into()), (false, "١٥٫٥٪".into()), (true, " فقط".into())]);
        // Latin before a number: the spaces around it are Latin, in either paragraph.
        assert_eq!(r("Total 500 USD", false), vec![(false, "Total 500 USD".into())]);
        assert_eq!(r("رقم الفاتورة INV 0042 بتاريخ", true)[1], (false, "INV 0042".into()));
        // Brackets round Latin text in Arabic take the paragraph's direction.
        assert_eq!(r("شركة (ABC)", true), vec![(true, "شركة (".into()), (false, "ABC".into()), (true, ")".into())]);
        // RLM and ALM are right-to-left, LRM left-to-right.
        assert_eq!(rtl_chars("\u{200F}\u{061C}\u{200E}", false), vec![true, true, false]);
        assert!(crate::bidi_runs("", true).is_empty());
    }

    #[test]
    fn escaping() {
        assert_eq!(esc("a<b&\u{1}c\"'"), "a&lt;b&amp;c&quot;&apos;");
    }
}
