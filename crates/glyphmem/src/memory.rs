//! The memory itself and how a lesson changes it. Every step works on the document's glyphs in
//! canonical (sorted) order and on pairs of glyphs, never on arrival order, so learning two
//! documents in either order gives the same memory, byte for byte.

use std::collections::{BTreeSet, HashSet};

use engine_indic_digits::{Templates, VOC};
use serde::Serialize;

use crate::row::{Feat, Row, dequantize, dist2, quantize};
use crate::teach::{DocRefusal, LearnReport, Lesson, Refusal, Script, Source, printed};
use crate::{
    MAX_ACTIVE_PER_CLASS, MAX_EXEMPLARS, MAX_PENDING_PER_CLASS, MAX_SEEN, NEAR_DUPLICATE, PAUSE_AFTER_CONFLICTS, PER_CLASS_PER_DOCUMENT, PER_DOCUMENT,
};

pub(crate) const NCLASS: usize = VOC.len();

/// One class of one script. Both lists are kept sorted (canonical order).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Class {
    pub active: Vec<Row>,
    /// Exemplar and the tag of the document that taught it ([`crate::DocKey`]).
    pub pending: Vec<(Row, u8)>,
}

/// The PC glyph memory. Holds no cell, page, document, file name, amount, date or time:
/// per script and class only sorted exemplars, a write counter, the conflict count and the
/// keyed fingerprints of documents already learned (sorted, at most 256).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Memory {
    pub(crate) generation: u64,
    pub(crate) conflicts: u32,
    pub(crate) seen: BTreeSet<[u8; 8]>,
    pub(crate) classes: [[Class; NCLASS]; 2],
}

impl Default for Memory {
    fn default() -> Self {
        Self::new()
    }
}

/// Counts for the Settings page (no pictures).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Stats {
    pub paused: bool,
    pub conflicts: u32,
    pub documents: usize,
    pub active: usize,
    pub pending: usize,
    pub classes: Vec<ClassStats>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClassStats {
    pub script: Script,
    /// As printed in that script.
    pub glyph: char,
    pub active: usize,
    pub pending: usize,
}

/// Where an existing exemplar sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Slot {
    /// (script, class, index)
    Active(usize, usize, usize),
    Pending(usize, usize, usize),
}

struct Candidate {
    script: usize,
    class: usize,
    row: Row,
    feat: Feat,
}

impl Memory {
    /// An empty memory (also what Forget leaves).
    pub fn new() -> Self {
        Self { generation: 0, conflicts: 0, seen: BTreeSet::new(), classes: std::array::from_fn(|_| std::array::from_fn(|_| Class::default())) }
    }

    /// Too many conflicts: the memory neither learns nor answers until Forget.
    pub fn is_paused(&self) -> bool {
        self.conflicts >= PAUSE_AFTER_CONFLICTS
    }

    pub fn active_len(&self) -> usize {
        self.classes.iter().flatten().map(|c| c.active.len()).sum()
    }

    pub fn pending_len(&self) -> usize {
        self.classes.iter().flatten().map(|c| c.pending.len()).sum()
    }

