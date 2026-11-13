//! The trusted-teacher rule (council 2026-11-13, part 2, and R7 of the second sitting). The
//! caller describes what it knows about a reviewed document; this module, not the caller,
//! decides which glyphs may teach.
//!
//! A table teaches only when it is a running-balance table (`Shape::Balance`) whose difference
//! is exactly zero, every data row's balance was checked, and the opening and closing balances
//! are present; the document must have no open flag, and the table's keyed content fingerprint
//! must be new ([`TableKey`]). Totals-only and no-total tables never teach: two opposite misreads
//! cancel in a sum. Inside such a table a cell teaches when reader A equals B0 (IndicB with font
//! templates only, recomputed in the parent) and equals the B the worker recorded, that B did not
//! come from the memory, the strict format held and the cell was never error-flagged; or when the
//! user typed its value; or when the user accepted a suggestion that did not come from this
//! memory. Text-layer cells, memory reads and accepted memory suggestions never teach: the memory
//! never sees its own answers, and reader A (fixed, sha256-pinned weights) never sees the memory.
//! Only Arabic-Indic glyphs are learned ([`crate::Calibration::learning`]).
//!
//! The font-template label guard (council M4: an OCR label the font templates contradict 5/5 is
//! not stored) is kept, but for Arabic-Indic it is **not** a poisoning defence (council F4): an
//! OCR cell teaches only when B0 read its label, and B0 *is* the font-template kNN that M4
//! consults, so a glyph that really fooled B0 into label L has L as its font-template top class
//! and M4 cannot fire. It still guards labels that did not come from B0 (accepted suggestions),
//! and a font list in the parent that differs from the worker's. The defences against a crafted
//! glyph are the phase-2 rules R3–R6 ([`crate::phase2`]) and this trust rule.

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

    pub(crate) const fn idx(self) -> usize {
        match self {
            Script::ArabicIndic => 0,
            Script::Western => 1,
        }
    }
}

/// The keyed content fingerprint of one table (council C.2), made by the caller:
///
/// `HMAC-SHA256(k_fp, TableContent::message())[..8]` ([`TableKey::from_mac`]), where
/// `k_fp = HMAC-SHA256(install secret, "instaconvert/glyphmem@1 fingerprint")` is derived from
/// the DPAPI-protected install secret by its own label: never the file's MAC key, never sent to
/// the worker. Computed in the parent from the *reviewed* document, so a rescan, a re-save,
/// another crop or another DPI of the same statement (same reviewed values) gives the same key
/// and is refused. Unkeyed, it would let anyone holding a copy of the memory file confirm that
/// this PC processed a given statement; keyed, the memory never sees anything about the table but
/// eight pseudo-random bytes.
///
/// Residual (documented, council C.2): a rescan of only some pages of a statement has other
/// balances and another row count, so it counts as a different statement. Its labels are honest
/// under the trust rule, and R3's two-neighbour vote and R5 still apply. A key evicted from the
/// [`crate::MAX_SEEN`] ring can be learned again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TableKey(pub [u8; 8]);

impl TableKey {
    /// The first 8 bytes of the caller's HMAC-SHA256 of [`TableContent::message`].
    pub fn from_mac(mac: &[u8; 32]) -> Self {
        let mut k = [0u8; 8];
        k.copy_from_slice(&mac[..8]);
        Self(k)
    }
}

/// What a table's content fingerprint covers (council C.2), taken from the reviewed document
/// (no open flags). The caller MACs [`TableContent::message`]; this crate fixes the encoding so
/// that it is the same on every PC and in every version (a test pins it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableContent {
    pub shape: Shape,
    /// Minor-unit exponent of the table's currency: every amount is encoded in units of
    /// 10^-exponent.
    pub exponent: u8,
    pub opening: Option<Money>,
    pub closing: Option<Money>,
    /// Data rows in document order: debit, credit, balance.
    pub rows: Vec<[Option<Money>; 3]>,
}

/// Domain separation for the fingerprint message.
pub const FINGERPRINT_DOMAIN: &[u8] = b"glyphmem-fp@1";

