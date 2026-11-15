//! Two readers must agree on every number they both read. In tables with no
//! running balance (totals only / no total) every OCR'd amount must have been
//! read twice: misreads that cancel out in a total cannot hide then.
//! An online reader is not one of the two: `checks/online` compares it and names it. An online
//! reading that agrees still counts as the second read.
//!
//! OCR cases that are still not a reading (INDIC_APP_V5 silent-cell diagnosis, D-064). The first
//! two only where the pipeline recorded the cell's ink (`Cell::ink`):
//! - `agr_ink_unread`: the cell shows ink, yet every reader returned nothing. Without this flag an
//!   inked debit, date or serial would be taken for a blank cell.
//! - `agr_zero_fragment`: an amount read as 0 (all zeros) or as one lone digit, whose ink is wider
//!   than such a reading can be: the readers kept a fragment of a degraded number. A real "0" in a
//!   narrow cell, and a zero printed with its decimals ("0.000"), stay quiet.
//! - `agr_leading_zero`: an accepted amount read with a zero that its value ignores («٠٨٠٨»,
//!   "0558.549"). Statements do not print amounts that way: the zero is a misread mark, often a lost
//!   minus ("-3808" read «٠٨٠٨» loses the sign). A single zero before the decimal mark («٠٫٥٠٠»,
//!   "0.50") is how amounts under one are written and stays quiet; serials and dates are not amounts.

use linkme::distributed_slice;
use model::walk::cells_with;
use model::{CHECKS, Check, Document, Flag, Reason, Role, Shape};
use numparse::{CurrencyRules, digit_value, is_bidi_mark, parse_amount};

pub struct Agreement;

#[distributed_slice(CHECKS)]
static AGREEMENT: &dyn Check = &Agreement;

/// Below this minimum character probability a lone OCR read is flagged.
/// Calibrated on the synthetic corpus (bench/calib); the gate checks it.
pub const TAU: f32 = 0.90;

/// Readers whose output is the document's own text layer (not OCR).
pub fn is_text_layer(reader: &str) -> bool {
    reader.starts_with("text-layer")
}

static REASONS: &[Reason] = &[
    Reason { key: "agr_disagree", ar: "القارئان مختلفان: «{a}» و«{b}»", en: "The two readers disagree: “{a}” and “{b}”" },
    Reason { key: "agr_single", ar: "قرأ هذا الرقمَ قارئ واحد فقط", en: "Only one reader read this number" },
    Reason { key: "agr_low_conf", ar: "القراءة غير واضحة «{a}»", en: "Unclear reading “{a}”" },
    Reason {
        key: "agr_ink_unread",
        ar: "في الخلية حبر، لكن لم يقرأ منها أيّ قارئ شيئًا؛ قد يكون فيها رقم، فقارنها بالأصل",
        en: "The cell shows ink, but no reader read anything from it; it may hold a number, so compare it with the original",
    },
    Reason {
        key: "agr_zero_fragment",
        ar: "قُرئ المبلغ «{a}»، لكن الحبر في الخلية أعرض من ذلك بكثير؛ قد يكون جزءًا من رقم أطول، فقارنه بالأصل",
        en: "The amount was read as “{a}”, but the ink in the cell is much wider than that; it may be part of a longer number, so compare it with the original",
    },
    Reason {
        key: "agr_leading_zero",
        ar: "قُرئ المبلغ «{a}» وفي أوله صفر لا يُكتب في المبالغ؛ قد يكون علامة سالب أو رقمًا أُسيئت قراءته، فقارنه بالأصل",
        en: "The amount was read as “{a}”, with a leading zero that amounts are not written with; it may be a minus sign or a misread digit, so compare it with the original",
    },
];

/// Roles whose cells hold a number, a date or a serial: ink there that no reader read is a question.
const INKED_ROLES: [Role; 9] = [Role::Amount, Role::Debit, Role::Credit, Role::Balance, Role::UnitPrice, Role::Tax, Role::Quantity, Role::Serial, Role::Date];

/// Padding `layout::tight_ink` puts around the ink on each side.
const INK_PAD: u32 = 3;

/// Width of one printed digit as a share of the ink height: digits are about 0.7 em tall and,
/// with their spacing, 0.5-0.6 em wide in ledger fonts, Arabic-Indic and Western alike.
const GLYPH_W: f32 = 0.75;

