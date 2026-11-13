//! PC glyph memory, format `instaconvert/glyphmem@1` (councils 2026-11-13, first and second
//! sitting; `glyphmem@1` is unreleased and was edited in place for the second).
//!
//! Single-digit exemplars (IndicB's 20×20 glyph bitmap + 4 geometry numbers, 408 bytes each)
//! learned on this PC from trusted teachers only ([`teach`]), kept per class in canonical sorted
//! order with no link to any cell, row, table, page, document or time. Arabic-Indic only: Western
//! learning is off ([`Calibration::learning`]), its object in the file stays empty.
//!
//! Two uses, both pure functions of the stored exemplars:
//! - [`phase2`]: the B_mem read (council R1–R5). It may only make reader B agree with reader A's
//!   exact text on a cell where A and B0 (B with font templates only) disagree, under a per-glyph
//!   cut-off, a local memory quorum, a vote share and a margin, on a page where the memory first
//!   reproduced the page's own agreed cells. It never proposes a third value. Shadow mode computes
//!   it and only counts ([`Shadow`]); live use also needs [`PHASE2`] and no overturn
//!   ([`Memory::phase2_live`]).
//! - [`recall::suggest`]: the first sitting's suggest-only third read, kept as a library function
//!   for the simulation; the product does not show memory suggestions.
//!
//! Pure library: no files, no keys, no clock. The platform crate stores the sealed bytes,
//! computes and checks the MAC with its DPAPI-held key, computes each table's keyed content
//! fingerprint ([`TableContent::message`], [`TableKey`]), and clears the file on Forget or on any
//! [`Rejected`] read. The worker never sees the memory.
//!
//! Safety limits (each tested): at most [`PER_CLASS_PER_DOCUMENT`] exemplars per class and
//! [`PER_DOCUMENT`] in all from one document; a new exemplar is *pending* until a later document
//! with another table fingerprint gives a near-duplicate (within τ_q) with the same label; a
//! near-duplicate with a different label removes both and counts a conflict; after
//! [`PAUSE_AFTER_CONFLICTS`] conflicts the memory pauses itself until Forget; a table already
//! learned (by its keyed content fingerprint, so a rescan too) is refused; per class at most
//! [`MAX_ACTIVE_PER_CLASS`] active and [`MAX_PENDING_PER_CLASS`] pending, [`MAX_EXEMPLARS`] in
//! all, and the sealed file is at most [`MAX_SEALED_BYTES`] in the worst case (checked at
//! compile time).

mod b64;
mod calib;
mod format;
mod memory;
pub mod phase2;
pub mod recall;
mod row;
pub mod teach;

pub use calib::{CALIBRATION, Calibration, calibration};
pub use format::Rejected;
pub use memory::{ClassStats, Memory, Shadow, Stats};
pub use phase2::{Competence, Page, Rules, Settled, competence, settle};
pub use recall::{Recall, Suggestion, suggest};
pub use row::{D, ROW_BYTES};
pub use teach::{CellGlyphs, CellLesson, DocRefusal, LearnReport, Lesson, Refusal, Script, Source, TableContent, TableKey, TableLesson, glyph_features};

/// Schema id written into every memory file.
pub const SCHEMA: &str = "instaconvert/glyphmem@1";
/// Version of IndicB's `components()`/`feats()` the stored rows were made with. Any change
/// there (S, D, geometry scale, thresholds) must bump it; a file with another value is dropped.
/// (Council step 1 wants this next to `glyphs::feats`; it lives here until vision moves it.)
pub const FEAT_VERSION: &str = "cc-s20-geo4@1";
/// Reader tag of the first sitting's suggest-only third read ([`recall`]).
pub const TAG: &str = "pc-memory@v1";
/// Reader tag of IndicB's read on a cell the memory settled (council R2). `Read::reader` is a
/// string, so the canonical document's schema does not change.
pub const MEM_READ_TAG: &str = "indic-knn+pcmem@1";
/// A reader tag containing this came from the memory: such a read never teaches (council R7).
pub const MEM_READ_MARK: &str = "+pcmem";

