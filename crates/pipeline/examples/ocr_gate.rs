//! OCR accuracy gate on the synthetic scanned corpus (`bench/gen_scan.py`).
//!
//! ```sh
//! python3 -I crates/pipeline/bench/gen_scan.py <corpus> --split gate [--quick]
//! cargo run --release -p pipeline --example ocr_gate -- <corpus>/gate [--out accuracy.json] [--baseline old.json]
//! ```
//! Every page goes through the real `pipeline::convert` with the PP-OCR and Indic engines
//! and every check linked. A cell is:
//! - correct: the printed value, digit for digit (Arabic-Indic and Western compared as digits);
//! - flagged: an open flag on that cell or on its row;
//! - silent: wrong and not flagged. The gate fails on ANY silent numeric error, and (with a
//!   baseline) on any accuracy drop or flag-rate rise in any category or language.
//!
//! Text cells are compared after Arabic normalisation (hamza forms, ة/ه, ى/ي, tatweel,
//! diacritics) for scoring only; the document keeps exactly what was read.
//!
//! `OCR_GATE_MODE=fast|accurate` chooses the reading mode (default fast; the committed baseline
//! was measured in fast). The corpus is scans only, and high accuracy differs most on text
//! layers, so `OCR_GATE_TEXT_LAYER=clean|corrupt` gives each page a synthetic text layer made
//! from its truth, over the scan: `clean` shows what the second readers cost in false flags (on
//! degraded scans at 200 and 300 dpi, not on a real PDF's clean render at `pdf::TEXT_DPI`, which
//! has not been measured), `corrupt` changes one digit in about one number in 20 and shows what
//! is caught. No baseline covers these two.
//! Letters, memos and invoices (truth with `"group": "text"`) also score the text outside
//! tables. Each printed line is matched to a read line and scored in `text_line/*`; each number
//! printed in a line is scored in `line_numbers/*`, in order and digit for digit. A number that
//! is missing, wrong or invented with no flag on its line is a SILENT NUMERIC ERROR and fails
//! the gate. These pages stay out of the existing categories, languages and doc types, so a
//! baseline without them still compares validly; their table cells go to `page_table/*`.
//!
//! `text_spans` (outside the baseline) counts the three OCR text-span slip classes (O3b) among
//! the text cells and lines read wrong: a stray glyph at an edge, extra characters after the
//! last word or number, dropped spaces in English; for each, how many were flagged at all, by a
//! span flag (`pipe_span_*`, `tsp_*`), and given the right suggestion; and span flags on text
//! that was read right (false alarms).

extern crate check_agreement;
extern crate check_balance;
extern crate check_completeness;
extern crate check_dates;
extern crate check_no_table;
extern crate check_numbers;
extern crate check_separators;
extern crate check_serials;
extern crate check_subtotals;
extern crate check_text_spans;
extern crate check_total_row;
extern crate check_totals;
extern crate engine_indic_digits;
extern crate engine_ppocr;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use model::{CellRef, Document, Mode, Role, RowKind, Source, SourceKind, TextChar};
use pipeline::{Options, PageData, convert, convert_with};
use rayon::prelude::*;
use serde_json::{Value as J, json};

#[derive(Default, Clone, Copy, Debug)]
struct Tally {
    cells: u64,
    correct: u64,
    correct_flagged: u64,
    wrong_flagged: u64,
    wrong_silent: u64,
    /// Wrong cells caught only by a flag elsewhere on their row (e.g. a balance break).
    row_covered: u64,
    /// Suggestions on this category's cells: total, equal to the truth, and offered on a
    /// cell that was already right (a bad suggestion; never applied, but misleading).
    sugg: u64,
    sugg_right: u64,
    sugg_on_right_cell: u64,
    /// Text only: sum of character edit distances and of truth lengths (normalised).
    edits: u64,
    chars: u64,
}

impl Tally {
    /// `flagged`: a flag on this cell (counts for the flag rate). `covered`: a flag on the
    /// cell or its row (a wrong value under it is not silent).
    fn add(&mut self, correct: bool, flagged: bool, covered: bool) {
        self.cells += 1;
        if !correct && !flagged && covered {
            self.wrong_flagged += 1;
            self.row_covered += 1;
            return;
        }
        match (correct, flagged) {
            (true, false) => self.correct += 1,
            (true, true) => {
                self.correct += 1;
                self.correct_flagged += 1
            }
            (false, true) => self.wrong_flagged += 1,
            (false, false) => self.wrong_silent += 1,
        }
    }
    fn merge(&mut self, o: &Tally) {
        self.cells += o.cells;
        self.correct += o.correct;
        self.correct_flagged += o.correct_flagged;
        self.wrong_flagged += o.wrong_flagged;
        self.wrong_silent += o.wrong_silent;
        self.row_covered += o.row_covered;
        self.sugg += o.sugg;
        self.sugg_right += o.sugg_right;
        self.sugg_on_right_cell += o.sugg_on_right_cell;
        self.edits += o.edits;
        self.chars += o.chars;
    }
    fn json(&self) -> J {
        let n = self.cells.max(1) as f64;
        let flagged = self.correct_flagged + self.wrong_flagged;
        let mut v = json!({
            "cells": self.cells,
            "correct": self.correct,
            "accuracy": round4(self.correct as f64 / n),
            "flagged": flagged,
            "flag_rate": round4(flagged as f64 / n),
            "wrong_flagged": self.wrong_flagged,
            "silent_errors": self.wrong_silent,
            "wrong_caught_by_row": self.row_covered,
            "suggestions": self.sugg,
            "suggestions_right": self.sugg_right,
            "suggestions_on_right_cells": self.sugg_on_right_cell,
            // Share of cells accepted (not flagged) that are right.
            "accepted_correct": round4((self.correct - self.correct_flagged) as f64 / (self.cells - flagged).max(1) as f64),
        });
        if self.chars > 0 {
            v["cer"] = json!(round4(self.edits as f64 / self.chars as f64));
        }
        v
    }
}

fn round4(x: f64) -> f64 {
    (x * 10_000.0).round() / 10_000.0
}

/// Digits and separators in a canonical Western form ("١٬٢٣٤٫٥" → "1,234.5").
fn canon_num(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '\u{200E}' | '\u{200F}' | '\u{061C}'))
        .map(|c| match c {
            '\u{0660}'..='\u{0669}' => char::from_u32('0' as u32 + (c as u32 - 0x0660)).unwrap_or(c),
            '\u{06F0}'..='\u{06F9}' => char::from_u32('0' as u32 + (c as u32 - 0x06F0)).unwrap_or(c),
            '\u{066C}' => ',',
            '\u{066B}' => '.',
            c => c,
        })
        .collect()
}