    pub fn len(&self) -> usize {
        self.active_len() + self.pending_len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn stats(&self) -> Stats {
        let mut classes = Vec::new();
        for s in Script::ALL {
            for (l, c) in self.classes[s.idx()].iter().enumerate() {
                if !c.active.is_empty() || !c.pending.is_empty() {
                    classes.push(ClassStats { script: s, glyph: printed(s, l), active: c.active.len(), pending: c.pending.len() });
                }
            }
        }
        Stats {
            paused: self.is_paused(),
            conflicts: self.conflicts,
            documents: self.seen.len(),
            active: self.active_len(),
            pending: self.pending_len(),
            classes,
        }
    }

    /// Learn from one reviewed document. `font` = IndicB's font templates
    /// (`engine_indic_digits::templates()`), used to refuse Arabic-Indic glyphs whose label they
    /// contradict unanimously; typed values are exempt. On `Ok` the memory may have changed
    /// (the caller saves it); on `Err` it has not.
    pub fn learn(&mut self, lesson: &Lesson, font: Option<&Templates>) -> Result<LearnReport, DocRefusal> {
        if self.is_paused() {
            return Err(DocRefusal::Paused);
        }
        if self.seen.contains(&lesson.key.0) {
            return Err(DocRefusal::Duplicate);
        }
        if lesson.open_flags > 0 {
            return Err(DocRefusal::OpenFlags);
        }
        let mut report = LearnReport::default();
        let tag = lesson.key.tag();

        // 1. The trust rule, then the font-template label guard.
        let mut offered: [[Vec<Row>; NCLASS]; 2] = std::array::from_fn(|_| std::array::from_fn(|_| Vec::new()));
        for table in &lesson.tables {
            let table_refusal = table.refusal();
            for cell in &table.cells {
                if let Some(r) = table_refusal.or_else(|| cell.source.refusal()) {
                    report.refuse(r, cell.glyphs.len());
                    continue;
                }
                let typed = cell.source == Source::Typed;
                for (f, label) in &cell.glyphs.glyphs {
                    let label = usize::from(*label);
                    if label >= NCLASS {
                        continue;
                    }
                    if !typed
                        && cell.script == Script::ArabicIndic
                        && let Some(t) = font
                        && !t.is_empty()
                    {
                        let (p, share, _) = t.classify(f);
                        if p != label && share >= 1.0 {
                            report.refuse(Refusal::FontContradicts, 1);
                            continue;
                        }
                    }
                    offered[cell.script.idx()][label].push(quantize(f));
                }
            }
        }

        // 2. Quotas, in canonical order: identical rows count once; then round-robin over the
        // classes, the smallest rows first, at most 4 per class and 32 in all.
        for class in offered.iter_mut().flatten() {
            class.sort_unstable();
            class.dedup();
        }
        let mut chosen: Vec<Candidate> = Vec::new();
        for k in 0..PER_CLASS_PER_DOCUMENT {
            for (s, classes) in offered.iter().enumerate() {
                for (c, rows) in classes.iter().enumerate() {
                    if let Some(row) = rows.get(k)
                        && chosen.len() < PER_DOCUMENT
                    {
                        chosen.push(Candidate { script: s, class: c, row: *row, feat: dequantize(row) });
                    }
                }
            }
        }
        let offered_n: usize = offered.iter().flatten().map(Vec::len).sum();
        report.refuse(Refusal::OverQuota, offered_n - chosen.len());

        // 3. Glyphs of this document that look alike but disagree on the label: neither is kept.
        let mut alive = vec![true; chosen.len()];
        for i in 0..chosen.len() {
            for j in i + 1..chosen.len() {
                let (a, b) = (&chosen[i], &chosen[j]);
                if a.script == b.script && a.class != b.class && dist2(&a.feat, &b.feat) <= NEAR_DUPLICATE {
                    alive[i] = false;
                    alive[j] = false;
                }
            }
        }
        report.refuse(Refusal::InconsistentInDocument, alive.iter().filter(|a| !**a).count());

        // 4. Pairs with what the memory held before this document.
        let existing: Vec<(Slot, usize, Feat, Option<u8>)> = self.slots();
        let mut removed: HashSet<Slot> = HashSet::new();
        let mut pairs: u32 = 0;
        let mut verdict: Vec<(bool, Vec<Slot>, bool)> = Vec::with_capacity(chosen.len()); // (conflict, matches, known)
        for (g, ok) in chosen.iter().zip(&alive) {
            let (mut conflict, mut matches, mut known) = (false, Vec::new(), false);
            if *ok {
                for (slot, class, feat, ptag) in existing.iter().filter(|e| slot_script(e.0) == g.script) {
                    if dist2(&g.feat, feat) > NEAR_DUPLICATE {
                        continue;
                    }
                    if *class != g.class {
                        conflict = true;
                        removed.insert(*slot);
                        pairs = pairs.saturating_add(1);
                    } else if let Some(t) = ptag {
                        if *t != tag {
                            matches.push(*slot);
                        }
                    } else {
                        known = true;
                    }
                }
            }
            verdict.push((conflict, matches, known));
        }

        // 5. Apply: conflicts remove both sides; a near-duplicate of the same label from another
        // document activates both sides; anything else new waits as pending.
        let mut activate: BTreeSet<(usize, usize, usize)> = BTreeSet::new(); // pending slots to activate
        let mut new_active: Vec<(usize, usize, Row)> = Vec::new();
        let mut new_pending: Vec<(usize, usize, Row)> = Vec::new();
        for ((g, ok), (conflict, matches, known)) in chosen.iter().zip(&alive).zip(&verdict) {
            if !ok {
                continue;
            }
            if *conflict {
                report.refuse(Refusal::Conflict, 1);
                continue;
            }
            let confirmed: Vec<&Slot> = matches.iter().filter(|m| !removed.contains(m)).collect();
            if !confirmed.is_empty() {
                for m in confirmed {
                    if let Slot::Pending(s, c, i) = *m {
                        activate.insert((s, c, i));
                    }
                }
                new_active.push((g.script, g.class, g.row));
            } else if *known {
                report.refuse(Refusal::Redundant, 1);
            } else {
                new_pending.push((g.script, g.class, g.row));
            }
        }
        report.removed = removed.len();
        report.conflicts = pairs;
        report.activated = activate.len() + new_active.len();
        report.pending = new_pending.len();
        if removed.is_empty() && activate.is_empty() && new_active.is_empty() && new_pending.is_empty() {
            // Nothing to keep: the memory (and its record of documents) stays as it was.
            return Ok(report);
        }
        for s in 0..2 {
            for c in 0..NCLASS {
                let class = &mut self.classes[s][c];
                let mut active: Vec<Row> =
                    class.active.iter().enumerate().filter(|(i, _)| !removed.contains(&Slot::Active(s, c, *i))).map(|(_, r)| *r).collect();
                let mut pending = Vec::new();
                for (i, p) in class.pending.iter().enumerate() {
                    if removed.contains(&Slot::Pending(s, c, i)) {
                        continue;
                    }
                    if activate.contains(&(s, c, i)) {
                        active.push(p.0);
                    } else {
                        pending.push(*p);
                    }
                }
                active.extend(new_active.iter().filter(|n| n.0 == s && n.1 == c).map(|n| n.2));
                pending.extend(new_pending.iter().filter(|n| n.0 == s && n.1 == c).map(|n| (n.2, tag)));
                active.sort_unstable();
                pending.sort_unstable();
                evict_closest(&mut active, MAX_ACTIVE_PER_CLASS, |r| r);
                evict_closest(&mut pending, MAX_PENDING_PER_CLASS, |p| &p.0);
                *class = Class { active, pending };
            }
        }
        self.enforce_total();
        self.seen.insert(lesson.key.0);
        while self.seen.len() > MAX_SEEN {
            // Sorted keyed hashes: dropping the smallest other key is a random, order-free choice.
            let Some(drop) = self.seen.iter().find(|k| **k != lesson.key.0).copied() else { break };
            self.seen.remove(&drop);
        }
        self.generation = self.generation.saturating_add(1);
        let was_paused = self.is_paused();
        self.conflicts = self.conflicts.saturating_add(pairs);
        report.paused = !was_paused && self.is_paused();
        Ok(report)
    }

    fn slots(&self) -> Vec<(Slot, usize, Feat, Option<u8>)> {
        let mut out = Vec::with_capacity(self.len());
        for s in 0..2 {
            for (c, class) in self.classes[s].iter().enumerate() {
                out.extend(class.active.iter().enumerate().map(|(i, r)| (Slot::Active(s, c, i), c, dequantize(r), None)));
                out.extend(class.pending.iter().enumerate().map(|(i, p)| (Slot::Pending(s, c, i), c, dequantize(&p.0), Some(p.1))));
            }
        }
        out
    }

    /// Keep the whole memory under [`MAX_EXEMPLARS`] (and so the file under 4 MiB): pending
    /// exemplars go first, from the fullest class; then active ones.
    fn enforce_total(&mut self) {
        while self.len() > MAX_EXEMPLARS {
            let all = self.classes.iter_mut().flatten();
            let fullest_pending = all.max_by_key(|c| c.pending.len());
            if let Some(c) = fullest_pending
                && !c.pending.is_empty()
            {
                let cap = c.pending.len() - 1;
                evict_closest(&mut c.pending, cap, |p| &p.0);
                continue;
            }
            let Some(c) = self.classes.iter_mut().flatten().max_by_key(|c| c.active.len()) else { break };
            let cap = c.active.len().saturating_sub(1);
            evict_closest(&mut c.active, cap, |r| r);
        }
    }
}

fn slot_script(s: Slot) -> usize {
    match s {
        Slot::Active(s, ..) | Slot::Pending(s, ..) => s,
    }
}

/// Shrink a sorted list to `cap` by repeatedly dropping one of the two closest exemplars (the
/// later in sorted order): keeps the variety, needs no age or timestamp.
pub(crate) fn evict_closest<T>(items: &mut Vec<T>, cap: usize, row: impl Fn(&T) -> &Row) {
    if items.len() <= cap {
        return;
    }
    let n = items.len();
    let feats: Vec<Feat> = items.iter().map(|t| dequantize(row(t))).collect();
    let mut d = vec![0f32; n * n];
    for i in 0..n {
        for j in i + 1..n {
            d[i * n + j] = dist2(&feats[i], &feats[j]);
        }
    }
    let mut alive = vec![true; n];
    let mut left = n;
    while left > cap {
        let mut best: Option<(f32, usize)> = None;
        for i in (0..n).filter(|&i| alive[i]) {
            for j in (i + 1..n).filter(|&j| alive[j]) {
                if best.is_none_or(|b| d[i * n + j] < b.0) {
                    best = Some((d[i * n + j], j));
                }
            }
        }
        let Some((_, j)) = best else { break };
        alive[j] = false;
        left -= 1;
    }
    let mut k = 0;
    items.retain(|_| {
        k += 1;
        alive[k - 1]
    });
}