/// Phase 2 (memory inside IndicB) in the product. Off until the council's gate passes; turning
/// it off again in a train release is the global rollback (council R9e). Shadow mode does not
/// read it: [`phase2::settle`] always computes, only [`Memory::phase2_live`] consults it.
pub const PHASE2: bool = false;

/// The platform's capped read (and this crate's refusal) for files on disk. It stays above
/// [`MAX_SEALED_BYTES`] as headroom for an additive schema change.
pub const MAX_FILE_BYTES: usize = 4 * 1024 * 1024;
/// The most [`Memory::seal`] can ever write (council C.1: 3 MiB).
pub const MAX_SEALED_BYTES: usize = 3 * 1024 * 1024;
pub const PER_CLASS_PER_DOCUMENT: usize = 4;
pub const PER_DOCUMENT: usize = 32;
/// Per class. If Western learning is ever enabled, these halve to 128 / 64 so that the total
/// stays [`MAX_EXEMPLARS`] (council C.1; a compile-time assertion below holds it).
pub const MAX_PENDING_PER_CLASS: usize = 128;
pub const MAX_ACTIVE_PER_CLASS: usize = 256;
/// All exemplars: 14 classes × (256 + 128), Arabic-Indic only.
pub const MAX_EXEMPLARS: usize = 5_376;
/// Keyed table fingerprints kept for the duplicate refusal (512 × 8 bytes = 4 KiB).
pub const MAX_SEEN: usize = 512;
pub const PAUSE_AFTER_CONFLICTS: u32 = 8;

/// Classes per script (IndicB's vocabulary: 10 digits and `, . / -`).
pub(crate) const NCLASS: usize = engine_indic_digits::VOC.len();

const fn b64_len(bytes: usize) -> usize {
    bytes.div_ceil(3) * 4
}

/// Digits of the largest value of each counter type.
const U64_DIGITS: usize = 20;
const U32_DIGITS: usize = 10;

/// The size of the largest file [`Memory::seal`] can write: every learning script's classes
/// full, every counter at its maximum, `seen` full. A test seals exactly that memory and checks
/// this number byte for byte.
pub const WORST_CASE_SEALED_BYTES: usize = {
    // "<c>":{"active":"<b64>","pending":"<b64>"}
    let class = "\"0\":{\"active\":\"\",\"pending\":\"\"}".len() + b64_len(MAX_ACTIVE_PER_CLASS * ROW_BYTES) + b64_len(MAX_PENDING_PER_CLASS * ROW_BYTES);
    let mut learning = 0;
    let mut i = 0;
    while i < CALIBRATION.len() {
        if CALIBRATION[i].learning {
            learning += 1;
        }
        i += 1;
    }
    let classes = learning * (NCLASS * class + (NCLASS - 1));
    "{\"schema\":\"\",\"feat\":\"\",\"gen\":,\"scripts\":{\"arabic-indic\":{\"classes\":{}},\"western\":{\"classes\":{}}},\
     \"conflicts\":,\"overturns\":,\"shadow\":{\"would_resolve\":,\"would_resolve_overturned\":,\"competence_pass\":,\
     \"competence_fail\":},\"seen\":\"\",\"mac\":\"\"}"
        .len()
        + SCHEMA.len()
        + FEAT_VERSION.len()
        + U64_DIGITS
        + classes
        + U32_DIGITS
        + 5 * U64_DIGITS
        + b64_len(MAX_SEEN * 8)
        + 64
};

const _: () = {
    // Council C.1: the worst case fits in 3 MiB, under the 4 MiB read cap.
    assert!(WORST_CASE_SEALED_BYTES <= MAX_SEALED_BYTES);
    assert!(MAX_SEALED_BYTES <= MAX_FILE_BYTES);
    // The per-class caps of every learning script, summed, are exactly the total cap: no class
    // can be starved by another and the total is reachable.
    let mut learning = 0;
    let mut i = 0;
    while i < CALIBRATION.len() {
        if CALIBRATION[i].learning {
            learning += 1;
        }
        i += 1;
    }
    assert!(learning * NCLASS * (MAX_ACTIVE_PER_CLASS + MAX_PENDING_PER_CLASS) == MAX_EXEMPLARS);
};

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_phase2;
