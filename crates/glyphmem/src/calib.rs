//! Per-script distances, calibrated on the calib split (calib fonts, never the gate's) by the
//! memory simulation, which alone writes `bench/memory/calib.json`. A test compares this table
//! with that file whenever it is present (`GLYPHMEM_REQUIRE_CALIB=1` makes its absence fail).
//!
//! All distances are squared L2 on IndicB's features (`glyphs::feats`), the metric of its kNN.
//! Per script the calibration measures, for each correctly labelled teaching glyph, the nearest
//! glyph of the same class in another document (`same`) and of another class in another document
//! (`other`). Recorded here: p50 of that gives τ_q, p99(same) and p01(other) give τ_d.
//!
//! Expected shape of `bench/memory/calib.json` (the simulation's `calibration` object, also
//! accepted nested under a top-level `"calibration"` key):
//!
//! ```json
//! {"arabic_indic": {"tau_q": 0.326, "same_p10_p50_p90_p99": [_, _, _, 9.68], "other_p01_p10_p50": [33.2, _, _], "mu": 2.0},
//!  "western":      {"tau_q": 2.67,  "same_p10_p50_p90_p99": [_, _, _, 25.0], "other_p01_p10_p50": [24.9, _, _]}}
//! ```
//!
//! `mu` is optional until the calibration run calibrates it (council R3: the smallest margin with
//! 0 wrong changes on calib); without it the test checks the starting value 2.0.

use crate::teach::Script;

/// The calibrated constants of one script.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Calibration {
    pub script: Script,
    /// Whether glyphs of this script are learned at all. A script may learn only when its
    /// calibration separates the classes (`same_p99 < other_p01`, tested). Western does not
    /// (council F5) and no product reader could use a Western memory (Western B is `NumB`, not a
    /// kNN), so Western learning is off and its classes stay empty in the file.
    pub learning: bool,
    /// τ_q: two glyphs this close are the same shape (a near-duplicate confirms or conflicts).
    /// The simulation's rule: min(p50(same), p01(other) / 2).
    pub near_duplicate: f32,
    /// p99 of the same-class nearest distance on calib.
    pub same_p99: f32,
    /// p01 of the other-class nearest distance on calib.
    pub other_p01: f32,
    /// μ (council R3): a changed glyph's nearest glyph of any other class must be at least μ ×
    /// the nearest winning-class memory distance. Starts at 2.0 until calibrated.
    pub mu: f32,
}

impl Calibration {
    /// τ_d (council R3): min(p99 same-class NN, 0.5 × p01 other-class NN). A glyph farther than
    /// this from the memory's exemplars of a class gets no memory vote for it.
    pub const fn vote_distance(&self) -> f32 {
        self.same_p99.min(0.5 * self.other_p01)
    }
}

/// Indexed by `Script::idx`. Values: council 2026-11-13 (second sitting), from the step-0
/// calibration (indic τ_q 0.326, p99 same 9.68, p01 other 33.2; Western 2.67 / 25.0 / 24.9).
pub const CALIBRATION: [Calibration; 2] = [
    Calibration { script: Script::ArabicIndic, learning: true, near_duplicate: 0.326, same_p99: 9.68, other_p01: 33.2, mu: 2.0 },
    Calibration { script: Script::Western, learning: false, near_duplicate: 2.67, same_p99: 25.0, other_p01: 24.9, mu: 2.0 },
];

pub const fn calibration(script: Script) -> &'static Calibration {
    &CALIBRATION[script.idx()]
}
