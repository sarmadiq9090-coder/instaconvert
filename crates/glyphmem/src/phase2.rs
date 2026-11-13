//! Phase 2: the memory inside IndicB (council 2026-11-13, second sitting, rules R1–R9).
//!
//! What this module decides, as pure functions of the font templates, the memory's **active**
//! exemplars and one page's pixels and reads:
//!
//! - **R1 scope.** Arabic-Indic digit cells only, IndicB's read only. Nothing here reads or
//!   returns anything for IndicA, NumA/NumB, the text layer or any value or fix.
//! - **R2 settle, never create.** [`settle`] returns either a read whose text is reader A's exact
//!   text (character for character, separators included), tagged [`MEM_READ_TAG`], or nothing.
//!   It answers only on a cell where A and B0 (IndicB with font templates only) disagree, so the
//!   memory can only remove a disagreement flag. It never proposes a third value.
//! - **R3 per-glyph cut-off and local quorum.** For every glyph where B_mem (kNN over font
//!   templates + active memory, K = 5) differs from B0: the nearest memory exemplar of the
//!   winning class is within τ_d; at least 2 of the 5 neighbours are memory exemplars of that
//!   class within τ_d; the vote share is ≥ 0.8; and the nearest glyph of any other class (font or
//!   memory) is ≥ μ × that nearest memory distance (and strictly farther). One failing glyph and
//!   the whole cell keeps B0. Pending exemplars never vote: the caller passes
//!   [`crate::Memory::templates`], which holds active ones only.
//! - **R5 page competence.** [`competence`]: on the page's cells where A = B0 (strict format,
//!   Arabic-Indic), the memory-only read must have a say (nearest exemplar of its class within
//!   τ_d) on ≥ 8 glyphs and contradict none of them; otherwise the memory is off for the page.
//!   [`Page`] applies it before any [`settle`].
//!
//! What the caller (parent process, never the worker) still does:
//!
//! - **R4 arithmetic coverage.** Only debit, credit or balance cells of a `Shape::Balance` table.
//!   After `pipeline::revalidate` with the settled read, the row and its neighbours must pass every
//!   balance check, the table difference must be exactly 0 and the row must have no other open
//!   error flag; otherwise the cell goes back to B0 and is revalidated again. Never in
//!   totals-only or no-total tables.
//! - **R7 anti-echo.** The settled read carries [`MEM_READ_TAG`]; a cell whose B carries it never
//!   teaches unless the user typed it ([`crate::Source::Ocr`], [`crate::Refusal::MemoryRead`]).
//! - **R8 High accuracy.** B_mem replaces B0 as the IndicB voter only when R2–R5 hold; it never
//!   adds a voter.
//! - **R9 rollback.** Live use needs [`crate::Memory::phase2_live`] ([`crate::PHASE2`], not
//!   paused, no overturn); shadow mode calls the same functions and only counts
//!   ([`crate::Memory::record_shadow`]).

use engine_indic_digits::harvest::to_label;
use engine_indic_digits::{Templates, VOC, indic_string};
use model::Read;
use ocr_common::Crop;

use crate::calib::calibration;
use crate::row::Feat;
use crate::teach::{Script, glyph_features};
use crate::{MEM_READ_TAG, NCLASS};

/// Neighbours per glyph, as in IndicB's kNN.
pub const K: usize = 5;
/// Minimum vote share of a changed glyph's class.
pub const MIN_SHARE: f32 = 0.8;
/// Memory exemplars of the winning class, within τ_d, among the K neighbours of a changed glyph.
pub const MIN_MEMORY_NEIGHBOURS: usize = 2;
/// Glyphs on which the memory must have a say before it may act on a page (R5).
pub const MIN_COMPETENCE_GLYPHS: usize = 8;

/// The phase-2 thresholds. The product uses [`Rules::arabic_indic`]; the simulation may change a
/// field for an ablation (council S4). Any NaN, a negative τ_d or μ refuses everything.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rules {
    /// τ_d (squared L2). `f32::INFINITY` = no cut-off (ablation only).
    pub tau_d: f32,
    /// μ, the margin factor.
    pub mu: f32,
    pub min_share: f32,
    pub min_memory_neighbours: usize,
    pub min_competence_glyphs: usize,
}

