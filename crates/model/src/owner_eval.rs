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

/// Sum per-document counters into the metrics file (implemented in milestone C).
pub fn aggregate(_docs: &[OwnerEvalCounters]) -> OwnerEvalMetrics {
    todo!("owner-eval milestone C")
}

/// Re-check a metrics file: schema, size, rounding, buckets, fixed keys only (milestone C).
pub fn verify(_json: &str) -> Result<(), &'static str> {
    todo!("owner-eval milestone C")
}