impl TableContent {
    /// The exact bytes to MAC: `"glyphmem-fp@1"`, shape (1 byte: balance 0, totals-only 1,
    /// no-total 2), exponent (1 byte), opening, closing, the data-row count (u64 LE), then per
    /// data row debit, credit, balance. Each amount is 1 byte (0 absent, 1 present) followed, when
    /// present, by its value in minor units at `exponent` as i128 LE. Every field has a fixed
    /// width or a tag, so two different contents never give the same bytes. `None` when an amount
    /// has more decimals than `exponent` allows, or overflows: then the table cannot be
    /// fingerprinted and must not teach.
    pub fn message(&self) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(FINGERPRINT_DOMAIN.len() + 2 + 2 * 17 + 8 + self.rows.len() * 3 * 17);
        out.extend_from_slice(FINGERPRINT_DOMAIN);
        out.push(match self.shape {
            Shape::Balance => 0,
            Shape::TotalsOnly => 1,
            Shape::NoTotal => 2,
        });
        out.push(self.exponent);
        let amount = |out: &mut Vec<u8>, m: &Option<Money>| -> Option<()> {
            match m {
                None => out.push(0),
                Some(m) => {
                    out.push(1);
                    out.extend_from_slice(&minor_at(m, self.exponent)?.to_le_bytes());
                }
            }
            Some(())
        };
        amount(&mut out, &self.opening)?;
        amount(&mut out, &self.closing)?;
        out.extend_from_slice(&(self.rows.len() as u64).to_le_bytes());
        for row in &self.rows {
            for m in row {
                amount(&mut out, m)?;
            }
        }
        Some(out)
    }
}

/// `m` in units of 10^-exponent, exactly, or `None`.
fn minor_at(m: &Money, exponent: u8) -> Option<i128> {
    if m.scale <= exponent {
        10i128.checked_pow(u32::from(exponent - m.scale))?.checked_mul(m.minor)
    } else {
        let div = 10i128.checked_pow(u32::from(m.scale - exponent))?;
        (m.minor % div == 0).then(|| m.minor / div)
    }
}

/// Where a cell's value in effect came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// Read by OCR, with no fix (council R7):
    /// - `a_equals_b0`: reader A's text equals B0, IndicB re-read **in the parent** with font
    ///   templates only (no memory);
    /// - `a_equals_recorded_b`: A's text equals the IndicB read the worker recorded in the cell;
    /// - `b_reader`: that recorded read's reader tag (`Read::reader`). A tag containing
    ///   [`crate::MEM_READ_MARK`] means the memory settled the cell: it never teaches
    ///   ([`Refusal::MemoryRead`]); an empty tag is refused as unknown;
    /// - `strict_format`: the strict number format held;
    /// - `ever_error_flagged`: an error-severity flag was ever raised on the cell (even if it was
    ///   later kept).
    Ocr { a_equals_b0: bool, a_equals_recorded_b: bool, b_reader: String, strict_format: bool, ever_error_flagged: bool },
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
    /// The table's keyed content fingerprint.
    pub key: TableKey,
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
    /// Open flags left in the document (any → nothing is learned).
    pub open_flags: usize,
    pub tables: Vec<TableLesson>,
}

/// Why a whole document taught nothing (the memory is unchanged).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocRefusal {
    /// Too many conflicts: the memory stopped learning until Forget.
    Paused,
    /// Every table that could teach was learned before (by its content fingerprint).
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
    /// Western glyphs (or any script whose learning is off).
    ScriptNotLearned,
    /// This table (by its content fingerprint) was learned before: a rescan or a re-save.
    Duplicate,
    /// The recorded IndicB read came from the memory (council R7).
    MemoryRead,
    /// The recorded IndicB read has no reader tag.
    UnknownReader,
    /// A ≠ B0 or A ≠ the recorded B.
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
            Source::Ocr { b_reader, .. } if b_reader.contains(crate::MEM_READ_MARK) => Some(Refusal::MemoryRead),
            Source::Ocr { b_reader, .. } if b_reader.trim().is_empty() => Some(Refusal::UnknownReader),
            Source::Ocr { a_equals_b0: false, .. } | Source::Ocr { a_equals_recorded_b: false, .. } => Some(Refusal::ReadsDisagree),
            Source::Ocr { strict_format: false, .. } => Some(Refusal::BadFormat),
            Source::Ocr { ever_error_flagged: true, .. } => Some(Refusal::EverFlagged),
            Source::Ocr { .. } | Source::Typed => None,
            Source::Accepted { suggested_by } if suggested_by.trim().is_empty() => Some(Refusal::UnknownSuggestion),
            Source::Accepted { suggested_by } if suggested_by.trim().starts_with("pc-memory") || suggested_by.contains(crate::MEM_READ_MARK) => {
                Some(Refusal::MemorySuggestion)
            }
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