impl Rules {
    /// The calibrated Arabic-Indic rules ([`crate::CALIBRATION`]).
    pub const fn arabic_indic() -> Self {
        let c = calibration(Script::ArabicIndic);
        Self {
            tau_d: c.vote_distance(),
            mu: c.mu,
            min_share: MIN_SHARE,
            min_memory_neighbours: MIN_MEMORY_NEIGHBOURS,
            min_competence_glyphs: MIN_COMPETENCE_GLYPHS,
        }
    }

    fn valid(&self) -> bool {
        !self.tau_d.is_nan() && self.tau_d >= 0.0 && !self.mu.is_nan() && self.mu >= 0.0 && !self.min_share.is_nan()
    }
}

impl Default for Rules {
    fn default() -> Self {
        Self::arabic_indic()
    }
}

/// A cell the memory settled: IndicB's new read (A's exact text, tag [`MEM_READ_TAG`], no
/// alternatives) and how many glyphs it changed against B0.
#[derive(Debug, Clone, PartialEq)]
pub struct Settled {
    pub read: Read,
    pub changed: usize,
}

/// The R5 result for one page.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Competence {
    /// Glyphs of the page's A = B0 cells on which the memory-only read had a say.
    pub say: usize,
    /// Of those, glyphs it read as another class than the agreed label.
    pub contradicted: usize,
    /// The memory may act on this page.
    pub passed: bool,
}

/// The neighbourhood of one glyph in font templates + memory.
pub(crate) struct Near {
    /// The K nearest rows, nearest first: (squared distance, class, from memory).
    pub(crate) best: Vec<(f32, usize, bool)>,
    /// Nearest row of each class, either set.
    pub(crate) any: [f32; NCLASS],
    /// Nearest memory row of each class.
    pub(crate) mem: [f32; NCLASS],
}

/// One scan over `font` then `memory`, with IndicB's distance formula and its tie rule (earlier
/// rows win ties), so that with an empty memory the vote equals `font.classify`.
pub(crate) fn near(font: &Templates, memory: &Templates, f: &Feat) -> Near {
    let fn2: f32 = f.iter().map(|v| v * v).sum();
    let mut n = Near { best: Vec::with_capacity(K + 1), any: [f32::INFINITY; NCLASS], mem: [f32::INFINITY; NCLASS] };
    for (set, from_memory) in [(font, false), (memory, true)] {
        for (i, t) in set.x.iter().enumerate() {
            let (Some(&label), Some(&norm)) = (set.y.get(i), set.norms.get(i)) else { break };
            let label = usize::from(label);
            if label >= NCLASS {
                continue;
            }
            let dot: f32 = t.iter().zip(f.iter()).map(|(a, b)| a * b).sum();
            let d = fn2 - 2.0 * dot + norm;
            n.any[label] = n.any[label].min(d);
            if from_memory {
                n.mem[label] = n.mem[label].min(d);
            }
            if n.best.len() < K || d < n.best[n.best.len() - 1].0 {
                let pos = n.best.iter().position(|b| d < b.0).unwrap_or(n.best.len());
                n.best.insert(pos, (d, label, from_memory));
                n.best.truncate(K);
            }
        }
    }
    n
}

/// IndicB's vote on the K neighbours: (class, share). Ties go to the nearest neighbour's class.
pub(crate) fn vote(best: &[(f32, usize, bool)]) -> (usize, f32) {
    let k = best.len().max(1) as f32;
    let mut votes = [0u32; NCLASS];
    for (_, l, _) in best {
        votes[*l] += 1;
    }
    let nearest = best.first().map_or(0, |b| b.1);
    let p = (0..NCLASS).max_by_key(|&i| (votes[i], i == nearest)).unwrap_or(0);
    (p, votes[p] as f32 / k)
}

fn printed(classes: &[usize]) -> String {
    indic_string(&classes.iter().map(|&c| VOC[c]).collect::<String>())
}

