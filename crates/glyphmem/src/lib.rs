//! PC glyph memory, format `instaconvert/glyphmem@1` (council 2026-11-13, phase 1, step 1).
//!
//! Single-digit exemplars (IndicB's 20×20 glyph bitmap + 4 geometry numbers, 408 bytes each)
//! learned on this PC from trusted teachers only ([`teach`]), kept per script and class in
//! canonical sorted order with no link to any cell, row, table, page, document or time, and used
//! only as a suggest-only third read tagged [`TAG`] ([`recall`]).
//!
//! Pure library: no files, no keys, no clock. The platform crate stores the sealed bytes,
//! computes and checks the MAC with its DPAPI-held key, and clears the file on Forget or on any
//! [`Rejected`] read.
//!
//! Safety limits (each tested): at most [`PER_CLASS_PER_DOCUMENT`] exemplars per class and
//! [`PER_DOCUMENT`] in all from one document; a new exemplar is *pending* until a later,
//! different document gives a near-duplicate with the same label; a near-duplicate with a
//! different label removes both and counts a conflict; after [`PAUSE_AFTER_CONFLICTS`]
//! conflicts the memory pauses itself until Forget; a document already learned (by its keyed
//! fingerprint) is refused; a glyph farther than [`VOTE_DISTANCE`] from every exemplar gets no
//! vote; the file never exceeds [`MAX_FILE_BYTES`].

mod b64;
mod format;
mod memory;
pub mod recall;
mod row;
pub mod teach;

pub use format::Rejected;
pub use memory::{ClassStats, Memory, Stats};
pub use recall::{Recall, Suggestion, suggest};
pub use row::{D, ROW_BYTES};
pub use teach::{CellGlyphs, CellLesson, DocKey, DocRefusal, LearnReport, Lesson, Refusal, Script, Source, TableLesson, glyph_features};

/// Schema id written into every memory file.
pub const SCHEMA: &str = "instaconvert/glyphmem@1";
/// Version of IndicB's `components()`/`feats()` the stored rows were made with. Any change
/// there (S, D, geometry scale, thresholds) must bump it; a file with another value is dropped.
/// (Council step 1 wants this next to `glyphs::feats`; it lives here until vision moves it.)
pub const FEAT_VERSION: &str = "cc-s20-geo4@1";
/// Reader tag of the memory's third read.
pub const TAG: &str = "pc-memory@v1";

/// The file cap (also what the platform's capped read uses).
pub const MAX_FILE_BYTES: usize = 4 * 1024 * 1024;
pub const PER_CLASS_PER_DOCUMENT: usize = 4;
pub const PER_DOCUMENT: usize = 32;
pub const MAX_PENDING_PER_CLASS: usize = 128;
pub const MAX_ACTIVE_PER_CLASS: usize = 256;
/// All exemplars, both scripts (council W4). Keeps the sealed file under [`MAX_FILE_BYTES`].
pub const MAX_EXEMPLARS: usize = 7_200;
/// Keyed fingerprints of learned documents kept for the duplicate refusal.
pub const MAX_SEEN: usize = 256;
pub const PAUSE_AFTER_CONFLICTS: u32 = 8;

/// τ_q: two glyphs this close (squared L2 on dequantized features) are the same shape.
/// Provisional: on rendered fonts (Noto/DejaVu, this crate's calibration run) same-class glyphs
/// of one font have a median nearest distance of about 2 and other classes are rarely under 12.
/// The step-0 spike calibrates it on the calib split.
pub const NEAR_DUPLICATE: f32 = 1.0;
/// τ_d: a glyph whose nearest active exemplar is farther than this gets no memory vote.
/// Provisional like [`NEAR_DUPLICATE`]; to be calibrated on the calib split (never the gate
/// split) and recorded next to `AUDIT_SHARE` (council M3).
pub const VOTE_DISTANCE: f32 = 8.0;

#[cfg(test)]
mod tests;
