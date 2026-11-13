//! The trusted-teacher rule (council 2026-11-13, part 2). The caller describes what it knows
//! about a reviewed document; this module, not the caller, decides which glyphs may teach.
//!
//! A table teaches only when it is a running-balance table (`Shape::Balance`) whose difference
//! is exactly zero, every data row's balance was checked, and the opening and closing balances
//! are present; the document must have no open flag. Totals-only and no-total tables never
//! teach: two opposite misreads cancel in a sum. Inside such a table a cell teaches when both
//! OCR readers agreed, the strict format held and it was never error-flagged; or when the user
//! typed its value; or when the user accepted a suggestion that did not come from this memory.
//! Text-layer cells and accepted memory suggestions never teach (no echo of our own guesses).

use std::collections::BTreeMap;

use engine_indic_digits::{Templates, VOC, components, harvest::to_label};
use model::{Money, Shape};
use ocr_common::Crop;
use serde::Serialize;

use crate::row::Feat;

/// Which digit script a glyph was printed in; each has its own memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Script {
    ArabicIndic,
    Western,
}

impl Script {
    pub const ALL: [Script; 2] = [Script::ArabicIndic, Script::Western];

    pub(crate) fn idx(self) -> usize {
        match self {
            Script::ArabicIndic => 0,
            Script::Western => 1,
        }
    }
}

/// A keyed fingerprint of the source file, made by the caller (e.g. the first 8 bytes of
/// `HMAC(install key, sha256 of the file)`). Used only to refuse learning one file twice;
/// the memory never sees the file's own hash.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DocKey(pub [u8; 8]);

impl DocKey {
    /// The one byte kept next to a pending exemplar so that a *different* document must confirm
    /// it. Two documents sharing it cannot confirm each other (the safe side of a collision).
    pub(crate) fn tag(self) -> u8 {
        self.0[0]
    }
}

/// Where a cell's value in effect came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// Read by OCR, with no fix. `reads_agree`: both readers returned the same text;
    /// `strict_format`: the strict number format held; `ever_error_flagged`: an error-severity
    /// flag was ever raised on the cell (even if it was later kept).
    Ocr { reads_agree: bool, strict_format: bool, ever_error_flagged: bool },
    /// The user typed the value (`FixBy::User`).
    Typed,
    /// The user accepted a suggestion (`FixBy::Accepted`); `suggested_by` is the suggesting
    /// reader's tag from the flag's args (e.g. `page-templates@v1`, a balance repair).
    Accepted { suggested_by: String },
    /// The PDF's text layer (corrupted layers exist; never a teacher).
    TextLayer,
}

/// The glyphs of one cell, cut and labelled one-to-one by IndicB's own code
/// (`Templates::add_crop`): a cell whose component count differs from its label length gives none.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CellGlyphs {
    pub(crate) glyphs: Vec<(Feat, u8)>,
}

impl CellGlyphs {
    /// `text` is the cell's value in effect as printed or typed (either script, whitespace
    /// ignored). `None` when it has a character outside the digit vocabulary or the crop's
    /// glyphs do not match it one-to-one.
    pub fn from_crop(crop: &Crop, text: &str) -> Option<Self> {
        let label: String = text.chars().filter(|c| !c.is_whitespace()).map(to_label).collect::<Option<String>>()?;
        if label.is_empty() {
            return None;
        }
        let mut t = Templates::default();
        if !t.add_crop(crop, &label) {
            return None;
        }
        Some(Self { glyphs: t.x.into_iter().zip(t.y).collect() })
    }

    pub fn len(&self) -> usize {
        self.glyphs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.glyphs.is_empty()
    }
}

/// IndicB's features of every glyph in a crop, left to right (empty when it has no ink).
pub fn glyph_features(crop: &Crop) -> Vec<[f32; crate::D]> {
    let n = components(crop).len();
    if n == 0 {
        return vec![];
    }
    // `add_crop` is the public path to `feats`; a label of the right length always fits.
    let mut t = Templates::default();
    if !t.add_crop(crop, &"0".repeat(n)) {
        return vec![];
    }
    t.x
}

/// One cell offered as a teacher.
#[derive(Debug, Clone)]
pub struct CellLesson {
    pub script: Script,
    pub source: Source,
    pub glyphs: CellGlyphs,
}

