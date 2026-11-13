//! Owner-eval, worker side (CLAUDE.md "Owner-eval exception"; contract in `model::owner_eval`).
//!
//! One text-layer PDF in, [`OwnerEvalCounters`] out: the page's own text layer is the truth, the
//! same pages read with the deployed OCR readers (`pipeline::Stream::force_ocr`) are compared with
//! it. Nothing leaves but counts in fixed categories: no string, value, name or identifier from
//! the document, and errors are fixed codes.
//!
//! **Usable truth.** A page is used only when all of these hold on the text-layer document:
//! - the page was read from its text layer (text-layer resolution, text order kept: the existing
//!   `pipe_text_order` rule did not send it to OCR);
//! - every cell on it is Unicode-sane (no U+FFFD, no private-use or control characters) and no
//!   number on it was drawn as a picture (`text-layer-ink`);
//! - at least one table has rows on it, and every such table reconciles: a printed total or a
//!   running balance (`shape` is not `no_total`) and `model::table_diff` is exactly 0 (the
//!   difference «متّسق» needs);
//! - no open error flag is on any of its rows.
//!
//! Every other page counts in `pages_gt_unusable`.
//!
//! **Matching.** Cells are matched by (page, table index, row on that page, column) when the OCR
//! table at the same index has the same column roles and the same number of rows on the page.
//! When it does not, every truth cell of that table on that page counts as a wrong `missing` cell
//! (engine `other`), silent when the OCR document has no open flag on that page. Cells empty in
//! both readings are skipped.
//!
//! **Per cell.** Field type from the column role (money roles and quantity → amount; details and
//! other → text, unless the truth value is a number, a date or an integer). Digit script from the
//! truth text. Engine family from the OCR cell's first read (the one that gave its value):
//! `indic-*` → indic; in a text column `ppocr*` → text; in a number column `ppocr-v6s*` → num_a,
//! `ppocr-v5ar*` → num_b; anything else (no read, text layer, other readers) → other.
//! Wrong: numbers, dates and serials by parsed value (the pipeline's numparse values: money by
//! value whatever the scale, dates by ISO date and calendar, integers by value); a truth cell that
//! did not parse as its kind, and text, by the text after normalisation (bidi marks and tatweel
//! removed, spaces collapsed). Silent: wrong, and no open flag on that cell's row in the OCR
//! document. CER: Levenshtein distance of the normalised texts over the truth's characters.
//! Digit confusion: digits (٠-٩ and ۰-۹ as 0-9) of truth and OCR aligned by edit distance; each
//! aligned pair (match or substitution) counts once, in every compared cell.
//!
//! **Error category** of a wrong cell, first rule that applies:
//! 1. `missing`: the OCR cell is empty;
//! 2. `script_mix`: both have digits and their digit scripts differ;
//! 3. the truth has digits and both digit sequences are equal: `sign_or_dr_cr` when the money
//!    values differ only in sign or the sign markers (`-` `−` `(` `)` `cr` `dr`) differ, else
//!    `separator`;
//! 4. the truth has digits and the digit alignment has only substitutions: `digit_substitution`;
//!    only deletions: `digit_dropped`; only insertions: `digit_added`;
//! 5. `other`.

use std::collections::BTreeMap;
use std::path::Path;

use model::owner_eval::{DigitScript, EngineFamily, ErrorCategory, FieldType, OwnerEvalCounters, SliceCounters};
use model::{Cell, Document, Role, Table, Value};

use crate::Request;

/// Longest text compared per cell (characters); longer cells are cut, keeping the work bounded.
const MAX_CELL_CHARS: usize = 512;

/// Every error code owner-eval can answer with (worker and parent).
pub const CODES: &[&str] =
    &["password", "unsupported", "corrupt", "too_big", "no_pdfium", "internal", "no_engine", "no_vc_runtime", "timeout", "cancelled", "sandbox"];

/// A code from the worker, as one of [`CODES`] (anything else is `internal`).
pub fn fixed_code(code: &str) -> &'static str {
    CODES.iter().copied().find(|c| *c == code).unwrap_or("internal")
}