/// The B_mem read of one Arabic-Indic cell (R2, R3), without the page check (use [`Page`] in the
/// product). `a` is reader A's text and `recorded_b` the IndicB text the worker recorded, both as
/// printed. Returns a read only when A and B disagree, the parent's B0 (`font` alone) reproduces
/// `recorded_b` exactly (otherwise the parent and the worker saw different fonts: no action),
/// every glyph B_mem changes passes R3, and B_mem's text is exactly `a`. `memory` = the active
/// exemplars ([`crate::Memory::templates`]); empty → nothing.
pub fn settle(rules: &Rules, font: &Templates, memory: &Templates, crop: &Crop, a: &str, recorded_b: &str) -> Option<Settled> {
    if a == recorded_b || font.is_empty() || memory.is_empty() || !rules.valid() {
        return None;
    }
    let feats = glyph_features(crop);
    if feats.is_empty() || feats.len() != a.chars().count() {
        return None;
    }
    let b0: Vec<usize> = feats.iter().map(|f| font.classify(f).0).collect();
    if printed(&b0) != recorded_b {
        return None;
    }
    let (mut classes, mut p_min, mut changed) = (Vec::with_capacity(feats.len()), 1.0f32, 0);
    for (f, &b0_class) in feats.iter().zip(&b0) {
        let n = near(font, memory, f);
        let (class, share) = vote(&n.best);
        if class != b0_class {
            let d_mem = n.mem[class];
            let quorum = n.best.iter().filter(|(d, l, m)| *m && *l == class && *d <= rules.tau_d).count();
            let other = (0..NCLASS).filter(|&l| l != class).map(|l| n.any[l]).fold(f32::INFINITY, f32::min);
            let ok = d_mem <= rules.tau_d && quorum >= rules.min_memory_neighbours && share >= rules.min_share && other >= rules.mu * d_mem && other > d_mem;
            if !ok {
                return None;
            }
            changed += 1;
        }
        p_min = p_min.min(share);
        classes.push(class);
    }
    (changed > 0 && printed(&classes) == a).then(|| Settled { read: Read { reader: MEM_READ_TAG.into(), raw: a.to_string(), p_min, alts: vec![] }, changed })
}

/// The R5 page check. `agreed` = the page's Arabic-Indic cells where A = B0 with the strict format
/// held: (crop, text as printed). Cells whose glyphs do not match their text one-to-one are
/// skipped. The memory-only read (kNN on `memory` alone) has a say on a glyph when its nearest
/// exemplar of the class it votes for is within τ_d.
pub fn competence<'c>(rules: &Rules, memory: &Templates, agreed: impl IntoIterator<Item = (&'c Crop, &'c str)>) -> Competence {
    let none = Templates::default();
    let mut c = Competence::default();
    if memory.is_empty() {
        return c;
    }
    for (crop, text) in agreed {
        let labels: Option<Vec<usize>> =
            text.chars().filter(|ch| !ch.is_whitespace()).map(|ch| to_label(ch).and_then(|l| VOC.iter().position(|v| *v == l))).collect();
        let Some(labels) = labels else { continue };
        let feats = glyph_features(crop);
        if labels.is_empty() || feats.len() != labels.len() {
            continue;
        }
        for (f, label) in feats.iter().zip(labels) {
            let n = near(&none, memory, f);
            let (class, _) = vote(&n.best);
            if n.mem[class] <= rules.tau_d {
                c.say += 1;
                if class != label {
                    c.contradicted += 1;
                }
            }
        }
    }
    c.passed = rules.valid() && c.say >= rules.min_competence_glyphs && c.contradicted == 0;
    c
}

/// One page in phase 2: R5 first, then R2/R3 per cell. Built in the parent from the parent's font
/// templates and the memory's active exemplars.
#[derive(Debug, Clone)]
pub struct Page<'a> {
    rules: Rules,
    font: &'a Templates,
    memory: &'a Templates,
    competence: Competence,
}

impl<'a> Page<'a> {
    /// With the calibrated rules. `agreed` as for [`competence`].
    pub fn new<'c>(font: &'a Templates, memory: &'a Templates, agreed: impl IntoIterator<Item = (&'c Crop, &'c str)>) -> Self {
        Self::with_rules(Rules::arabic_indic(), font, memory, agreed)
    }

    pub fn with_rules<'c>(rules: Rules, font: &'a Templates, memory: &'a Templates, agreed: impl IntoIterator<Item = (&'c Crop, &'c str)>) -> Self {
        let competence = competence(&rules, memory, agreed);
        Self { rules, font, memory, competence }
    }

    /// Count `competence().passed` into [`crate::Shadow::competence_pass`] or `competence_fail`.
    pub fn competence(&self) -> Competence {
        self.competence
    }

    /// [`settle`], or nothing when the page failed R5.
    pub fn settle(&self, crop: &Crop, a: &str, recorded_b: &str) -> Option<Settled> {
        if !self.competence.passed {
            return None;
        }
        settle(&self.rules, self.font, self.memory, crop, a, recorded_b)
    }
}
