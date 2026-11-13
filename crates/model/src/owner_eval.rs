//! Owner-eval contract (council ruling 2026-11-13; CLAUDE.md "Owner-eval exception").
//!
//! `instaconvert.exe --cli owner-eval` reads the owner's own text-layer PDFs on his PC, compares the
//! deployed OCR reading of each page with the page's own text layer, and writes ONE small metrics file.
//! Nothing here may carry a string, a value or an identifier from a document: the worker returns
//! [`OwnerEvalCounters`] (fixed categories, plain counts), the parent sums them and turns them into
//! [`OwnerEvalMetrics`] (`owner-eval-metrics@1`: rates to 3 decimals, buckets, fixed categories only).

use serde::{Deserialize, Serialize};

pub const METRICS_SCHEMA: &str = "owner-eval-metrics@1";
/// The serialised metrics file never exceeds this many bytes.
pub const METRICS_MAX_BYTES: usize = 4096;
/// Below these totals the file says `too_small` and carries no rates.
pub const MIN_DOCS: u64 = 5;
pub const MIN_CELLS: u64 = 1000;

/// Digit script of a cell's truth value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DigitScript {
    Western,
    Indic,
    Mixed,
    None,
}

/// Field type of a cell (the pipeline's column role / cell kind, reduced to these).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldType {
    Amount,
    Date,
    Serial,
    Text,
}

/// Engine family that produced the OCR reading (never a model hash or file name).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineFamily {
    NumA,
    NumB,
    Indic,
    Text,
    Other,
}

/// Fixed error categories for a cell whose OCR value differs from the text layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCategory {
    DigitSubstitution,
    DigitDropped,
    DigitAdded,
    Separator,
    SignOrDrCr,
    ScriptMix,
    Missing,
    Other,
}

/// Counters for one (digit script, field type, engine) slice.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SliceCounters {
    /// Cells compared.
    pub cells: u64,
    /// Cells whose OCR value (numbers: value-level, as numparse reads it) differs from the text layer.
    pub wrong: u64,
    /// Wrong cells that no check flagged and the app would have shown as accepted (silent).
    pub silent: u64,
    /// Characters in the truth strings and edit distance of the OCR strings (for CER).
    pub chars: u64,
    pub char_errors: u64,
    /// Error categories of the wrong cells, indexed by [`ErrorCategory`] order (8 entries).
    pub errors: [u64; 8],
}

/// What the worker returns for ONE document. No strings, no values, no identifiers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerEvalCounters {
    pub pages_seen: u64,
    /// Pages whose text layer passed Unicode sanity AND reconciled (totals and running balance, difference 0).
    pub pages_used: u64,
    /// Pages left out: text layer failed sanity or did not reconcile.
    pub pages_gt_unusable: u64,
    /// Key = (digit script, field type, engine), one entry per slice that has cells.
    pub slices: Vec<(DigitScript, FieldType, EngineFamily, SliceCounters)>,
    /// digit_confusion[truth][read] over aligned digit substitutions and matches, digits as values 0-9
    /// (٠-٩ map to 0-9).
    pub digit_confusion: [[u64; 10]; 10],
}

/// Volume buckets (exact totals are never written).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DocsBucket {
    #[serde(rename = "5-19")]
    D5to19,
    #[serde(rename = "20-49")]
    D20to49,
    #[serde(rename = "50+")]
    D50plus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CellsBucket {
    #[serde(rename = "<1k")]
    Under1k,
    #[serde(rename = "1k-10k")]
    K1to10,
    #[serde(rename = ">10k")]
    Over10k,
}

/// One breakdown row of the metrics file: rates to 3 decimals plus fixed-category error counts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Breakdown {
    /// `"western"`, `"indic"`, `"amount"`, `"num_a"`, ... (always a fixed enum name).
    pub key: String,
    pub cell_error_rate: f64,
    pub silent_rate: f64,
    pub cer: f64,
    pub errors: [u64; 8],
}