fn input_code(e: pdf::InputError) -> &'static str {
    match e {
        pdf::InputError::NoPdfium(_) => "no_pdfium",
        pdf::InputError::Password => "password",
        pdf::InputError::Corrupt(_) => "corrupt",
        pdf::InputError::TooBig => "too_big",
        pdf::InputError::Unsupported => "unsupported",
    }
}

/// Read the whole PDF into a document, from its text layer or (`force_ocr`) with the OCR readers.
fn read_doc(bytes: &[u8], req: &Request, lib_dir: &Path, force_ocr: bool) -> Result<Document, &'static str> {
    let mut reader = pdf::Reader::open(bytes, req.password.as_deref(), lib_dir).map_err(input_code)?;
    let pages = reader.pages();
    let mut stream = pipeline::Stream::new(req.mode);
    if force_ocr {
        stream = stream.force_ocr();
    }
    loop {
        let batch = reader.next_batch(pdf::BatchLimit::DEFAULT).map_err(input_code)?;
        if batch.is_empty() {
            break;
        }
        stream.push(&batch, &|_| ()).map_err(|_| "internal")?;
    }
    let source = model::Source { sha256: crate::sha256_hex(bytes), kind: reader.kind(), pages, locked: reader.locked(), name: None };
    let (doc, _) = stream.finish(&pipeline::Options { mode: req.mode, source });
    if doc.pages.len() != pages as usize {
        return Err("internal");
    }
    Ok(doc)
}

/// The owner-eval of one PDF. `on_start` gets the page count first (the parent's time limit).
pub fn run(bytes: &[u8], req: &Request, lib_dir: &Path, on_start: &mut dyn FnMut(u32)) -> Result<OwnerEvalCounters, &'static str> {
    if pdf::sniff(bytes) != Some("pdf") {
        return Err("unsupported");
    }
    let truth = read_doc(bytes, req, lib_dir, false)?;
    on_start(truth.pages.len() as u32);
    let ocr = read_doc(bytes, req, lib_dir, true)?;
    if ocr.flags.iter().any(|f| f.reason == "pipe_engine_missing") {
        return Err(crate::engine_missing_code(ocr_common::vc_runtime_missing()));
    }
    Ok(compare(&truth, &ocr))
}

/// Count the text-layer document against the forced-OCR one (pure; see the module docs).
pub fn compare(truth: &Document, ocr: &Document) -> OwnerEvalCounters {
    let mut acc = Acc::default();
    let pages = truth.pages.len() as u32;
    acc.out.pages_seen = u64::from(pages);
    for i in 0..pages {
        if !page_usable(truth, i) {
            acc.out.pages_gt_unusable += 1;
            continue;
        }
        acc.out.pages_used += 1;
        for (ti, t) in truth.tables.iter().enumerate() {
            let rows: Vec<&model::Row> = t.rows.iter().filter(|r| r.page == i).collect();
            if rows.is_empty() {
                continue;
            }
            let o = ocr.tables.get(ti);
            let orows: Vec<&model::Row> = o.map(|o| o.rows.iter().filter(|r| r.page == i).collect()).unwrap_or_default();
            let same_shape = o.is_some_and(|o| {
                o.columns.len() == t.columns.len() && o.columns.iter().zip(&t.columns).all(|(a, b)| a.role == b.role) && orows.len() == rows.len()
            });
            match o {
                Some(o) if same_shape => {
                    for (r, orow) in rows.iter().zip(&orows) {
                        let flagged = row_flagged(ocr, &o.id, &orow.id);
                        for (k, col) in t.columns.iter().enumerate() {
                            let (Some(tc), Some(oc)) = (r.cell(&col.key), orow.cell(&o.columns[k].key)) else { continue };
                            acc.cell(col.role, tc, Some(oc), flagged);
                        }
                    }
                }
                _ => {
                    let flagged = page_flagged(ocr, i);
                    for r in &rows {
                        for col in &t.columns {
                            if let Some(tc) = r.cell(&col.key) {
                                acc.cell(col.role, tc, None, flagged);
                            }
                        }
                    }
                }
            }
        }
    }
    acc.finish()
}