/// Arabic normalisation FOR COMPARISON ONLY.
fn norm_text(s: &str) -> Vec<char> {
    let mut out: Vec<char> = Vec::new();
    for c in s.chars() {
        let c = match c {
            'أ' | 'إ' | 'آ' | 'ٱ' => 'ا',
            'ؤ' => 'و',
            'ئ' => 'ي',
            'ة' => 'ه',
            'ى' => 'ي',
            '\u{0640}' | '\u{064B}'..='\u{065F}' | '\u{0670}' => continue,
            c if c.is_whitespace() => ' ',
            c => c.to_lowercase().next().unwrap_or(c),
        };
        if c == ' ' && out.last().is_none_or(|l| *l == ' ') {
            continue;
        }
        out.push(c);
    }
    while out.last() == Some(&' ') {
        out.pop();
    }
    out
}

fn levenshtein(a: &[char], b: &[char]) -> usize {
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            cur[j + 1] = (prev[j] + usize::from(ca != cb)).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        prev = cur;
    }
    prev[b.len()]
}

fn text_category(s: &str) -> &'static str {
    let ar = s.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c));
    let latin = s.chars().any(|c| c.is_ascii_alphabetic());
    match (ar, latin) {
        (true, true) => "mixed_text",
        (true, false) => "arabic_text",
        _ => "english_text",
    }
}

fn role_of(key: &str) -> Role {
    match key {
        "serial" => Role::Serial,
        "date" => Role::Date,
        "details" => Role::Details,
        "balance" => Role::Balance,
        _ => Role::Amount,
    }
}

struct PageResult {
    id: String,
    doc_type: String,
    lang: String,
    ms: u64,
    /// category → tally
    cats: BTreeMap<String, Tally>,
    structure_errors: Vec<String>,
    silent: Vec<String>,
    /// Text cells: (correct, p_min of the read, "want | got").
    text_p: Vec<(bool, f32, String)>,
    /// Flags only high accuracy raises, each with whether its cell was right.
    accurate_flags: Vec<J>,
    numeric_cells: u64,
    harvest: pipeline::harvest::HarvestStats,
    corrupted: u64,
    /// Printed lines read wrong: (flagged, "want | got").
    line_wrong: Vec<(bool, String)>,
    /// Open flags on text lines, by reason.
    line_flags: BTreeMap<String, u64>,
    /// Text cells and lines: (kind, want, got, flagged, span flag reason, suggestion right).
    spans: Vec<SpanRec>,
}

/// One text cell or line, for `text_spans`.
struct SpanRec {
    line: bool,
    want: String,
    got: String,
    flagged: bool,
    span_flag: Option<String>,
    suggestion_right: bool,
}

fn is_span_flag(f: &model::Flag) -> bool {
    f.reason.starts_with("pipe_span_") || f.reason.starts_with("tsp_")
}

/// Which O3b slip turned `want` into `got` (normalised), if one of the three.
fn slip_class(want: &str, got: &str) -> Option<&'static str> {
    let (w, g): (String, String) = (norm_text(want).into_iter().collect(), norm_text(got).into_iter().collect());
    if w == g {
        return None;
    }
    let squash = |s: &str| s.chars().filter(|c| *c != ' ').collect::<String>();
    if squash(&w) == squash(&g) && g.matches(' ').count() < w.matches(' ').count() && want.chars().any(|c| c.is_ascii_alphabetic()) {
        return Some("dropped_space_en");
    }
    let stray = |c: char| matches!(c, 'ا' | '١' | '۱' | '|' | '¦' | 'l' | 'i');
    let one = |s: &str| {
        let mut it = s.trim().chars();
        it.next().is_some_and(stray) && it.next().is_none()
    };
    if let Some(x) = g.strip_suffix(w.as_str()).or_else(|| g.strip_prefix(w.as_str()))
        && one(x)
    {
        return Some("stray_edge");
    }
    if let Some(x) = g.strip_prefix(w.as_str())
        && !x.trim().is_empty()
        && x.trim().chars().count() <= 3
    {
        return Some("trailing_extra");
    }
    None
}

/// `text_spans`: per slip class, cells and lines read wrong with it, and how they were caught.
fn text_spans_report<'a>(results: impl Iterator<Item = &'a PageResult>) -> J {
    let mut by: BTreeMap<String, [u64; 4]> = BTreeMap::new();
    let (mut false_cells, mut false_lines, mut span_flags) = (0u64, 0u64, 0u64);
    let mut examples: Vec<String> = Vec::new();
    // Span flags on text read right, and on text read wrong in another way.
    let (mut false_examples, mut other_examples): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    for r in results {
        for x in &r.spans {
            span_flags += u64::from(x.span_flag.is_some());
            let Some(class) = slip_class(&x.want, &x.got) else {
                if let Some(sf) = x.span_flag.as_ref().filter(|_| norm_text(&x.want) == norm_text(&x.got)) {
                    if x.line {
                        false_lines += 1;
                    } else {
                        false_cells += 1;
                    }
                    false_examples.push(format!("{} | {} | {sf}", if x.line { "line" } else { "cell" }, x.got));
                } else if let Some(sf) = &x.span_flag
                    && other_examples.len() < 40
                {
                    other_examples.push(format!("{} | {} | {} | {sf}", if x.line { "line" } else { "cell" }, x.want, x.got));
                }
                continue;
            };
            let t = by.entry(format!("{}/{class}", if x.line { "lines" } else { "cells" })).or_default();
            t[0] += 1;
            t[1] += u64::from(x.flagged);
            t[2] += u64::from(x.span_flag.is_some());
            t[3] += u64::from(x.suggestion_right);
            if examples.len() < 40 {
                examples.push(format!("{class} | {} | {} | flagged={} span={:?}", x.want, x.got, x.flagged, x.span_flag));
            }
        }
    }
    let classes: serde_json::Map<String, J> = by
        .into_iter()
        .map(|(k, v)| (k, json!({"read_wrong": v[0], "flagged": v[1], "span_flagged": v[2], "suggestion_right": v[3], "silent": v[0] - v[1]})))
        .collect();
    json!({"classes": classes, "span_flags": span_flags, "span_flags_on_right_cells": false_cells, "span_flags_on_right_lines": false_lines, "examples": examples, "false_alarms": false_examples, "on_other_errors": other_examples})
}

/// `OCR_GATE_MODE`: `None` when it names no mode.
fn gate_mode() -> Option<Mode> {
    match std::env::var("OCR_GATE_MODE").as_deref() {
        Err(_) | Ok("fast") => Some(Mode::Fast),
        Ok("accurate") => Some(Mode::Accurate),
        _ => None,
    }
}

/// `OCR_GATE_TEXT_LAYER`: `None` when off, else whether to corrupt it.
fn text_layer_corrupt() -> Option<bool> {
    match std::env::var("OCR_GATE_TEXT_LAYER").as_deref() {
        Ok("clean") => Some(false),
        Ok("corrupt") => Some(true),
        _ => None,
    }
}