/// The ONLY file owner-eval writes (`owner-eval-metrics@1`, at most [`METRICS_MAX_BYTES`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerEvalMetrics {
    pub schema: String,
    /// `"ok"` or `"too_small"`.
    pub status: String,
    pub docs: Option<DocsBucket>,
    pub cells: Option<CellsBucket>,
    /// Share of pages whose text layer was usable as truth (3 decimals).
    pub pages_used_rate: Option<f64>,
    pub by_digit_script: Vec<Breakdown>,
    pub by_field_type: Vec<Breakdown>,
    pub by_engine: Vec<Breakdown>,
    /// 10x10 digit confusion counts (truth row, read column). Empty when `too_small`.
    pub digit_confusion: Vec<Vec<u64>>,
}

/// Breakdown keys, in output order (the serde names of the enums above; a test keeps them equal).
const DIGIT_SCRIPT_KEYS: [&str; 4] = ["western", "indic", "mixed", "none"];
const FIELD_TYPE_KEYS: [&str; 4] = ["amount", "date", "serial", "text"];
const ENGINE_KEYS: [&str; 5] = ["num_a", "num_b", "indic", "text", "other"];
const STATUS_OK: &str = "ok";
const STATUS_TOO_SMALL: &str = "too_small";
const DOCS_LABELS: [&str; 3] = ["5-19", "20-49", "50+"];
const CELLS_LABELS: [&str; 3] = ["<1k", "1k-10k", ">10k"];

fn digit_script_index(d: DigitScript) -> usize {
    match d {
        DigitScript::Western => 0,
        DigitScript::Indic => 1,
        DigitScript::Mixed => 2,
        DigitScript::None => 3,
    }
}

fn field_type_index(f: FieldType) -> usize {
    match f {
        FieldType::Amount => 0,
        FieldType::Date => 1,
        FieldType::Serial => 2,
        FieldType::Text => 3,
    }
}

fn engine_index(e: EngineFamily) -> usize {
    match e {
        EngineFamily::NumA => 0,
        EngineFamily::NumB => 1,
        EngineFamily::Indic => 2,
        EngineFamily::Text => 3,
        EngineFamily::Other => 4,
    }
}

fn add_slice(into: &mut SliceCounters, s: &SliceCounters) {
    into.cells = into.cells.saturating_add(s.cells);
    into.wrong = into.wrong.saturating_add(s.wrong);
    into.silent = into.silent.saturating_add(s.silent);
    into.chars = into.chars.saturating_add(s.chars);
    into.char_errors = into.char_errors.saturating_add(s.char_errors);
    for (a, b) in into.errors.iter_mut().zip(s.errors) {
        *a = a.saturating_add(b);
    }
}

/// `num / den` rounded half-up to 3 decimals, clamped to [0, 1] (CER can exceed 1 when OCR adds
/// characters; the file caps it at 1). `den == 0` gives 0.
fn rate3(num: u64, den: u64) -> f64 {
    if den == 0 {
        return 0.0;
    }
    let (num, den) = (u128::from(num), u128::from(den));
    let thousandths = ((num * 2000 + den) / (2 * den)).min(1000);
    thousandths as f64 / 1000.0
}

fn docs_bucket(n: u64) -> Option<DocsBucket> {
    match n {
        0..=4 => None,
        5..=19 => Some(DocsBucket::D5to19),
        20..=49 => Some(DocsBucket::D20to49),
        _ => Some(DocsBucket::D50plus),
    }
}

fn cells_bucket(n: u64) -> CellsBucket {
    match n {
        0..=999 => CellsBucket::Under1k,
        1000..=10_000 => CellsBucket::K1to10,
        _ => CellsBucket::Over10k,
    }
}

fn rows(keys: &[&str], sums: &[SliceCounters]) -> Vec<Breakdown> {
    keys.iter()
        .zip(sums)
        .filter(|(_, s)| s.cells > 0)
        .map(|(k, s)| Breakdown {
            key: (*k).to_string(),
            cell_error_rate: rate3(s.wrong, s.cells),
            silent_rate: rate3(s.silent, s.cells),
            cer: rate3(s.char_errors, s.chars),
            errors: s.errors,
        })
        .collect()
}