fn sane_text(s: &str) -> bool {
    !s.chars().any(|c| {
        c == '\u{FFFD}'
            || (c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
            || ('\u{E000}'..='\u{F8FF}').contains(&c)
            || ('\u{F0000}'..='\u{10FFFF}').contains(&c)
    })
}

fn page_usable(doc: &Document, i: u32) -> bool {
    let Some(p) = doc.pages.get(i as usize) else { return false };
    if p.i != i || p.dpi != pdf::TEXT_DPI || !p.text_order.as_ref().is_some_and(|t| !t.fallback_ocr) {
        return false;
    }
    let mut any = false;
    for t in &doc.tables {
        let rows: Vec<&model::Row> = t.rows.iter().filter(|r| r.page == i).collect();
        if rows.is_empty() {
            continue;
        }
        any = true;
        if t.shape == model::Shape::NoTotal || !model::table_diff(t).is_some_and(|d| d.is_zero()) {
            return false;
        }
        let bad_cell = |c: &Cell| !sane_text(&c.raw) || c.reads.first().is_some_and(|r| r.reader == "text-layer-ink");
        if rows.iter().any(|r| r.cells.iter().any(bad_cell)) {
            return false;
        }
        let open_error = doc.flags.iter().any(|f| {
            f.is_open()
                && f.severity == model::Severity::Error
                && f.cell_ref().is_some_and(|c| c.table == t.id && rows.iter().any(|r| r.id == c.row))
        });
        if open_error {
            return false;
        }
    }
    any
}

fn row_flagged(doc: &Document, table: &str, row: &str) -> bool {
    doc.flags.iter().any(|f| f.is_open() && f.cell_ref().is_some_and(|c| c.table == table && c.row == row))
}

fn page_flagged(doc: &Document, i: u32) -> bool {
    let on_page = |t: &Table, row: &str| t.rows.iter().any(|r| r.id == row && r.page == i);
    doc.flags.iter().any(|f| {
        f.is_open()
            && (f.crop_ref.as_ref().is_some_and(|c| c.page == i)
                || f.cell_ref().is_some_and(|c| doc.table(&c.table).is_some_and(|t| on_page(t, &c.row))))
    })
}

#[derive(Default)]
struct Acc {
    out: OwnerEvalCounters,
    slices: BTreeMap<(DigitScript, FieldType, EngineFamily), SliceCounters>,
}

impl Acc {
    /// One truth cell against its OCR cell (`None`: no matching table).
    fn cell(&mut self, role: Role, truth: &Cell, ocr: Option<&Cell>, flagged: bool) {
        let t = normalise(&truth.raw);
        let o = ocr.map(|c| normalise(&c.raw)).unwrap_or_default();
        if t.is_empty() && o.is_empty() {
            return;
        }
        let field = field_type(role, truth.value.as_ref());
        let script = script_of(&t);
        let engine = ocr.map_or(EngineFamily::Other, |c| engine_family(role, c));
        let wrong = match ocr {
            None => true,
            Some(oc) => differs(field, truth, oc, &t, &o),
        };
        let (tc, oc): (Vec<char>, Vec<char>) = (t.chars().collect(), o.chars().collect());
        let ops = align(&digits(&t), &digits(&o));
        for op in &ops {
            if let Op::Match(a, b) | Op::Sub(a, b) = *op {
                self.out.digit_confusion[a as usize][b as usize] += 1;
            }
        }
        let s = self.slices.entry((script, field, engine)).or_default();
        s.cells += 1;
        s.chars += tc.len() as u64;
        s.char_errors += levenshtein(&tc, &oc) as u64;
        if wrong {
            s.wrong += 1;
            s.silent += u64::from(!flagged);
            s.errors[category(&t, &o, truth, ocr, &ops) as usize] += 1;
        }
    }

    fn finish(mut self) -> OwnerEvalCounters {
        self.out.slices = self.slices.into_iter().map(|((a, b, c), s)| (a, b, c, s)).collect();
        self.out
    }
}

fn normalise(s: &str) -> String {
    let kept: String = s
        .chars()
        .filter(|c| !matches!(c, '\u{200E}' | '\u{200F}' | '\u{061C}' | '\u{0640}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'))
        .take(MAX_CELL_CHARS)
        .collect();
    kept.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn field_type(role: Role, truth: Option<&Value>) -> FieldType {
    match role {
        Role::Serial => FieldType::Serial,
        Role::Date => FieldType::Date,
        Role::Details | Role::Other => match truth {
            Some(Value::Money { .. }) => FieldType::Amount,
            Some(Value::Date { .. }) => FieldType::Date,
            Some(Value::Int { .. }) => FieldType::Serial,
            _ => FieldType::Text,
        },
        Role::Debit | Role::Credit | Role::Amount | Role::Balance | Role::Quantity | Role::UnitPrice | Role::Tax => FieldType::Amount,
    }
}

/// A digit's value: ASCII, Arabic-Indic (٠-٩) and Eastern Arabic-Indic (۰-۹).
fn digit(c: char) -> Option<(u8, bool)> {
    match c {
        '0'..='9' => Some((c as u8 - b'0', false)),
        '\u{0660}'..='\u{0669}' => Some(((c as u32 - 0x0660) as u8, true)),
        '\u{06F0}'..='\u{06F9}' => Some(((c as u32 - 0x06F0) as u8, true)),
        _ => None,
    }
}

fn digits(s: &str) -> Vec<u8> {
    s.chars().filter_map(digit).map(|d| d.0).collect()
}

fn script_of(s: &str) -> DigitScript {
    let (mut w, mut i) = (false, false);
    for (_, indic) in s.chars().filter_map(digit) {
        if indic { i = true } else { w = true }
    }
    match (w, i) {
        (true, true) => DigitScript::Mixed,
        (true, false) => DigitScript::Western,
        (false, true) => DigitScript::Indic,
        (false, false) => DigitScript::None,
    }
}

fn engine_family(role: Role, c: &Cell) -> EngineFamily {
    let Some(r) = c.reads.first() else { return EngineFamily::Other };
    let id = r.reader.as_str();
    if id.starts_with("indic-") {
        EngineFamily::Indic
    } else if matches!(role, Role::Details | Role::Other) {
        if id.starts_with("ppocr") { EngineFamily::Text } else { EngineFamily::Other }
    } else if id.starts_with("ppocr-v6s") {
        EngineFamily::NumA
    } else if id.starts_with("ppocr-v5ar") {
        EngineFamily::NumB
    } else {
        EngineFamily::Other
    }
}

/// Whether the OCR cell is wrong (see the module docs).
fn differs(field: FieldType, truth: &Cell, ocr: &Cell, t: &str, o: &str) -> bool {
    match (field, truth.value.as_ref()) {
        (FieldType::Amount, Some(tv @ Value::Money { .. })) => match (tv.money(), ocr.value.as_ref().and_then(Value::money)) {
            (Some(a), Some(b)) => !a.same_value(b),
            _ => true,
        },
        (FieldType::Date, Some(Value::Date { iso, cal })) => !matches!(&ocr.value, Some(Value::Date { iso: i2, cal: c2 }) if i2 == iso && c2 == cal),
        (FieldType::Serial, Some(Value::Int { v })) => !matches!(&ocr.value, Some(Value::Int { v: v2 }) if v2.trim_start_matches('0') == v.trim_start_matches('0')),
        _ => t != o,
    }
}

fn sign_markers(s: &str) -> (bool, bool, bool, bool) {
    let l = s.to_lowercase();
    (l.contains(['-', '\u{2212}']), l.contains(['(', ')']), l.contains("cr"), l.contains("dr"))
}

fn category(t: &str, o: &str, truth: &Cell, ocr: Option<&Cell>, ops: &[Op]) -> ErrorCategory {
    if o.is_empty() {
        return ErrorCategory::Missing;
    }
    let (ts, os) = (script_of(t), script_of(o));
    if ts != DigitScript::None && os != DigitScript::None && ts != os {
        return ErrorCategory::ScriptMix;
    }
    if ts == DigitScript::None {
        return ErrorCategory::Other;
    }
    if digits(t) == digits(o) {
        let money = |c: Option<&Cell>| c.and_then(|c| c.value.as_ref()).and_then(Value::money);
        let flipped = match (money(Some(truth)), money(ocr)) {
            (Some(a), Some(b)) => (a.minor < 0) != (b.minor < 0) && a.same_value(model::Money::new(-b.minor, b.scale)),
            _ => false,
        };
        return if flipped || sign_markers(t) != sign_markers(o) { ErrorCategory::SignOrDrCr } else { ErrorCategory::Separator };
    }
    let (mut sub, mut del, mut ins) = (false, false, false);
    for op in ops {
        match op {
            Op::Sub(..) => sub = true,
            Op::Del(_) => del = true,
            Op::Ins(_) => ins = true,
            Op::Match(..) => {}
        }
    }
    match (sub, del, ins) {
        (true, false, false) => ErrorCategory::DigitSubstitution,
        (false, true, false) => ErrorCategory::DigitDropped,
        (false, false, true) => ErrorCategory::DigitAdded,
        _ => ErrorCategory::Other,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Match(u8, u8),
    Sub(u8, u8),
    /// A truth digit the OCR reading does not have.
    Del(u8),
    /// A digit only the OCR reading has.
    Ins(u8),
}

/// Edit-distance alignment of two digit sequences (ties: match/substitution, then deletion).
fn align(a: &[u8], b: &[u8]) -> Vec<Op> {
    let (n, m) = (a.len(), b.len());
    let mut d = vec![vec![0usize; m + 1]; n + 1];
    for i in 0..=n {
        d[i][0] = i;
    }
    for j in 0..=m {
        d[0][j] = j;
    }
    for i in 1..=n {
        for j in 1..=m {
            let sub = d[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]);
            d[i][j] = sub.min(d[i - 1][j] + 1).min(d[i][j - 1] + 1);
        }
    }
    let (mut i, mut j, mut ops) = (n, m, Vec::new());
    while i > 0 || j > 0 {
        if i > 0 && j > 0 && d[i][j] == d[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]) {
            ops.push(if a[i - 1] == b[j - 1] { Op::Match(a[i - 1], b[j - 1]) } else { Op::Sub(a[i - 1], b[j - 1]) });
            (i, j) = (i - 1, j - 1);
        } else if i > 0 && d[i][j] == d[i - 1][j] + 1 {
            ops.push(Op::Del(a[i - 1]));
            i -= 1;
        } else {
            ops.push(Op::Ins(b[j - 1]));
            j -= 1;
        }
    }
    ops.reverse();
    ops
}

fn levenshtein(a: &[char], b: &[char]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, y) in b.iter().enumerate() {
            cur[j + 1] = (prev[j] + usize::from(x != y)).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        prev = cur;
    }
    prev[b.len()]
}