/// One table of the reviewed document, with the facts the trust rule needs.
#[derive(Debug, Clone)]
pub struct TableLesson {
    pub shape: Shape,
    /// `model::table_diff`; `None` when there is no reconciliation target.
    pub difference: Option<Money>,
    /// Every data row's balance was checked (no `bal_direction`, no row skipped because an
    /// amount was unreadable).
    pub every_row_checked: bool,
    /// The opening and the closing balance are both present.
    pub opening_and_closing: bool,
    pub cells: Vec<CellLesson>,
}

/// A reviewed document offered to the memory.
#[derive(Debug, Clone)]
pub struct Lesson {
    pub key: DocKey,
    /// Open flags left in the document (any → nothing is learned).
    pub open_flags: usize,
    pub tables: Vec<TableLesson>,
}

/// Why a whole document taught nothing (the memory is unchanged).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocRefusal {
    /// Too many conflicts: the memory stopped learning until Forget.
    Paused,
    /// This document (by its key) was learned before.
    Duplicate,
    /// The document still has open flags.
    OpenFlags,
}

/// Why glyphs were not stored (counts in [`LearnReport::refused`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    NotRunningBalance,
    NotReconciled,
    RowsNotAllChecked,
    NoOpeningOrClosing,
    TextLayer,
    ReadsDisagree,
    BadFormat,
    EverFlagged,
    MemorySuggestion,
    UnknownSuggestion,
    /// The font templates unanimously name another class (not applied to typed values).
    FontContradicts,
    /// Over the per-class (4) or per-document (32) quota.
    OverQuota,
    /// Two glyphs of this document look alike but carry different labels.
    InconsistentInDocument,
    /// Looks like a stored exemplar of another class: both removed.
    Conflict,
    /// Already known (close to an active exemplar of the same class).
    Redundant,
}

/// What one [`crate::Memory::learn`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct LearnReport {
    /// New exemplars waiting for a second document.
    pub pending: usize,
    /// Exemplars that became usable (new ones and confirmed pending ones).
    pub activated: usize,
    /// Stored exemplars removed by a conflict.
    pub removed: usize,
    /// Conflicts this document added.
    pub conflicts: u32,
    /// The memory paused itself with this document.
    pub paused: bool,
    /// Glyphs not stored, by reason.
    pub refused: BTreeMap<Refusal, usize>,
}

impl LearnReport {
    pub(crate) fn refuse(&mut self, r: Refusal, n: usize) {
        if n > 0 {
            *self.refused.entry(r).or_default() += n;
        }
    }
}

impl TableLesson {
    pub(crate) fn refusal(&self) -> Option<Refusal> {
        if self.shape != Shape::Balance {
            return Some(Refusal::NotRunningBalance);
        }
        if !self.difference.is_some_and(Money::is_zero) {
            return Some(Refusal::NotReconciled);
        }
        if !self.every_row_checked {
            return Some(Refusal::RowsNotAllChecked);
        }
        if !self.opening_and_closing {
            return Some(Refusal::NoOpeningOrClosing);
        }
        None
    }
}

impl Source {
    pub(crate) fn refusal(&self) -> Option<Refusal> {
        match self {
            Source::TextLayer => Some(Refusal::TextLayer),
            Source::Ocr { reads_agree: false, .. } => Some(Refusal::ReadsDisagree),
            Source::Ocr { strict_format: false, .. } => Some(Refusal::BadFormat),
            Source::Ocr { ever_error_flagged: true, .. } => Some(Refusal::EverFlagged),
            Source::Ocr { .. } | Source::Typed => None,
            Source::Accepted { suggested_by } if suggested_by.trim().is_empty() => Some(Refusal::UnknownSuggestion),
            Source::Accepted { suggested_by } if suggested_by.trim().starts_with("pc-memory") => Some(Refusal::MemorySuggestion),
            Source::Accepted { .. } => None,
        }
    }
}

/// Label index → printed character in `script`.
pub(crate) fn printed(script: Script, label: usize) -> char {
    let c = VOC[label];
    match script {
        Script::ArabicIndic => engine_indic_digits::to_indic(c),
        Script::Western => c,
    }
}