/// Below this ink height (pixels, padding off) the ink is a speck or a stroke, not a printed digit
/// (a dot of dust, a dash "-", a rule fragment): `agr_ink_unread` does not ask about it, and its
/// width says nothing about how many digits it holds. A 6 pt digit scanned at 150 dpi is about
/// 9 px tall, Arabic-Indic «٠» about half that.
const MIN_GLYPH_H: u32 = 5;

/// Height of the ink with the padding off.
fn ink_height(ink: [u32; 4]) -> u32 {
    ink[3].saturating_sub(2 * INK_PAD)
}

/// How many digit widths the cell's ink spans.
fn ink_glyphs(ink: [u32; 4]) -> Option<f32> {
    let (w, h) = (ink[2].saturating_sub(2 * INK_PAD), ink_height(ink));
    (h >= MIN_GLYPH_H).then(|| w as f32 / (GLYPH_W * h as f32))
}

/// A zero printed with its decimals ("0.00", "-0.000", "٠٫٠٠"): a lone 0, one decimal mark, only zeros.
fn printed_zero(raw: &str) -> bool {
    let s: Vec<char> = raw.trim().trim_start_matches(['-', '\u{2212}']).chars().collect();
    let zero = |c: &char| digit_value(*c).is_some_and(|(v, _)| v == 0);
    s.len() >= 3 && zero(&s[0]) && matches!(s[1], '.' | ',' | '\u{066B}') && s[2..].iter().all(zero)
}

/// An OCR amount that is only a fragment: value 0 (all its digits are zeros) or one lone digit,
/// with ink wider than that reading can fill. A lone digit or a bare zero fills at most two digit
/// widths; a zero printed with its decimals one width per character, plus one.
fn zero_fragment(raw: &str, ink: [u32; 4], rules: CurrencyRules) -> bool {
    let Ok(a) = parse_amount(raw, rules) else { return false };
    if !(a.money.is_zero() || digits(raw).len() == 1) {
        return false;
    }
    let room = if printed_zero(raw) { raw.trim().chars().count() as f32 + 1.0 } else { 2.0 };
    ink_glyphs(ink).is_some_and(|g| g > room)
}

/// A read that starts with a zero its value ignores: a zero followed by another digit before any
/// separator (after spaces, direction marks and a sign). «٠٫٥٠٠» and "0.50" do not.
fn leading_zero(raw: &str) -> bool {
    let s: Vec<char> = raw.chars().filter(|c| !c.is_whitespace() && !is_bidi_mark(*c)).collect();
    let s = s.iter().position(|c| !matches!(c, '-' | '\u{2212}' | '+' | '(')).map_or(&s[..0], |i| &s[i..]);
    let zero = |c: &char| digit_value(*c).is_some_and(|(v, _)| v == 0);
    s.len() >= 2 && zero(&s[0]) && digit_value(s[1]).is_some()
}

/// Digits only, as ASCII (so "١٢٣" and "123" agree; separators are ignored).
fn digits(s: &str) -> String {
    s.chars().filter_map(digit_value).map(|(d, _)| char::from(b'0' + d)).collect()
}

fn same(role: Role, a: &str, b: &str, rules: CurrencyRules) -> bool {
    if role.is_money() {
        match (parse_amount(a, rules), parse_amount(b, rules)) {
            (Ok(x), Ok(y)) => x.money.same_value(y.money),
            (Err(_), Err(_)) => digits(a) == digits(b),
            _ => false,
        }
    } else {
        digits(a) == digits(b) && !digits(a).is_empty() || a.trim() == b.trim()
    }
}

/// Characters at positions where the two digit strings differ (for the monospace hint).
fn confusable(a: &str, b: &str) -> Vec<String> {
    let (x, y): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if x.len() != y.len() {
        return vec![];
    }
    let mut v: Vec<String> = Vec::new();
    for (p, q) in x.iter().zip(&y) {
        if p != q {
            for c in [p, q] {
                if !v.contains(&c.to_string()) {
                    v.push(c.to_string());
                }
            }
        }
    }
    v
}