fn fnv(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

/// One digit of `s` changed, chosen by `h`, in the script it is written in.
fn corrupt_digit(s: &str, h: u64) -> String {
    let at: Vec<usize> = s.char_indices().filter(|(_, c)| numparse::digit_value(*c).is_some()).map(|(i, _)| i).collect();
    if at.is_empty() {
        return s.to_string();
    }
    let i = at[(h % at.len() as u64) as usize];
    let c = s[i..].chars().next().unwrap_or('0');
    let Some((d, _)) = numparse::digit_value(c) else { return s.to_string() };
    let nd = (u32::from(d) + 1 + ((h >> 8) % 9) as u32) % 10;
    let base = u32::from(c) - u32::from(d);
    let new = char::from_u32(base + nd).unwrap_or(c);
    format!("{}{new}{}", &s[..i], &s[i + c.len_utf8()..])
}

/// A cell's text as positioned characters, in visual order (the words of an Arabic line right to
/// left, an Arabic word's letters too), spread over `bbox`.
fn place(chars: &mut Vec<TextChar>, bbox: [u32; 4], logical: &str) {
    let arabic = |w: &str| w.chars().any(|c| ('\u{0621}'..='\u{064A}').contains(&c));
    let mut words: Vec<String> = logical.split_whitespace().map(|w| if arabic(w) { w.chars().rev().collect() } else { w.to_string() }).collect();
    if arabic(logical) {
        words.reverse();
    }
    let visual = words.join(" ");
    let n = visual.chars().count().max(1) as f32;
    let [x, y, w, h] = bbox.map(|v| v as f32);
    let cw = w / n;
    for (i, ch) in visual.chars().enumerate() {
        chars.push(TextChar { ch, bbox: [x + i as f32 * cw, y + h * 0.25, cw * 0.95, h * 0.5] });
    }
}

/// A text layer for a scanned page: the boxes of a first reading, the words of the truth. With
/// `corrupt`, about one number in 20 has a digit changed; returns how many.
fn text_layer_of(doc: &Document, img: &image::GrayImage, truth: &J, corrupt: bool) -> (Vec<TextChar>, u64) {
    let printed = |s: &str| if truth["digits"] == "indic" { engine_indic_digits::indic_string(s) } else { s.to_string() };
    let mut chars = Vec::new();
    let mut changed = 0;
    let grids = layout::detect(img);
    let ttables = truth["tables"].as_array().cloned().unwrap_or_default();
    for (ti, pt) in doc.tables.iter().enumerate() {
        if let Some(g) = grids.get(ti) {
            let mut cols: Vec<usize> = (0..g.cols()).collect();
            if pt.dir == model::Dir::Rtl {
                cols.reverse();
            }
            for (c, col) in cols.iter().zip(&pt.columns) {
                if let Some(h) = &col.header {
                    place(&mut chars, g.cell(0, *c), h);
                }
            }
        }
        let empty = J::Null;
        let tt = ttables.get(ti).unwrap_or(&empty);
        let trows = tt["rows"].as_array().cloned().unwrap_or_default();
        let (colmap, _) = column_map(tt, pt);
        let mut data_row = 0;
        for row in &pt.rows {
            let trow = (row.kind == RowKind::Data).then(|| trows.get(data_row)).flatten();
            for c in &row.cells {
                let key = colmap.iter().find(|(_, v)| v.as_deref() == Some(c.col.as_str())).map(|(k, _)| k.as_str());
                let want = key.and_then(|k| trow.and_then(|t| t[k].as_str()));
                let mut text = want.map_or_else(|| c.raw.clone(), |w| if key == Some("details") { w.to_string() } else { printed(w) });
                if corrupt && want.is_some() && key != Some("details") {
                    let h = fnv(&format!("{}/{}/{}/{}", truth["doc_type"], truth["lang"], row.id, c.col));
                    if h.is_multiple_of(20) {
                        text = corrupt_digit(&text, h >> 8);
                        changed += 1;
                    }
                }
                if let Some(cr) = c.crop_ref.as_ref().filter(|_| !text.trim().is_empty()) {
                    place(&mut chars, cr.bbox, &text);
                }
            }
            data_row += usize::from(row.kind == RowKind::Data);
        }
    }
    (chars, changed)
}

fn score_page(dir: &Path, id: &str) -> Result<PageResult, String> {
    let truth: J = serde_json::from_str(&std::fs::read_to_string(dir.join(format!("{id}.json"))).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let img = image::open(dir.join(format!("{id}.png"))).map_err(|e| e.to_string())?.to_luma8();
    // OCR_GATE_TURN=90|180|270: the same pages scanned sideways or upside down.
    let img = match std::env::var("OCR_GATE_TURN").as_deref() {
        Ok("90") => image::imageops::rotate90(&img),
        Ok("180") => image::imageops::rotate180(&img),
        Ok("270") => image::imageops::rotate270(&img),
        _ => img,
    };
    let dpi = truth["dpi"].as_u64().unwrap_or(300) as u32;
    let src = Source { sha256: id.to_string(), kind: SourceKind::Scan, pages: 1, locked: false, name: Some(format!("{id}.png")) };
    // A text layer needs the page's boxes first: not part of the time of the page.
    let (img, chars, corrupted) = match text_layer_corrupt() {
        Some(corrupt) => {
            let first = PageData { i: 0, dpi, image: img, chars: vec![] };
            let (d, mut used) = convert(&[first], &Options { mode: Mode::Fast, source: src.clone() });
            let used = used.pop().ok_or("no page")?;
            let (chars, n) = text_layer_of(&d, &used, &truth, corrupt);
            (used, chars, n)
        }
        None => (img, vec![], 0),
    };
    let mode = gate_mode().ok_or("bad OCR_GATE_MODE")?;
    let t0 = std::time::Instant::now();
    let harvest = std::env::var_os("OCR_GATE_NO_HARVEST").is_none();
    let (doc, _, hs) = convert_with(&[PageData { i: 0, dpi, image: img, chars }], &Options { mode, source: src }, harvest);
    let ms = t0.elapsed().as_millis() as u64;
    if std::env::var_os("OCR_GATE_VERBOSE").is_some() {
        eprintln!("{id}: {ms} ms total, harvest {hs:?}");
    }
    let digits = truth["digits"].as_str().unwrap_or("western").to_string();
    let mut r = PageResult {
        id: id.into(),
        doc_type: truth["doc_type"].as_str().unwrap_or("?").into(),
        lang: truth["lang"].as_str().unwrap_or("?").into(),
        ms,
        cats: BTreeMap::new(),
        structure_errors: vec![],
        silent: vec![],
        text_p: vec![],
        accurate_flags: vec![],
        numeric_cells: 0,
        harvest: hs,
        corrupted,
        line_wrong: vec![],
        line_flags: BTreeMap::new(),
        spans: vec![],
    };
    let text_page = truth["group"].as_str() == Some("text");
    score_doc(&doc, &truth, &digits, if text_page { "page_table/" } else { "" }, &mut r);
    if text_page {
        score_lines(&doc, &truth, dpi, &mut r);
    }
    // On cells the truth does not score (a total row's other columns): whether they were right is unknown.
    for f in doc.flags.iter().filter(|f| f.is_open() && is_accurate_flag(f)) {
        let cell = f.cell.as_deref().unwrap_or("");
        if !r.accurate_flags.iter().any(|x| x["cell"] == cell) {
            r.accurate_flags.push(json!({"page": id, "cell": cell, "reason": f.reason, "a": f.args.get("a"), "b": f.args.get("b"), "cell_right": J::Null}));
        }
    }
    Ok(r)
}

/// Truth column → predicted column key (by role, in order of appearance), and what is missing.
fn column_map(tt: &J, pt: &model::Table) -> (BTreeMap<String, Option<String>>, Vec<String>) {
    let keys: Vec<String> = tt["header"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    let mut used: Vec<String> = Vec::new();
    let mut errors = Vec::new();
    let map = keys
        .iter()
        .map(|k| {
            let header = tt["header"][k].as_str().unwrap_or("");
            let role = pipeline::role_from_header(header).unwrap_or_else(|| role_of(k));
            let c = pt.columns.iter().find(|c| c.role == role && !used.contains(&c.key)).map(|c| c.key.clone());
            if let Some(c) = &c {
                used.push(c.clone());
            } else {
                errors.push(format!("no {role:?} column"));
            }
            (k.clone(), c)
        })
        .collect();
    (map, errors)
}

fn is_accurate_flag(f: &model::Flag) -> bool {
    matches!(f.reason.as_str(), "pipe_second_read" | "pipe_third_read" | "pipe_text_unseen")
}

/// High accuracy's own flags on a cell, with whether the cell was right.
fn accurate_flags(doc: &Document, cref: &str, ok: bool, id: &str, r: &mut Vec<J>) {
    for f in doc.flags.iter().filter(|f| f.is_open() && f.cell.as_deref() == Some(cref)) {
        if is_accurate_flag(f) {
            r.push(json!({"page": id, "cell": cref, "reason": f.reason, "a": f.args.get("a"), "b": f.args.get("b"), "cell_right": ok}));
        }
    }
}

/// Numbers in a line, as printed: digit runs joined by one separator (`NUM_RE` in gen_scan.py).
fn num_tokens(s: &str) -> Vec<String> {
    let c: Vec<char> = s.chars().collect();
    let digit = |x: char| x.is_ascii_digit() || ('\u{0660}'..='\u{0669}').contains(&x) || ('\u{06F0}'..='\u{06F9}').contains(&x);
    let sep = |x: char| matches!(x, ',' | '.' | '/' | '-' | '\u{066B}' | '\u{066C}');
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        if !digit(c[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < c.len() && (digit(c[i]) || (sep(c[i]) && i + 1 < c.len() && digit(c[i + 1]))) {
            i += 1;
        }
        out.push(canon_num(&c[start..i].iter().collect::<String>()));
    }
    out
}

/// Which tokens of `a` and of `b` match, in order (a longest common subsequence). A thousands
/// comma lost does not change a number (as money is scored by value in tables); any other
/// separator or digit does.
fn matched_in_order(a: &[String], b: &[String]) -> (Vec<bool>, Vec<bool>) {
    let plain = |v: &[String]| v.iter().map(|t| t.replace(',', "")).collect::<Vec<_>>();
    let (a, b) = (plain(a), plain(b));
    let mut t = vec![vec![0usize; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            t[i][j] = if a[i] == b[j] { t[i + 1][j + 1] + 1 } else { t[i + 1][j].max(t[i][j + 1]) };
        }
    }
    let (mut ma, mut mb) = (vec![false; a.len()], vec![false; b.len()]);
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            ma[i] = true;
            mb[j] = true;
            i += 1;
            j += 1;
        } else if t[i + 1][j] >= t[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    (ma, mb)
}

/// Each printed line → the read line closest to it (closest pairs first, each used once).
/// `None`: nothing read resembles it.
fn align_lines(want: &[Vec<char>], got: &[Vec<char>]) -> Vec<Option<usize>> {
    let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
    for (i, w) in want.iter().enumerate() {
        for (j, g) in got.iter().enumerate() {
            let d = levenshtein(w, g) as f64 / w.len().max(g.len()).max(1) as f64;
            if d <= 0.6 {
                pairs.push((d, i, j));
            }
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = vec![None; want.len()];
    let mut used = vec![false; got.len()];
    for (_, i, j) in pairs {
        if out[i].is_none() && !used[j] {
            out[i] = Some(j);
            used[j] = true;
        }
    }
    out
}

/// Score the text outside tables, line by line and number by number.
fn score_lines(doc: &Document, truth: &J, dpi: u32, r: &mut PageResult) {
    let got: Vec<&str> = doc.blocks.iter().filter(|b| b.table.is_none()).flat_map(|b| b.text.lines()).filter(|l| !l.trim().is_empty()).collect();
    // Flags on a line, or on one of its words.
    let open: Vec<&model::Flag> = doc.flags.iter().filter(|f| f.is_open() && f.cell.as_deref().is_none_or(|c| c.starts_with("word/"))).collect();
    for f in &open {
        *r.line_flags.entry(f.reason.clone()).or_default() += 1;
    }
    let on_read_line = |line: &str| open.iter().any(|f| f.args.get("raw").is_some_and(|raw| raw == line));
    let scale = |v: &J| v.as_u64().unwrap_or(0) as f64 * f64::from(dpi) / 300.0;
    // A flag whose crop lies on the printed line (a line that read as nothing has no text to name;
    // a word's flag names its word, not its line).
    let crop_on = |f: &model::Flag, b: &J| {
        let (x0, y0, w, h) = (scale(&b[0]), scale(&b[1]), scale(&b[2]), scale(&b[3]));
        f.crop_ref.as_ref().is_some_and(|c| {
            let [cx, cy, cw, ch] = c.bbox.map(f64::from);
            let dy = (y0 + h).min(cy + ch) - y0.max(cy);
            let dx = (x0 + w).min(cx + cw) - x0.max(cx);
            dy >= 0.5 * h.min(ch) && dx > 0.0
        })
    };
    let on_printed_line = |b: &J| open.iter().any(|f| crop_on(f, b));
    let lines = truth["lines"].as_array().cloned().unwrap_or_default();
    let want_norm: Vec<Vec<char>> = lines.iter().map(|l| norm_text(l["text"].as_str().unwrap_or(""))).collect();
    let got_norm: Vec<Vec<char>> = got.iter().map(|g| norm_text(g)).collect();
    let aligned = align_lines(&want_norm, &got_norm);
    let mut used = vec![false; got.len()];
    for (i, l) in lines.iter().enumerate() {
        let want = l["text"].as_str().unwrap_or("");
        let g = aligned[i].map(|j| {
            used[j] = true;
            got[j]
        });
        let got_line = g.unwrap_or("");
        let flagged = g.is_some_and(on_read_line) || on_printed_line(&l["bbox"]);
        let ok = want_norm[i] == norm_text(got_line);
        let span_flags: Vec<&&model::Flag> = open
            .iter()
            .filter(|f| is_span_flag(f) && (g.is_some_and(|line| f.args.get("raw").is_some_and(|raw| raw == line)) || crop_on(f, &l["bbox"])))
            .collect();
        // A suggestion on a word: the line with that word replaced by it.
        let suggestion_right = span_flags.iter().any(|f| {
            let (Some(sg), Some(model::Target::Word(p, wi))) = (f.suggestion.as_deref(), f.target()) else { return false };
            let Some(w) = doc.pages.iter().find(|x| x.i == p).and_then(|x| x.words.get(wi)) else { return false };
            let fixed: Vec<&str> = got_line.split_whitespace().map(|t| if t == w.text { sg } else { t }).collect();
            norm_text(&fixed.join(" ")) == want_norm[i]
        });
        r.spans.push(SpanRec {
            line: true,
            want: want.into(),
            got: got_line.into(),
            flagged,
            span_flag: span_flags.first().map(|f| format!("{} {:?}", f.reason, f.suggestion)),
            suggestion_right,
        });
        let (ar, latin) = (want.chars().any(|c| ('\u{0621}'..='\u{064A}').contains(&c)), want.chars().any(|c| c.is_ascii_alphabetic()));
        let want_nums = num_tokens(want);
        let cat = match (ar, latin, want_nums.is_empty()) {
            (true, true, _) => "mixed",
            (true, false, false) => "arabic_numbers",
            (true, false, true) => "arabic",
            (false, _, false) => "english_numbers",
            (false, _, true) => "english",
        };
        let t = r.cats.entry(format!("text_line/{cat}")).or_default();
        t.add(ok, flagged, flagged);
        t.edits += levenshtein(&want_norm[i], &norm_text(got_line)) as u64;
        t.chars += want_norm[i].len() as u64;
        if !ok {
            r.line_wrong.push((flagged, format!("{} | {want} | {got_line}", r.id)));
        }
        // Numbers, in order and digit for digit.
        let indic = want.chars().any(|c| ('\u{0660}'..='\u{0669}').contains(&c));
        let ctx = match (ar, latin) {
            (true, true) => "mixed",
            (true, false) => "ar",
            _ => "en",
        };
        let num_cat = format!("line_numbers/{ctx}_{}_digits", if indic { "indic" } else { "western" });
        let got_nums = num_tokens(got_line);
        let (mw, mg) = matched_in_order(&want_nums, &got_nums);
        for (tok, m) in want_nums.iter().zip(&mw) {
            r.cats.entry(num_cat.clone()).or_default().add(*m, flagged, flagged);
            if !*m && !flagged {
                r.silent.push(format!("{}: number {tok:?} of line {want:?} read as {got_line:?}", r.id));
            }
        }
        // A number that was read but never printed (beyond those that replace a printed one).
        let wrong = mw.iter().filter(|m| !**m).count();
        for tok in got_nums.iter().zip(&mg).filter(|(_, m)| !**m).map(|(t, _)| t).skip(wrong) {
            r.cats.entry("line_numbers/invented_digits".into()).or_default().add(false, flagged, flagged);
            if !flagged {
                r.silent.push(format!("{}: invented number {tok:?} in {got_line:?} (printed {want:?})", r.id));
            }
        }
    }
    // Read lines that match nothing printed: their numbers are invented.
    for (j, g) in got.iter().enumerate().filter(|(j, _)| !used[*j]) {
        let flagged = on_read_line(g);
        if !flagged {
            r.line_wrong.push((false, format!("{} | (nothing printed) | {g}", r.id)));
        }
        for tok in num_tokens(got[j]) {
            r.cats.entry("line_numbers/invented_digits".into()).or_default().add(false, flagged, flagged);
            if !flagged {
                r.silent.push(format!("{}: invented number {tok:?} in unmatched line {g:?}", r.id));
            }
        }
    }
}

fn flagged_cells(doc: &Document) -> (Vec<CellRef>, Vec<(String, String)>) {
    let open: Vec<&model::Flag> = doc.flags.iter().filter(|f| f.is_open()).collect();
    let cells = open.iter().filter_map(|f| f.cell_ref()).collect();
    let rows = open.iter().filter_map(|f| f.cell_ref()).map(|c| (c.table, c.row)).collect();
    (cells, rows)
}

/// `prefix` keeps the table cells of letters and invoices out of the statement categories.
fn score_doc(doc: &Document, truth: &J, digits: &str, prefix: &str, r: &mut PageResult) {
    let (fcells, frows) = flagged_cells(doc);
    let ttables = truth["tables"].as_array().cloned().unwrap_or_default();
    if doc.tables.len() != ttables.len() {
        r.structure_errors.push(format!("tables: got {} want {}", doc.tables.len(), ttables.len()));
    }
    let num_cat = format!("{prefix}{}", if digits == "indic" { "indic_digits" } else { "western_digits" });
    let num_cat = num_cat.as_str();
    let text_cat = |s: &str| format!("{prefix}{}", text_category(s));
    for (ti, tt) in ttables.iter().enumerate() {
        let trows = tt["rows"].as_array().cloned().unwrap_or_default();
        let keys: Vec<String> = tt["header"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
        let Some(pt) = doc.tables.get(ti) else {
            // Whole table missing: every value is lost; only "silent" if nothing says so.
            let flagged = doc.flags.iter().any(|f| f.is_open());
            for row in &trows {
                for k in &keys {
                    if row.get(k).and_then(J::as_str).is_some_and(|v| !v.is_empty()) {
                        let cat = if k == "details" { text_cat(row[k].as_str().unwrap_or("")) } else { num_cat.to_string() };
                        r.cats.entry(cat).or_default().add(false, flagged, flagged);
                    }
                }
            }
            continue;
        };
        let data: Vec<&model::Row> = pt.rows.iter().filter(|x| x.kind == RowKind::Data).collect();
        if data.len() != trows.len() {
            r.structure_errors.push(format!("t{ti}: rows got {} want {}", data.len(), trows.len()));
        }
        let (colmap, missing) = column_map(tt, pt);
        r.structure_errors.extend(missing.into_iter().map(|e| format!("t{ti}: {e}")));
        for (ri, trow) in trows.iter().enumerate() {
            let prow = data.get(ri);
            for k in &keys {
                let Some(want) = trow.get(k).and_then(J::as_str) else { continue };
                if want.is_empty() {
                    continue;
                }
                let pcol = colmap.get(k).cloned().flatten();
                let cell = prow.and_then(|p| pcol.as_ref().and_then(|c| p.cell(c)));
                let got = cell.map(|c| c.raw.as_str()).unwrap_or("");
                let (flagged, covered) = match (prow, &pcol) {
                    (Some(p), Some(c)) => {
                        let on_cell = fcells.iter().any(|f| f.table == pt.id && f.row == p.id && &f.col == c);
                        (on_cell, on_cell || frows.iter().any(|(t, rr)| *t == pt.id && *rr == p.id))
                    }
                    // A lost row or column: covered only by a table-level flag.
                    _ => {
                        let t = doc.flags.iter().any(|f| f.is_open() && f.cell.as_deref().is_some_and(|c| c == pt.id || c.starts_with(&format!("{}/", pt.id))));
                        (t, t)
                    }
                };
                if k == "details" {
                    let (a, b) = (norm_text(got), norm_text(want));
                    let t = r.cats.entry(text_cat(want)).or_default();
                    t.add(a == b, flagged, covered);
                    let p = cell.and_then(|c| c.reads.first()).map_or(0.0, |x| x.p_min);
                    r.text_p.push((a == b, p, format!("{want} | {got}")));
                    let cref = prow.zip(pcol.as_ref()).map(|(p, c)| format!("{}/{}/{}", pt.id, p.id, c));
                    let on: Vec<&model::Flag> = doc.flags.iter().filter(|f| f.is_open() && cref.is_some() && f.cell == cref).collect();
                    let suggestion_right = on.iter().filter(|f| is_span_flag(f)).filter_map(|f| f.suggestion.as_deref()).any(|sg| norm_text(sg) == b);
                    r.spans.push(SpanRec {
                        line: false,
                        want: want.into(),
                        got: got.into(),
                        flagged,
                        span_flag: on.iter().find(|f| is_span_flag(f)).map(|f| format!("{} {:?}", f.reason, f.suggestion)),
                        suggestion_right,
                    });
                    t.edits += levenshtein(&a, &b) as u64;
                    t.chars += b.len() as u64;
                } else {
                    // Money by value (341,000.0 = 341,000.00); dates and serials digit for digit.
                    let money = |x: &str| numparse::parse_amount(x, numparse::CurrencyRules { decimals: 6 }).ok().map(|a| a.money);
                    let ok = canon_num(got) == canon_num(want) || (role_of(k).is_money() && money(got).zip(money(want)).is_some_and(|(a, b)| a.same_value(b)));
                    r.cats.entry(num_cat.into()).or_default().add(ok, flagged, covered);
                    r.cats.entry(format!("{num_cat}/{k}")).or_default().add(ok, flagged, covered);
                    r.numeric_cells += 1;
                    if let (Some(p), Some(c)) = (prow, &pcol) {
                        let cref = format!("{}/{}/{}", pt.id, p.id, c);
                        accurate_flags(doc, &cref, ok, &r.id, &mut r.accurate_flags);
                        if let Some(sg) =
                            doc.flags.iter().filter(|f| f.is_open() && f.cell.as_deref() == Some(cref.as_str())).find_map(|f| f.suggestion.clone())
                        {
                            let right = canon_num(&sg) == canon_num(want) || money(&sg).zip(money(want)).is_some_and(|(a, b)| a.same_value(b));
                            for key in [num_cat.to_string(), format!("{num_cat}/{k}")] {
                                let t = r.cats.entry(key).or_default();
                                t.sugg += 1;
                                t.sugg_right += u64::from(right);
                                t.sugg_on_right_cell += u64::from(ok);
                            }
                        }
                    }
                    if !ok && !covered {
                        let reads: Vec<String> = cell.map(|c| c.reads.iter().map(|x| format!("{}={:?}", x.reader, x.raw)).collect()).unwrap_or_default();
                        r.silent.push(format!("{} t{ti} r{ri} {k}: want {want:?} got {got:?} reads [{}] {:?}", r.id, reads.join(", "), pt.shape));
                    }
                }
            }
        }
        // Printed total.
        if let Some(want) = tt["total"]["amount"].as_str() {
            let got = pt.printed_total.as_ref().map(|p| p.raw.as_str()).unwrap_or("");
            let ok = canon_num(got) == canon_num(want);
            let flagged = doc.flags.iter().any(|f| f.is_open() && f.cell.as_deref() == Some(pt.id.as_str()));
            r.cats.entry(num_cat.into()).or_default().add(ok, flagged, flagged);
            r.cats.entry(format!("{num_cat}/total")).or_default().add(ok, flagged, flagged);
            if !ok && !flagged {
                r.silent.push(format!("{} t{ti} total: want {want:?} got {got:?}", r.id));
            }
        }
    }
}

const TAUS: [f64; 7] = [0.5, 0.6, 0.7, 0.8, 0.85, 0.9, 0.95];

fn load_baseline(p: &Path) -> Option<J> {
    serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()
}

/// Regressions of `now` against `base` in every group (categories, languages, doc types).
fn regressions(now: &J, base: &J) -> Vec<String> {
    let mut out = Vec::new();
    for group in ["categories", "languages", "doc_types", "text_pages"] {
        let Some(b) = base[group].as_object() else { continue };
        for (k, bv) in b {
            let nv = &now[group][k];
            let (na, ba) = (nv["accuracy"].as_f64().unwrap_or(0.0), bv["accuracy"].as_f64().unwrap_or(0.0));
            let (nf, bf) = (nv["flag_rate"].as_f64().unwrap_or(1.0), bv["flag_rate"].as_f64().unwrap_or(1.0));
            if na + 1e-9 < ba {
                out.push(format!("{group}/{k}: accuracy {ba} -> {na}"));
            }
            if nf > bf + 1e-9 {
                out.push(format!("{group}/{k}: flag rate {bf} -> {nf}"));
            }
            if let (Some(nc), Some(bc)) = (nv["cer"].as_f64(), bv["cer"].as_f64())
                && nc > bc + 1e-9
            {
                out.push(format!("{group}/{k}: CER {bc} -> {nc}"));
            }
        }
    }
    out
}

/// Speed: one cold page, the next page warm (models loaded), then all `ids` as one
/// document (pages in parallel, as the worker does). Prints s/page.
fn time_doc(dir: &Path, ids: Vec<String>) -> ExitCode {
    let load = |id: &str| -> Option<PageData> {
        let truth: J = serde_json::from_str(&std::fs::read_to_string(dir.join(format!("{id}.json"))).ok()?).ok()?;
        let img = image::open(dir.join(format!("{id}.png"))).ok()?.to_luma8();
        Some(PageData { i: 0, dpi: truth["dpi"].as_u64().unwrap_or(300) as u32, image: img, chars: vec![] })
    };
    let pages: Vec<PageData> = ids.iter().filter_map(|i| load(i)).collect();
    if pages.len() < 2 {
        eprintln!("--time needs at least two page ids");
        return ExitCode::from(2);
    }
    let src = || Source { sha256: "t".into(), kind: SourceKind::Scan, pages: 1, locked: false, name: None };
    let Some(mode) = gate_mode() else { return ExitCode::from(2) };
    let one = |p: &PageData| {
        let p = PageData { i: 0, dpi: p.dpi, image: p.image.clone(), chars: vec![] };
        let t = std::time::Instant::now();
        let _ = convert(&[p], &Options { mode, source: src() });
        t.elapsed().as_secs_f64()
    };
    let n0 = ocr_common::inference_count();
    let cold = one(&pages[0]);
    let n1 = ocr_common::inference_count();
    let warm = one(&pages[1]);
    let n2 = ocr_common::inference_count();
    let doc: Vec<PageData> = pages.iter().enumerate().map(|(i, p)| PageData { i: i as u32, dpi: p.dpi, image: p.image.clone(), chars: vec![] }).collect();
    let t = std::time::Instant::now();
    let (d, _) = convert(&doc, &Options { mode, source: Source { pages: doc.len() as u32, ..src() } });
    let all = t.elapsed().as_secs_f64();
    let n3 = ocr_common::inference_count();
    println!(
        "{}",
        json!({"mode": mode, "cold_page_s": round4(cold), "warm_page_s": round4(warm), "doc_pages": doc.len(), "doc_s": round4(all), "doc_s_per_page": round4(all / doc.len() as f64), "doc_tables": d.tables.len(), "model_runs": {"cold_page": n1 - n0, "warm_page": n2 - n1, "doc": n3 - n2, "doc_per_page": round4((n3 - n2) as f64 / doc.len() as f64)}})
    );
    ExitCode::SUCCESS
}

/// Print one page's tables (raw + every read) and flags, for debugging readers.
fn dump(dir: &Path, id: &str) -> ExitCode {
    let img = match image::open(dir.join(format!("{id}.png"))) {
        Ok(i) => i.to_luma8(),
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let src = Source { sha256: id.into(), kind: SourceKind::Scan, pages: 1, locked: false, name: None };
    let Some(mode) = gate_mode() else { return ExitCode::from(2) };
    let (doc, imgs) = convert(&[PageData { i: 0, dpi: 300, image: img, chars: vec![] }], &Options { mode, source: src });
    if let Some(p) = std::env::var_os("DUMP_PAGE")
        && let Some(i) = imgs.first()
    {
        let _ = i.save(p);
    }
    for t in &doc.tables {
        println!("== {} {:?} cols {:?}", t.id, t.shape, t.columns.iter().map(|c| (c.key.as_str(), c.header.as_deref().unwrap_or(""))).collect::<Vec<_>>());
        for r in &t.rows {
            let cells: Vec<String> = r
                .cells
                .iter()
                .map(|c| {
                    format!(
                        "{}={:?} {:?} [{}]",
                        c.col,
                        c.raw,
                        c.crop_ref.as_ref().map(|r| r.bbox).unwrap_or_default(),
                        c.reads.iter().map(|x| format!("{}:{:?}@{:.2}", &x.reader[..6.min(x.reader.len())], x.raw, x.p_min)).collect::<Vec<_>>().join(" ")
                    )
                })
                .collect();
            println!("{} {:?} {}", r.id, r.kind, cells.join(" | "));
        }
        println!("total {:?}", t.printed_total.as_ref().map(|p| &p.raw));
    }
    for b in &doc.blocks {
        println!("block {:?} {:?} {:?}", b.kind, b.bbox, b.text);
    }
    for f in &doc.flags {
        println!("flag {} {} {:?} {:?}", f.check, f.reason, f.cell, f.args);
    }
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let Some(mode) = gate_mode() else {
        eprintln!("OCR_GATE_MODE must be fast or accurate");
        return ExitCode::from(2);
    };
    let mut args = std::env::args().skip(1);
    let mut dir: Option<PathBuf> = None;
    let mut out: Option<PathBuf> = None;
    let mut baseline: Option<PathBuf> = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--out" => out = args.next().map(PathBuf::from),
            "--baseline" => baseline = args.next().map(PathBuf::from),
            "--time" => {
                let Some(d) = dir.clone() else { return ExitCode::from(2) };
                return time_doc(&d, args.collect());
            }
            "--dump" => {
                let (Some(d), Some(id)) = (dir.clone(), args.next()) else { return ExitCode::from(2) };
                return dump(&d, &id);
            }
            _ => dir = Some(PathBuf::from(a)),
        }
    }
    let Some(dir) = dir else {
        eprintln!("usage: ocr_gate <corpus/split> [--out accuracy.json] [--baseline old.json]");
        return ExitCode::from(2);
    };
    let index: J = match std::fs::read_to_string(dir.join("index.json")).ok().and_then(|s| serde_json::from_str(&s).ok()) {
        Some(j) => j,
        None => {
            eprintln!("{}: no index.json (run gen_scan.py)", dir.display());
            return ExitCode::from(2);
        }
    };
    let ids: Vec<String> = index["pages"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default();
    let missing: Vec<&str> = [model::Slot::NumA, model::Slot::NumB, model::Slot::Text, model::Slot::IndicA, model::Slot::IndicB]
        .iter()
        .filter(|s| model::engine(**s).is_none())
        .map(|_| "x")
        .collect();
    if !missing.is_empty() {
        eprintln!("engines unavailable ({} slots): fetch models first (fetch-models core) and set INSTACONVERT_MODELS_DIR", missing.len());
        return ExitCode::from(3);
    }
    let t0 = std::time::Instant::now();
    // One document type at a time, so the model-run counter can tell them apart.
    let mut by_type: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for id in ids {
        let doc_type = std::fs::read_to_string(dir.join(format!("{id}.json"))).ok().and_then(|s| serde_json::from_str::<J>(&s).ok());
        by_type.entry(doc_type.and_then(|j| j["doc_type"].as_str().map(String::from)).unwrap_or_default()).or_default().push(id);
    }
    let mut results: Vec<Result<PageResult, String>> = Vec::new();
    let mut runs_per_page = serde_json::Map::new();
    let (mut table_runs, mut table_pages, mut text_runs, mut text_pages_n) = (0u64, 0u64, 0u64, 0u64);
    for (doc_type, ids) in &by_type {
        let n0 = ocr_common::inference_count();
        let page_results: Vec<Result<PageResult, String>> = ids.par_iter().map(|id| score_page(&dir, id)).collect();
        let runs = ocr_common::inference_count() - n0;
        runs_per_page.insert(doc_type.clone(), json!(round4(runs as f64 / ids.len().max(1) as f64)));
        if page_results.iter().flatten().any(|r| r.cats.keys().any(|k| k.starts_with("text_line/"))) {
            (text_runs, text_pages_n) = (text_runs + runs, text_pages_n + ids.len() as u64);
        } else {
            (table_runs, table_pages) = (table_runs + runs, table_pages + ids.len() as u64);
        }
        results.extend(page_results);
    }
    let mut cats: BTreeMap<String, Tally> = BTreeMap::new();
    let mut langs: BTreeMap<String, Tally> = BTreeMap::new();
    let mut types: BTreeMap<String, Tally> = BTreeMap::new();
    // Letters, memos and invoices: their printed lines and the numbers in them, per doc type.
    let mut text_pages: BTreeMap<String, Tally> = BTreeMap::new();
    let mut silent: Vec<String> = Vec::new();
    let mut structure: Vec<String> = Vec::new();
    let mut ms: Vec<u64> = Vec::new();
    let mut errors = Vec::new();
    let mut text_p: Vec<(bool, f32, String)> = Vec::new();
    let mut acc_flags: Vec<J> = Vec::new();
    let mut hs = pipeline::harvest::HarvestStats::default();
    let (mut numeric_cells, mut corrupted) = (0u64, 0u64);
    let mut line_wrong: Vec<(bool, String)> = Vec::new();
    let mut line_flags: BTreeMap<String, u64> = BTreeMap::new();
    let spans = text_spans_report(results.iter().flatten());
    for r in results {
        let r = match r {
            Ok(r) => r,
            Err(e) => {
                errors.push(e);
                continue;
            }
        };
        ms.push(r.ms);
        acc_flags.extend(r.accurate_flags);
        numeric_cells += r.numeric_cells;
        corrupted += r.corrupted;
        hs.pages_with_templates += r.harvest.pages_with_templates;
        hs.third_reads += r.harvest.third_reads;
        hs.suggestions += r.harvest.suggestions;
        hs.audited += r.harvest.audited;
        hs.audit_votes += r.harvest.audit_votes;
        hs.audit_flags += r.harvest.audit_flags;
        hs.ms += r.harvest.ms;
        for (k, t) in &r.cats {
            cats.entry(k.clone()).or_default().merge(t);
            if !k.contains('/') {
                // Numbers and text of a page count for its language (ar pages carry mixed text too).
                langs.entry(r.lang.clone()).or_default().merge(t);
                types.entry(r.doc_type.clone()).or_default().merge(t);
            }
            if k.starts_with("text_line/") {
                text_pages.entry(format!("{}/lines", r.doc_type)).or_default().merge(t);
                text_pages.entry(format!("lang_{}/lines", r.lang)).or_default().merge(t);
            }
            if k.starts_with("line_numbers/") {
                text_pages.entry(format!("{}/numbers", r.doc_type)).or_default().merge(t);
                text_pages.entry(format!("lang_{}/numbers", r.lang)).or_default().merge(t);
            }
        }
        silent.extend(r.silent);
        text_p.extend(r.text_p);
        line_wrong.extend(r.line_wrong);
        for (k, n) in r.line_flags {
            *line_flags.entry(k).or_default() += n;
        }
        structure.extend(r.structure_errors.into_iter().map(|e| format!("{}: {e}", r.id)));
    }
    ms.sort_unstable();
    let numeric_silent: u64 = cats.iter().filter(|(k, _)| k.ends_with("_digits")).map(|(_, t)| t.wrong_silent).sum();
    let mean_ms = ms.iter().sum::<u64>() / ms.len().max(1) as u64;
    let line_numeric_silent: u64 = cats.iter().filter(|(k, _)| k.starts_with("line_numbers/")).map(|(_, t)| t.wrong_silent).sum();
    let mut report = json!({
        "measured": true,
        "source": "crates/pipeline/examples/ocr_gate.rs on crates/pipeline/bench/gen_scan.py (synthetic only)",
        "split": index["split"],
        "mode": mode,
        "text_layer": std::env::var("OCR_GATE_TEXT_LAYER").ok(),
        "corrupted_cells": corrupted,
        "numeric_cells": numeric_cells,
        "third_read": {
            "pages_with_templates": hs.pages_with_templates,
            "on_disagreements": hs.third_reads,
            "suggestions": hs.suggestions,
            "on_other_cells": hs.audited,
            "cells_it_had_a_say_on": hs.audit_votes,
            "flags_raised": hs.audit_flags,
            "ms": hs.ms,
        },
        "accurate_flags": acc_flags,
        "pages": ms.len(),
        "page_errors": errors,
        "categories": cats.iter().map(|(k, t)| (k.clone(), t.json())).collect::<serde_json::Map<_, _>>(),
        "languages": langs.iter().map(|(k, t)| (k.clone(), t.json())).collect::<serde_json::Map<_, _>>(),
        "doc_types": types.iter().map(|(k, t)| (k.clone(), t.json())).collect::<serde_json::Map<_, _>>(),
        "text_pages": text_pages.iter().map(|(k, t)| (k.clone(), t.json())).collect::<serde_json::Map<_, _>>(),
        "silent_numeric_errors": numeric_silent,
        "silent_numeric_errors_in_lines": line_numeric_silent,
        "silent_examples": silent.iter().take(200).collect::<Vec<_>>(),
        "structure_errors": structure,
        "model_runs_per_page": {
            "tables": round4(table_runs as f64 / table_pages.max(1) as f64),
            "text": round4(text_runs as f64 / text_pages_n.max(1) as f64),
            "by_doc_type": runs_per_page,
        },
        "line_flags": line_flags,
        "line_wrong_silent": line_wrong.iter().filter(|l| !l.0).map(|l| l.1.clone()).collect::<Vec<_>>(),
        "line_wrong_flagged": line_wrong.iter().filter(|l| l.0).map(|l| l.1.clone()).collect::<Vec<_>>(),
        // For choosing pipeline::TAU_TEXT on the calib split: p_min of wrong text reads.
        "text_wrong": text_p.iter().filter(|t| !t.0).map(|t| json!({"p": round4(f64::from(t.1)), "cell": t.2})).collect::<Vec<_>>(),
        "text_spans": spans,
        "text_right_p_below": TAUS.iter().map(|&th| json!({"tau": th, "right_flagged": text_p.iter().filter(|t| t.0 && f64::from(t.1) < th).count(), "wrong_unflagged": text_p.iter().filter(|t| !t.0 && f64::from(t.1) >= th).count()})).collect::<Vec<_>>(),
        "ms_per_page": { "median": ms.get(ms.len() / 2), "mean": mean_ms, "max": ms.last(), "machine": "shared 4-core CI/VM, upper bound" },
        "wall_s": t0.elapsed().as_secs_f64().round(),
    });
    let mut fail: Vec<String> = Vec::new();
    if numeric_silent > 0 {
        fail.push(format!("{numeric_silent} silent numeric errors"));
    }
    if !report["page_errors"].as_array().is_none_or(Vec::is_empty) {
        fail.push("pages failed to load".into());
    }
    if let Some(b) = baseline.as_deref().and_then(load_baseline) {
        fail.extend(regressions(&report, &b));
        // Categories the baseline has never seen are reported, never compared.
        let new_cats: Vec<String> = cats.keys().filter(|k| b["categories"].get(k.as_str()).is_none()).cloned().collect();
        report["new_categories"] = json!(new_cats);
    }
    report["pass"] = json!(fail.is_empty());
    report["failures"] = json!(fail);
    let text = serde_json::to_string_pretty(&report).unwrap_or_default();
    println!("{text}");
    if let Some(o) = out
        && let Err(e) = std::fs::write(&o, &text)
    {
        eprintln!("{}: {e}", o.display());
        return ExitCode::FAILURE;
    }
    if fail.is_empty() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