/// Parent side: counters from a hostile worker must add up before they are used.
pub fn plausible(c: &OwnerEvalCounters, max_pages: u32) -> bool {
    let mut keys = std::collections::BTreeSet::new();
    let slices_ok = c.slices.iter().all(|(a, b, e, s)| {
        keys.insert((*a, *b, *e))
            && s.cells > 0
            && s.wrong <= s.cells
            && s.silent <= s.wrong
            && s.errors.iter().try_fold(0u64, |x, y| x.checked_add(*y)) == Some(s.wrong)
    });
    slices_ok && c.pages_used.checked_add(c.pages_gt_unusable) == Some(c.pages_seen) && c.pages_seen <= u64::from(max_pages)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(raw: &str, value: Option<Value>, reader: &str) -> Cell {
        let reads = if reader.is_empty() { vec![] } else { vec![model::Read { reader: reader.into(), raw: raw.into(), p_min: 0.99, alts: vec![] }] };
        Cell { col: "amount".into(), raw: raw.into(), value, crop_ref: None, reads, fix: None }
    }
    fn money(minor: i128) -> Option<Value> {
        Some(Value::Money { minor: minor.to_string(), scale: 2 })
    }
    fn cat(t: (&str, i128), o: (&str, i128)) -> ErrorCategory {
        let (tc, oc) = (cell(t.0, money(t.1), "text-layer"), cell(o.0, money(o.1), "ppocr-v6s@x"));
        let (tn, on) = (normalise(t.0), normalise(o.0));
        category(&tn, &on, &tc, Some(&oc), &align(&digits(&tn), &digits(&on)))
    }

    #[test]
    fn error_categories_follow_the_rules() {
        use ErrorCategory::*;
        assert_eq!(cat(("1,250.00", 125000), ("1,280.00", 128000)), DigitSubstitution);
        assert_eq!(cat(("1,250.00", 125000), ("1,25.00", 12500)), DigitDropped);
        assert_eq!(cat(("1,250.00", 125000), ("11,250.00", 1125000)), DigitAdded);
        assert_eq!(cat(("1,250.00", 125000), ("125000", 12500000)), Separator);
        assert_eq!(cat(("-1,250.00", -125000), ("1,250.00", 125000)), SignOrDrCr);
        assert_eq!(cat(("1,250.00", 125000), ("١,٢٥٠.٠٠", 125001)), ScriptMix);
        assert_eq!(cat(("1,250.00", 125000), ("", 0)), Missing);
        assert_eq!(cat(("1,250.00", 125000), ("7,25", 725)), Other);
    }

    #[test]
    fn digits_align_across_scripts_and_cer_counts_edits() {
        assert_eq!(digits("١٢3"), vec![1, 2, 3]);
        assert_eq!(script_of("١٢3"), DigitScript::Mixed);
        assert_eq!(script_of("abc"), DigitScript::None);
        assert_eq!(align(&[1, 2, 3], &[1, 3]), vec![Op::Match(1, 1), Op::Del(2), Op::Match(3, 3)]);
        assert_eq!(levenshtein(&['a', 'b', 'c'], &['a', 'x', 'c', 'd']), 2);
        assert_eq!(normalise(" a\u{200F}  b\u{0640} "), "a b");
    }

    #[test]
    fn engine_families_come_from_the_first_read() {
        assert_eq!(engine_family(Role::Amount, &cell("1", None, "ppocr-v6s@rapidocr-3.10.0")), EngineFamily::NumA);
        assert_eq!(engine_family(Role::Amount, &cell("1", None, "ppocr-v5ar@rapidocr-3.10.0")), EngineFamily::NumB);
        assert_eq!(engine_family(Role::Details, &cell("x", None, "ppocr-v5ar@rapidocr-3.10.0")), EngineFamily::Text);
        assert_eq!(engine_family(Role::Balance, &cell("١", None, "indic-crnn@v1")), EngineFamily::Indic);
        assert_eq!(engine_family(Role::Amount, &cell("1", None, "")), EngineFamily::Other);
    }

    #[test]
    fn implausible_counters_are_refused() {
        let mut c = OwnerEvalCounters { pages_seen: 2, pages_used: 1, pages_gt_unusable: 1, ..Default::default() };
        assert!(plausible(&c, 2));
        assert!(!plausible(&c, 1), "more pages than the input can have");
        let s = SliceCounters { cells: 3, wrong: 1, silent: 1, chars: 9, char_errors: 1, errors: [1, 0, 0, 0, 0, 0, 0, 0] };
        c.slices.push((DigitScript::Western, FieldType::Amount, EngineFamily::NumA, s.clone()));
        assert!(plausible(&c, 2));
        c.slices.push((DigitScript::Western, FieldType::Amount, EngineFamily::NumA, s));
        assert!(!plausible(&c, 2), "a slice twice");
        c.slices.pop();
        c.slices[0].3.silent = 2;
        assert!(!plausible(&c, 2), "more silent than wrong");
    }
}