impl Check for Agreement {
    fn id(&self) -> &'static str {
        "agreement"
    }
    fn reasons(&self) -> &'static [Reason] {
        REASONS
    }
    fn run(&self, doc: &Document) -> Vec<Flag> {
        let mut out = Vec::new();
        let roles = [Role::Amount, Role::Debit, Role::Credit, Role::Balance, Role::Serial, Role::Date];
        for v in cells_with(&doc.tables, &roles) {
            let online = |r: &&model::Read| r.reader.starts_with("online-");
            let online_reads: Vec<&model::Read> = v.cell.reads.iter().filter(online).collect();
            let reads: Vec<&model::Read> = v.cell.reads.iter().filter(|r| !online(r)).collect();
            if reads.is_empty() || reads.iter().any(|r| is_text_layer(&r.reader)) {
                continue;
            }
            if v.cell.raw.trim().is_empty() && reads.iter().all(|r| r.raw.trim().is_empty()) {
                continue;
            }
            let rules = CurrencyRules::for_code(v.column.cur.as_deref());
            let f = |k: &str| Flag::new("agreement", k).at(&v.cref()).crop(v.cell.crop_ref.as_ref());
            let first = reads[0];
            if let Some(other) = reads[1..].iter().find(|r| !same(v.column.role, &first.raw, &r.raw, rules)) {
                let mut fl = f("agr_disagree").arg("a", &first.raw).arg("b", &other.raw);
                fl.confusable = confusable(&first.raw, &other.raw);
                out.push(fl);
                continue;
            }
            // Agreed, or one read accepted alone: the reading can still be a fragment of a degraded
            // amount, or carry a zero no amount is printed with. One flag says it: a zero value
            // (all zeros) is the fragment's.
            let money = v.column.role.is_money() && v.cell.fix.is_none();
            let fragment = money && v.cell.ink.is_some_and(|ink| zero_fragment(&v.cell.raw, ink, rules));
            let nonzero = parse_amount(&v.cell.raw, rules).is_ok_and(|a| !a.money.is_zero());
            let zero_led = if money && !fragment && nonzero { reads.iter().find(|r| leading_zero(&r.raw)) } else { None };
            let accepted_flag = |out: &mut Vec<Flag>| {
                if fragment {
                    out.push(f("agr_zero_fragment").arg("a", &v.cell.raw).warn());
                } else if let Some(r) = zero_led {
                    out.push(f("agr_leading_zero").arg("a", &r.raw).warn());
                }
            };
            if reads.len() >= 2 || online_reads.iter().any(|r| same(v.column.role, &first.raw, &r.raw, rules)) {
                accepted_flag(&mut out);
                continue;
            }
            let needs_two = v.column.role.is_money() && v.table.shape != Shape::Balance;
            if needs_two {
                out.push(f("agr_single").arg("a", &first.raw));
            } else if first.p_min < TAU {
                out.push(f("agr_low_conf").arg("a", &first.raw));
            } else {
                accepted_flag(&mut out);
            }
        }
        // Ink that no reader read: every OCR read empty, or no read at all (the readers failed).
        for v in cells_with(&doc.tables, &INKED_ROLES) {
            let c = v.cell;
            let read = |r: &model::Read| is_text_layer(&r.reader) || !r.raw.trim().is_empty();
            let inked = c.ink.is_some_and(|ink| ink_height(ink) >= MIN_GLYPH_H);
            if !inked || c.fix.is_some() || !c.raw.trim().is_empty() || c.reads.iter().any(read) {
                continue;
            }
            out.push(Flag::new("agreement", "agr_ink_unread").at(&v.cref()).crop(c.crop_ref.as_ref()).warn());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::Read;
    use model::build::{doc, table};

    fn rd(reader: &str, raw: &str, p: f32) -> Read {
        Read { reader: reader.into(), raw: raw.into(), p_min: p, alts: vec![] }
    }

    #[test]
    fn rules() {
        let mut t = table("t0", Shape::TotalsOnly, &[("a", Role::Amount)], &[&["1,000"], &["350"], &["70"], &["9"]]);
        t.rows[0].cells[0].reads = vec![rd("A", "1,000", 0.99), rd("B", "1000", 0.95)];
        t.rows[1].cells[0].reads = vec![rd("A", "350", 0.99), rd("B", "250", 0.95)];
        t.rows[2].cells[0].reads = vec![rd("A", "70", 0.99)];
        t.rows[3].cells[0].reads = vec![rd("text-layer", "9", 1.0)];
        let f = Agreement.run(&doc(vec![t]));
        let got: Vec<_> = f.iter().map(|f| (f.cell.clone().unwrap(), f.reason.clone())).collect();
        assert_eq!(got, vec![("t0/r1/a".into(), "agr_disagree".into()), ("t0/r2/a".into(), "agr_single".into())]);
        assert_eq!(f[0].confusable, vec!["3", "2"]);
    }

    /// Western digits and marks → Arabic-Indic, as the Indic readers return them.
    fn indic(s: &str) -> String {
        s.chars()
            .map(|c| match c {
                '0'..='9' => char::from_u32(0x0660 + (c as u32 - '0' as u32)).unwrap_or(c),
                ',' => '\u{066C}',
                '.' => '\u{066B}',
                c => c,
            })
            .collect()
    }

    /// The ink box `layout::tight_ink` gives for `printed` at font size `px`: digits about 0.7 px
    /// tall and 0.55 px wide, a separator half a digit, 3 px of padding on each side.
    fn ink_of(printed: &str, px: f32) -> [u32; 4] {
        let n: f32 = printed.chars().map(|c| if c.is_ascii_digit() || c == '-' { 1.0 } else { 0.5 }).sum();
        [10, 5, (n * 0.55 * px) as u32 + 6, (0.7 * px) as u32 + 6]
    }

    /// One OCR cell read by both Indic readers, in a one-row table of `role`.
    fn one_cell(role: Role, a: &str, b: &str, ink: Option<[u32; 4]>) -> Vec<String> {
        let mut t = table("t0", Shape::Balance, &[("c", role)], &[&[""]]);
        let c = &mut t.rows[0].cells[0];
        c.raw = a.into();
        c.reads = vec![rd("indic-crnn@v1", a, 0.9), rd("indic-knn@v1", b, 0.8)];
        c.ink = ink;
        Agreement.run(&doc(vec![t])).into_iter().map(|f| f.reason).collect()
    }

    fn user_fix() -> model::Fix {
        model::Fix { original: String::new(), value: model::Value::Text { s: String::new() }, raw: String::new(), reason: "x".into(), by: model::FixBy::User }
    }

    #[test]
    fn ink_that_no_reader_read_is_flagged_in_every_numeric_role() {
        let ink = Some([4, 4, 60, 24]);
        for role in INKED_ROLES {
            assert_eq!(one_cell(role, "", "", ink), vec!["agr_ink_unread"], "{role:?}");
        }
        assert!(one_cell(Role::Details, "", "", ink).is_empty(), "text columns are not asked about");
        // The readers failed (no read at all) on an inked cell: still a question.
        let mut t = table("t0", Shape::Balance, &[("d", Role::Debit)], &[&[""]]);
        t.rows[0].cells[0].ink = ink;
        let f = Agreement.run(&doc(vec![t]));
        assert_eq!(f.len(), 1);
        assert_eq!((f[0].reason.as_str(), f[0].severity.clone(), f[0].cell.as_deref()), ("agr_ink_unread", model::Severity::Warn, Some("t0/r0/d")));
    }

    #[test]
    fn a_blank_cell_a_speck_and_a_text_layer_cell_stay_quiet() {
        assert!(one_cell(Role::Debit, "", "", None).is_empty(), "no ink: a blank cell");
        assert!(one_cell(Role::Debit, "", "", Some([30, 10, 9, 9])).is_empty(), "a 3 px speck");
        assert!(one_cell(Role::Date, "", "", Some([0, 0, 57, 8])).is_empty(), "a 2 px stroke");
        assert_eq!(one_cell(Role::Debit, "", "", Some([30, 10, 9, 11])), vec!["agr_ink_unread"], "5 px of ink");
        let mut t = table("t0", Shape::Balance, &[("d", Role::Debit)], &[&[""]]);
        t.rows[0].cells[0].reads = vec![rd("text-layer-ink", "", 0.0)];
        t.rows[0].cells[0].ink = Some([4, 4, 60, 24]);
        assert!(Agreement.run(&doc(vec![t])).is_empty(), "text layers are the number check's");
        // A cell the user decided is theirs.
        let mut t = table("t0", Shape::Balance, &[("d", Role::Debit)], &[&[""]]);
        t.rows[0].cells[0].ink = Some([4, 4, 60, 24]);
        t.rows[0].cells[0].fix = Some(user_fix());
        assert!(Agreement.run(&doc(vec![t])).is_empty());
    }

    /// The fragment cells of the INDIC_APP_V5 silent-cell diagnosis (truth, font px, both reads),
    /// replayed with an ink box made from the printed truth. Evidence for the rule, not thresholds.
    #[test]
    fn zero_fragments_of_the_diagnosis_are_flagged() {
        let cells = [
            ("8,751", 31.0, "0", "0"),
            ("233,787", 33.0, "2", "2"),
            ("15,000", 52.0, "0", "-000"),
            ("15,000", 52.0, "0000", "-000"),
            ("1,959", 42.0, "-0", "0-"),
            ("1,959", 42.0, "0", "0-"),
            ("594,500", 33.0, "-000", "-0000"),
            ("9,217", 28.0, "00", "-00"),
            ("12,178", 25.0, "0", "00"),
            ("747.917", 31.0, "00", "000"),
            ("-814428484", 28.0, "0", "000,000"),
            ("768,039", 33.0, "0", "0-"),
        ];
        for (truth, px, a, b) in cells {
            let got = one_cell(Role::Amount, &indic(a), &indic(b), Some(ink_of(truth, px)));
            assert!(got.contains(&"agr_zero_fragment".to_string()), "{truth} read {a} / {b}: {got:?}");
        }
        // The same reads with no ink recorded (a text layer, an older document): nothing to compare.
        assert!(one_cell(Role::Amount, &indic("0"), &indic("0"), None).is_empty());
    }

    #[test]
    fn narrow_and_printed_zeros_stay_quiet() {
        for (printed, px) in [("0", 30.0), ("0", 60.0), ("0.00", 30.0), ("0.000", 40.0), ("-0.000", 25.0)] {
            let r = indic(printed);
            assert!(one_cell(Role::Debit, &r, &r, Some(ink_of(printed, px))).is_empty(), "{printed}");
            assert!(one_cell(Role::Amount, printed, printed, Some(ink_of(printed, px))).is_empty(), "{printed} (Western)");
        }
        // «٠» alone: a small diamond, about as wide as it is tall.
        assert!(one_cell(Role::Credit, "٠", "٠", Some([20, 8, 16, 16])).is_empty());
        // A lone real digit in a narrow cell, and a whole amount in a wide one.
        assert!(one_cell(Role::Amount, "٥", "٥", Some(ink_of("5", 30.0))).is_empty());
        assert!(one_cell(Role::Amount, &indic("8,751"), &indic("8,751"), Some(ink_of("8,751", 31.0))).is_empty());
        // A dash: its ink is a stroke, too thin to say how many digits it holds.
        assert!(one_cell(Role::Amount, "٠", "٠", Some([20, 20, 30, 8])).is_empty());
        // Not money: a serial "0" is not this rule's; nor a cell the user decided.
        assert!(one_cell(Role::Serial, "٠", "٠", Some(ink_of("8,751", 31.0))).is_empty());
        let mut t = table("t0", Shape::Balance, &[("d", Role::Debit)], &[&["٠"]]);
        t.rows[0].cells[0].reads = vec![rd("indic-crnn@v1", "٠", 0.9), rd("indic-knn@v1", "٠", 0.8)];
        t.rows[0].cells[0].ink = Some(ink_of("8,751", 31.0));
        t.rows[0].cells[0].fix = Some(user_fix());
        assert!(Agreement.run(&doc(vec![t])).is_empty());
    }

    /// The leading-zero reads the diagnosis and sel4 found: -3808 read «٠٨٠٨» / «٨٠٨» (the minus
    /// read as a zero, the sign lost), 558,549 read «٠٥٥٨٫٥٤٩» / «٥٥٨٫٥٤٩», 542,250 read
    /// «٠٥٤٢٫٢٥٠» / «٥٤٢٫٢٥٠».
    #[test]
    fn a_zero_the_value_ignores_is_flagged() {
        let wide = Some(ink_of("-3808", 30.0));
        for (a, b) in [("٠٨٠٨", "٨٠٨"), ("٠٥٥٨٫٥٤٩", "٥٥٨٫٥٤٩"), ("٠٥٤٢٫٢٥٠", "٥٤٢٫٢٥٠"), ("0808", "0808"), ("-٠٨٠٨", "-٨٠٨")]
        {
            assert_eq!(one_cell(Role::Amount, a, b, wide), vec!["agr_leading_zero"], "{a} / {b}");
            assert_eq!(one_cell(Role::Debit, a, b, None), vec!["agr_leading_zero"], "{a} / {b}, no ink recorded");
        }
        // Only the second reader shows the zero: the cell's text is clean, the reading is not.
        assert_eq!(one_cell(Role::Credit, "٨٠٨", "٠٨٠٨", None), vec!["agr_leading_zero"]);
        let mut t = table("t0", Shape::Balance, &[("d", Role::Debit)], &[&["٠٨٠٨"]]);
        t.rows[0].cells[0].reads = vec![rd("indic-crnn@v1", "٠٨٠٨", 0.95)];
        let f: Vec<_> = Agreement.run(&doc(vec![t])).into_iter().map(|f| (f.reason, f.severity, f.args["a"].clone())).collect();
        assert_eq!(f, vec![("agr_leading_zero".to_string(), model::Severity::Warn, "٠٨٠٨".to_string())], "one read accepted alone");
    }

    #[test]
    fn amounts_under_one_serials_dates_and_decided_cells_keep_their_zero() {
        for r in ["٠٫٥٠٠", "٠٬٥٠٠", "0.50", "-0.25", "٠٫٠٥", "٨٠٨", "1,008", "10.05"] {
            assert!(one_cell(Role::Amount, r, r, None).is_empty(), "{r}");
        }
        assert!(one_cell(Role::Serial, "٠٠١٢٣", "٠٠١٢٣", None).is_empty(), "serial");
        assert!(one_cell(Role::Date, "٠٥/٠٣/٢٠٢٤", "٠٥/٠٣/٢٠٢٤", None).is_empty(), "date");
        // A zero value is the fragment rule's, never both.
        assert_eq!(one_cell(Role::Amount, "٠٠", "-٠٠", Some(ink_of("9,217", 28.0))), vec!["agr_zero_fragment"]);
        assert!(one_cell(Role::Amount, "٠٠", "٠٠", None).is_empty(), "zeros only, no ink: nothing to say");
        let mut t = table("t0", Shape::Balance, &[("d", Role::Debit)], &[&["٠٨٠٨"]]);
        t.rows[0].cells[0].reads = vec![rd("indic-crnn@v1", "٠٨٠٨", 0.9), rd("indic-knn@v1", "٨٠٨", 0.8)];
        t.rows[0].cells[0].fix = Some(user_fix());
        assert!(Agreement.run(&doc(vec![t])).is_empty(), "decided");
        let mut t = table("t0", Shape::Balance, &[("d", Role::Debit)], &[&["0808"]]);
        t.rows[0].cells[0].reads = vec![rd("text-layer", "0808", 1.0)];
        assert!(Agreement.run(&doc(vec![t])).is_empty(), "text layer");
        // Readers that disagree are already flagged once.
        assert_eq!(one_cell(Role::Amount, "٠٨٠٨", "٣٨٠٨", None), vec!["agr_disagree"]);
    }

    #[test]
    fn a_zero_fragment_read_by_one_reader_alone_is_flagged_when_accepted() {
        // A balance table accepts one confident read of a debit; a fragment still is not one.
        let mut t = table("t0", Shape::Balance, &[("d", Role::Debit)], &[&["٠"]]);
        t.rows[0].cells[0].reads = vec![rd("indic-crnn@v1", "٠", 0.95)];
        t.rows[0].cells[0].ink = Some(ink_of("8,751", 31.0));
        let f: Vec<_> = Agreement.run(&doc(vec![t])).into_iter().map(|f| (f.reason, f.severity)).collect();
        assert_eq!(f, vec![("agr_zero_fragment".to_string(), model::Severity::Warn)]);
    }
}