fn too_small() -> OwnerEvalMetrics {
    OwnerEvalMetrics {
        schema: METRICS_SCHEMA.to_string(),
        status: STATUS_TOO_SMALL.to_string(),
        docs: None,
        cells: None,
        pages_used_rate: None,
        by_digit_script: Vec::new(),
        by_field_type: Vec::new(),
        by_engine: Vec::new(),
        digit_confusion: Vec::new(),
    }
}

/// Sum per-document counters into the metrics file.
///
/// A document counts towards the `docs` total when it contributed at least one compared cell (a
/// document whose every page was unusable as truth evaluates nothing). Breakdown rows appear only for
/// keys that have cells, in the fixed enum order, so the output is deterministic.
pub fn aggregate(docs: &[OwnerEvalCounters]) -> OwnerEvalMetrics {
    let mut by_script: [SliceCounters; 4] = Default::default();
    let mut by_field: [SliceCounters; 4] = Default::default();
    let mut by_engine: [SliceCounters; 5] = Default::default();
    let mut confusion = [[0u64; 10]; 10];
    let (mut pages_seen, mut pages_used, mut cells, mut used_docs) = (0u64, 0u64, 0u64, 0u64);
    for d in docs {
        pages_seen = pages_seen.saturating_add(d.pages_seen);
        pages_used = pages_used.saturating_add(d.pages_used);
        let mut doc_cells = 0u64;
        for (script, field, engine, s) in &d.slices {
            add_slice(&mut by_script[digit_script_index(*script)], s);
            add_slice(&mut by_field[field_type_index(*field)], s);
            add_slice(&mut by_engine[engine_index(*engine)], s);
            doc_cells = doc_cells.saturating_add(s.cells);
        }
        cells = cells.saturating_add(doc_cells);
        if doc_cells > 0 {
            used_docs += 1;
        }
        for (row, add) in confusion.iter_mut().zip(&d.digit_confusion) {
            for (a, b) in row.iter_mut().zip(add) {
                *a = a.saturating_add(*b);
            }
        }
    }
    let Some(docs_b) = docs_bucket(used_docs) else { return too_small() };
    if cells < MIN_CELLS {
        return too_small();
    }
    OwnerEvalMetrics {
        schema: METRICS_SCHEMA.to_string(),
        status: STATUS_OK.to_string(),
        docs: Some(docs_b),
        cells: Some(cells_bucket(cells)),
        pages_used_rate: Some(rate3(pages_used.min(pages_seen), pages_seen)),
        by_digit_script: rows(&DIGIT_SCRIPT_KEYS, &by_script),
        by_field_type: rows(&FIELD_TYPE_KEYS, &by_field),
        by_engine: rows(&ENGINE_KEYS, &by_engine),
        digit_confusion: confusion.iter().map(|r| r.to_vec()).collect(),
    }
}

/// Serialise the metrics file exactly as it must be written (compact JSON) and re-check it with
/// [`verify`]. Returns the fixed error code when the result would not pass.
pub fn render(m: &OwnerEvalMetrics) -> Result<String, &'static str> {
    let s = serde_json::to_string(m).map_err(|_| "OE-V-JSON")?;
    verify(&s)?;
    Ok(s)
}

/// Every string value a metrics file may contain.
fn allowed_string(s: &str) -> bool {
    s == METRICS_SCHEMA
        || s == STATUS_OK
        || s == STATUS_TOO_SMALL
        || DOCS_LABELS.contains(&s)
        || CELLS_LABELS.contains(&s)
        || DIGIT_SCRIPT_KEYS.contains(&s)
        || FIELD_TYPE_KEYS.contains(&s)
        || ENGINE_KEYS.contains(&s)
}

/// Walk the raw JSON: every string value must be a fixed string, every number a non-negative
/// integer or a 3-decimal rate.
fn scan(v: &serde_json::Value) -> Result<(), &'static str> {
    match v {
        serde_json::Value::String(s) if !allowed_string(s) => Err("OE-V-STRING"),
        serde_json::Value::Number(n) if n.as_u64().is_none() && !n.as_f64().is_some_and(is_rate3) => Err("OE-V-NUMBER"),
        serde_json::Value::Array(a) => a.iter().try_for_each(scan),
        serde_json::Value::Object(o) => o.values().try_for_each(scan),
        _ => Ok(()),
    }
}

/// In [0, 1] and exactly a multiple of 0.001 as JSON writes it (`0.123`, never `0.1234`).
fn is_rate3(x: f64) -> bool {
    (0.0..=1.0).contains(&x) && (x * 1000.0).round() / 1000.0 == x
}

/// Keys of one section: each from that section's fixed set, in the fixed order (so unique).
fn check_rows(rows: &[Breakdown], keys: &[&str]) -> Result<(), &'static str> {
    let mut last = None;
    for r in rows {
        let Some(i) = keys.iter().position(|k| *k == r.key) else { return Err("OE-V-KEY") };
        if last.is_some_and(|l| i <= l) {
            return Err("OE-V-KEY");
        }
        last = Some(i);
        if ![r.cell_error_rate, r.silent_rate, r.cer].into_iter().all(is_rate3) {
            return Err("OE-V-RATE");
        }
    }
    Ok(())
}

/// Re-check a metrics file: size, schema, status, buckets, rounding, fixed keys and fixed strings
/// only. Returns a fixed code (`OE-V-…`) on the first failure.
pub fn verify(json: &str) -> Result<(), &'static str> {
    if json.len() > METRICS_MAX_BYTES {
        return Err("OE-V-SIZE");
    }
    let raw: serde_json::Value = serde_json::from_str(json).map_err(|_| "OE-V-JSON")?;
    if !raw.is_object() {
        return Err("OE-V-JSON");
    }
    scan(&raw)?;
    let m: OwnerEvalMetrics = serde_json::from_str(json).map_err(|_| "OE-V-FIELDS")?;
    if m.schema != METRICS_SCHEMA {
        return Err("OE-V-SCHEMA");
    }
    match m.status.as_str() {
        STATUS_TOO_SMALL => {
            let empty = m.by_digit_script.is_empty() && m.by_field_type.is_empty() && m.by_engine.is_empty() && m.digit_confusion.is_empty();
            if m.docs.is_some() || m.cells.is_some() || m.pages_used_rate.is_some() || !empty {
                return Err("OE-V-SMALL");
            }
        }
        STATUS_OK => {
            if m.docs.is_none() || m.cells.is_none_or(|c| c == CellsBucket::Under1k) {
                return Err("OE-V-BUCKET");
            }
            if !m.pages_used_rate.is_some_and(is_rate3) {
                return Err("OE-V-RATE");
            }
            check_rows(&m.by_digit_script, &DIGIT_SCRIPT_KEYS)?;
            check_rows(&m.by_field_type, &FIELD_TYPE_KEYS)?;
            check_rows(&m.by_engine, &ENGINE_KEYS)?;
            if m.digit_confusion.len() != 10 || m.digit_confusion.iter().any(|r| r.len() != 10) {
                return Err("OE-V-MATRIX");
            }
        }
        _ => return Err("OE-V-STATUS"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slice(cells: u64, wrong: u64) -> SliceCounters {
        SliceCounters { cells, wrong, silent: wrong / 2, chars: cells * 6, char_errors: wrong * 2, errors: [wrong, 0, 0, 0, 0, 0, 0, 0] }
    }

    fn doc(cells: u64, wrong: u64) -> OwnerEvalCounters {
        let mut digit_confusion = [[0u64; 10]; 10];
        for (i, row) in digit_confusion.iter_mut().enumerate() {
            row[i] = cells;
        }
        OwnerEvalCounters {
            pages_seen: 3,
            pages_used: 2,
            pages_gt_unusable: 1,
            slices: vec![
                (DigitScript::Western, FieldType::Amount, EngineFamily::NumA, slice(cells, wrong)),
                (DigitScript::Indic, FieldType::Date, EngineFamily::Indic, slice(cells, 0)),
            ],
            digit_confusion,
        }
    }

    fn ok_json() -> String {
        render(&aggregate(&vec![doc(200, 3); 5])).unwrap()
    }

    #[test]
    fn keys_match_the_serde_names() {
        let name = |v: serde_json::Value| v.as_str().unwrap().to_string();
        for d in [DigitScript::Western, DigitScript::Indic, DigitScript::Mixed, DigitScript::None] {
            assert_eq!(DIGIT_SCRIPT_KEYS[digit_script_index(d)], name(serde_json::to_value(d).unwrap()));
        }
        for f in [FieldType::Amount, FieldType::Date, FieldType::Serial, FieldType::Text] {
            assert_eq!(FIELD_TYPE_KEYS[field_type_index(f)], name(serde_json::to_value(f).unwrap()));
        }
        for e in [EngineFamily::NumA, EngineFamily::NumB, EngineFamily::Indic, EngineFamily::Text, EngineFamily::Other] {
            assert_eq!(ENGINE_KEYS[engine_index(e)], name(serde_json::to_value(e).unwrap()));
        }
        for (b, l) in [DocsBucket::D5to19, DocsBucket::D20to49, DocsBucket::D50plus].into_iter().zip(DOCS_LABELS) {
            assert_eq!(l, name(serde_json::to_value(b).unwrap()));
        }
        for (b, l) in [CellsBucket::Under1k, CellsBucket::K1to10, CellsBucket::Over10k].into_iter().zip(CELLS_LABELS) {
            assert_eq!(l, name(serde_json::to_value(b).unwrap()));
        }
    }

    #[test]
    fn rounding_is_half_up_to_three_decimals() {
        assert_eq!(rate3(1, 2000), 0.001, "0.0005 rounds up");
        assert_eq!(rate3(1, 2001), 0.0);
        assert_eq!(rate3(1234, 10_000), 0.123);
        assert_eq!(rate3(1235, 10_000), 0.124);
        assert_eq!(rate3(2, 3), 0.667);
        assert_eq!(rate3(0, 0), 0.0);
        assert_eq!(rate3(7, 5), 1.0, "capped at 1");
        assert_eq!(rate3(u64::MAX, u64::MAX), 1.0);
        assert_eq!(serde_json::to_string(&rate3(1234, 10_000)).unwrap(), "0.123");
    }

    #[test]
    fn buckets() {
        assert_eq!(docs_bucket(4), None);
        assert_eq!(docs_bucket(5), Some(DocsBucket::D5to19));
        assert_eq!(docs_bucket(19), Some(DocsBucket::D5to19));
        assert_eq!(docs_bucket(20), Some(DocsBucket::D20to49));
        assert_eq!(docs_bucket(49), Some(DocsBucket::D20to49));
        assert_eq!(docs_bucket(50), Some(DocsBucket::D50plus));
        assert_eq!(cells_bucket(999), CellsBucket::Under1k);
        assert_eq!(cells_bucket(1000), CellsBucket::K1to10);
        assert_eq!(cells_bucket(10_000), CellsBucket::K1to10);
        assert_eq!(cells_bucket(10_001), CellsBucket::Over10k);
        assert_eq!(aggregate(&vec![doc(5000, 1); 25]).docs, Some(DocsBucket::D20to49));
        assert_eq!(aggregate(&vec![doc(5000, 1); 25]).cells, Some(CellsBucket::Over10k));
    }

    #[test]
    fn too_small_below_five_docs_or_1000_cells() {
        let four = aggregate(&vec![doc(1000, 3); 4]);
        assert_eq!(four, too_small());
        // 5 docs x 2 slices x 99 cells = 990 cells.
        assert_eq!(aggregate(&vec![doc(99, 3); 5]), too_small());
        // 5 docs x 2 slices x 100 cells = 1000 cells: enough.
        assert_eq!(aggregate(&vec![doc(100, 3); 5]).status, "ok");
        // A sixth document without cells does not count as a document.
        let mut docs = vec![doc(1000, 3); 4];
        docs.push(OwnerEvalCounters { pages_seen: 4, pages_gt_unusable: 4, ..Default::default() });
        assert_eq!(aggregate(&docs), too_small());
        assert_eq!(aggregate(&[]), too_small());
        assert_eq!(
            render(&too_small()).unwrap(),
            r#"{"schema":"owner-eval-metrics@1","status":"too_small","docs":null,"cells":null,"pages_used_rate":null,"by_digit_script":[],"by_field_type":[],"by_engine":[],"digit_confusion":[]}"#
        );
    }

    #[test]
    fn sums_and_rates() {
        let m = aggregate(&vec![doc(200, 3); 5]);
        assert_eq!(m.status, "ok");
        assert_eq!(m.docs, Some(DocsBucket::D5to19));
        assert_eq!(m.cells, Some(CellsBucket::K1to10));
        assert_eq!(m.pages_used_rate, Some(0.667));
        let keys = |v: &[Breakdown]| v.iter().map(|b| b.key.clone()).collect::<Vec<_>>();
        assert_eq!(keys(&m.by_digit_script), ["western", "indic"]);
        assert_eq!(keys(&m.by_field_type), ["amount", "date"]);
        assert_eq!(keys(&m.by_engine), ["num_a", "indic"]);
        let w = &m.by_digit_script[0];
        assert_eq!(w.cell_error_rate, 0.015); // 15 / 1000
        assert_eq!(w.silent_rate, 0.005); // 5 / 1000
        assert_eq!(w.cer, 0.005); // 30 / 6000
        assert_eq!(w.errors, [15, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(m.by_engine[1].cell_error_rate, 0.0);
        assert_eq!(m.digit_confusion.len(), 10);
        assert_eq!(m.digit_confusion[3][3], 1000);
        assert_eq!(m.digit_confusion[3][4], 0);
        // Deterministic: the order of documents and slices does not matter.
        let mut d = doc(200, 3);
        d.slices.reverse();
        let mut docs = vec![doc(200, 3); 4];
        docs.insert(0, d);
        assert_eq!(serde_json::to_string(&aggregate(&docs)).unwrap(), serde_json::to_string(&m).unwrap());
    }

    #[test]
    fn large_aggregate_stays_under_4kb() {
        // 500 documents, every slice, counts in the tens of millions.
        let scripts = [DigitScript::Western, DigitScript::Indic, DigitScript::Mixed, DigitScript::None];
        let fields = [FieldType::Amount, FieldType::Date, FieldType::Serial, FieldType::Text];
        let engines = [EngineFamily::NumA, EngineFamily::NumB, EngineFamily::Indic, EngineFamily::Text, EngineFamily::Other];
        let mut slices = Vec::new();
        for s in scripts {
            for f in fields {
                for e in engines {
                    slices.push((s, f, e, SliceCounters { cells: 1_000, wrong: 999, silent: 777, chars: 7_000, char_errors: 6_543, errors: [123; 8] }));
                }
            }
        }
        let d = OwnerEvalCounters { pages_seen: 999, pages_used: 777, pages_gt_unusable: 222, slices, digit_confusion: [[198_765; 10]; 10] };
        let m = aggregate(&vec![d; 500]);
        let s = render(&m).expect("passes verify");
        assert!(s.len() <= METRICS_MAX_BYTES, "{} bytes", s.len());
        assert_eq!(m.by_engine.len(), 5);
        assert_eq!(m.digit_confusion[0][0], 99_382_500);
    }

    #[test]
    fn verify_accepts_own_output() {
        assert_eq!(verify(&ok_json()), Ok(()));
        assert_eq!(verify(&serde_json::to_string(&too_small()).unwrap()), Ok(()));
        assert_eq!(verify(&serde_json::to_string_pretty(&aggregate(&vec![doc(200, 3); 5])).unwrap()), Ok(()));
    }

    #[test]
    fn verify_rejects_an_extra_field() {
        let s = ok_json().replacen('{', "{\"bank\":1,", 1);
        assert_eq!(verify(&s), Err("OE-V-FIELDS"));
        let s = ok_json().replacen("\"errors\"", "\"pages\":3,\"errors\"", 1);
        assert_eq!(verify(&s), Err("OE-V-FIELDS"));
    }

    #[test]
    fn verify_rejects_a_free_string() {
        let s = ok_json().replacen("\"western\"", "\"Synthetic Bank 2026-01\"", 1);
        assert_eq!(verify(&s), Err("OE-V-STRING"));
        let s = ok_json().replacen('{', "{\"note\":\"statement.pdf\",", 1);
        assert_eq!(verify(&s), Err("OE-V-STRING"));
        // A string hidden where a number belongs.
        let s = ok_json().replacen("\"digit_confusion\":[[", "\"digit_confusion\":[[\"1,250.00\",", 1);
        assert_eq!(verify(&s), Err("OE-V-STRING"));
    }

    #[test]
    fn verify_rejects_unrounded_rates() {
        let s = ok_json().replacen("0.015", "0.1234", 1);
        assert_eq!(verify(&s), Err("OE-V-NUMBER"));
        let s = ok_json().replacen("0.015", "1.5", 1);
        assert_eq!(verify(&s), Err("OE-V-NUMBER"));
        let s = ok_json().replacen("0.015", "-0.001", 1);
        assert_eq!(verify(&s), Err("OE-V-NUMBER"));
        // A fractional number where a count belongs.
        let s = ok_json().replacen("\"errors\":[15,", "\"errors\":[0.5,", 1);
        assert_eq!(verify(&s), Err("OE-V-FIELDS"));
    }

    #[test]
    fn verify_rejects_a_bad_matrix() {
        let mut m = aggregate(&vec![doc(200, 3); 5]);
        m.digit_confusion.pop();
        assert_eq!(verify(&serde_json::to_string(&m).unwrap()), Err("OE-V-MATRIX"));
        let mut m = aggregate(&vec![doc(200, 3); 5]);
        m.digit_confusion[4].push(1);
        assert_eq!(verify(&serde_json::to_string(&m).unwrap()), Err("OE-V-MATRIX"));
    }

    #[test]
    fn verify_rejects_unknown_or_repeated_keys() {
        let mut m = aggregate(&vec![doc(200, 3); 5]);
        m.by_engine[0].key = "amount".into();
        assert_eq!(verify(&serde_json::to_string(&m).unwrap()), Err("OE-V-KEY"));
        let mut m = aggregate(&vec![doc(200, 3); 5]);
        m.by_digit_script[1].key = "western".into();
        assert_eq!(verify(&serde_json::to_string(&m).unwrap()), Err("OE-V-KEY"));
    }

    #[test]
    fn verify_rejects_status_schema_and_shape() {
        assert_eq!(verify(&ok_json().replacen("\"ok\"", "\"too_small\"", 1)), Err("OE-V-SMALL"));
        assert_eq!(verify(&ok_json().replacen("owner-eval-metrics@1", "owner-layout-stats@1", 1)), Err("OE-V-STRING"));
        let mut m = aggregate(&vec![doc(200, 3); 5]);
        m.schema = "too_small".into();
        assert_eq!(verify(&serde_json::to_string(&m).unwrap()), Err("OE-V-SCHEMA"));
        let mut m = aggregate(&vec![doc(200, 3); 5]);
        m.status = "western".into();
        assert_eq!(verify(&serde_json::to_string(&m).unwrap()), Err("OE-V-STATUS"));
        let mut m = aggregate(&vec![doc(200, 3); 5]);
        m.cells = Some(CellsBucket::Under1k);
        assert_eq!(verify(&serde_json::to_string(&m).unwrap()), Err("OE-V-BUCKET"));
        let mut m = aggregate(&vec![doc(200, 3); 5]);
        m.docs = None;
        assert_eq!(verify(&serde_json::to_string(&m).unwrap()), Err("OE-V-BUCKET"));
        assert_eq!(verify("[1]"), Err("OE-V-JSON"));
        assert_eq!(verify("{\"schema\":"), Err("OE-V-JSON"));
    }

    #[test]
    fn verify_rejects_an_oversized_file() {
        let mut s = ok_json();
        let pad = METRICS_MAX_BYTES + 1 - s.len();
        s.insert_str(1, &" ".repeat(pad));
        assert_eq!(s.len(), METRICS_MAX_BYTES + 1);
        assert_eq!(verify(&s), Err("OE-V-SIZE"));
    }
}
