//! The simulated per-PC glyph memory, exactly as the council defines it (2026-11-13):
//! P1 per glyph only `(class, 408-byte quantized feature)`, nothing else; P2 a dedupe ring of
//! document keys; P3 at most 4 exemplars per class and 32 in all per document, `pending` until a
//! later, different document gives a near-duplicate (τ_q) with the same label, pending ≤ 128 and
//! active ≤ 256 per class; P4 a near-duplicate of an active exemplar with another label removes
//! both and counts a conflict, past 8 conflicts the memory neither learns nor reads; M3 a glyph
//! votes from memory only within τ_d; M4 a glyph the font templates contradict unanimously is not
//! stored unless the user typed it. Eviction when a class is full: one of the closest pair.

use std::collections::VecDeque;

use engine_indic_digits::{Templates, VOC, components};
use ocr_common::Crop;

/// Feature length (`engines/indic-digits` glyphs::D, 20×20 shape + 4 geometry values).
pub const D: usize = 404;
pub const ROW_BYTES: usize = 408;
pub const K: usize = 5;
pub const CLASSES: usize = 14;
pub type Feat = [f32; D];

/// Feature rows of a crop's glyphs, left to right (the engine's own `components` + `feats`,
/// reached through `Templates::add_crop`, whose rows are exactly `feats(components(c))`).
pub fn glyph_feats(c: &Crop) -> Vec<Feat> {
    let n = components(c).len();
    if n == 0 {
        return vec![];
    }
    let mut t = Templates::default();
    if !t.add_crop(c, &"0".repeat(n)) {
        return vec![];
    }
    let x: Vec<[f32; D]> = t.x;
    x
}

/// Labelled glyphs of a crop (`label` in Western form), or `None` when the components do not
/// match the label one to one (`Templates::add_crop`'s rule).
pub fn labelled_feats(c: &Crop, label: &str) -> Option<Vec<(Feat, u8)>> {
    let mut t = Templates::default();
    if label.is_empty() || !t.add_crop(c, label) {
        return None;
    }
    Some(t.x.into_iter().zip(t.y).collect())
}

pub fn class_of(ch: char) -> Option<u8> {
    VOC.iter().position(|v| *v == ch).map(|i| i as u8)
}

/// Quantize: 400 bytes of shape (`round(v·255)`) + 4 × i16 geometry (fixed point 1/256).
pub fn quantize(f: &Feat) -> [u8; ROW_BYTES] {
    let mut q = [0u8; ROW_BYTES];
    for i in 0..400 {
        q[i] = (f[i].clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    for g in 0..4 {
        let v = (f[400 + g] * 256.0).round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
        q[400 + 2 * g..402 + 2 * g].copy_from_slice(&v.to_le_bytes());
    }
    q
}

pub fn dequantize(q: &[u8; ROW_BYTES]) -> Feat {
    let mut f = [0f32; D];
    for i in 0..400 {
        f[i] = q[i] as f32 / 255.0;
    }
    for g in 0..4 {
        f[400 + g] = i16::from_le_bytes([q[400 + 2 * g], q[401 + 2 * g]]) as f32 / 256.0;
    }
    f
}

pub fn dist(a: &Feat, b: &Feat) -> f32 {
    a.iter().zip(b.iter()).map(|(x, y)| (x - y) * (x - y)).sum()
}

#[derive(Clone)]
pub struct Ex {
    pub q: [u8; ROW_BYTES],
    pub f: Feat,
    /// Pending only: a small tag of the document that brought it (the `gen` counter mod 256),
    /// so a near-duplicate from the same document does not confirm it.
    pub doc: u8,
    /// Simulation bookkeeping only (never read by the memory): the label differs from what is
    /// printed. Lets the report count poisoned exemplars.
    pub bad: bool,
}

impl Ex {
    fn new(f: &Feat, doc: u8, bad: bool) -> Self {
        let q = quantize(f);
        Ex { q, f: dequantize(&q), doc, bad }
    }
}

#[derive(Clone, Default)]
pub struct Class {
    pub active: Vec<Ex>,
    pub pending: Vec<Ex>,
}

#[derive(Clone, Copy, Debug)]
pub struct Params {
    /// Per script (0 = Arabic-Indic, 1 = Western), calibrated on the calib split.
    pub tau_q: [f32; 2],
    pub tau_d: [f32; 2],
    pub per_class_doc: usize,
    pub per_doc: usize,
    pub pending_cap: usize,
    pub active_cap: usize,
    pub max_conflicts: u32,
    /// M4 (ablation switch).
    pub guard: bool,
    /// P3 quorum (ablation switch: off = a new exemplar is active at once).
    pub quorum: bool,
}

impl Params {
    pub fn council(tau_q: [f32; 2], tau_d: [f32; 2]) -> Self {
        Params { tau_q, tau_d, per_class_doc: 4, per_doc: 32, pending_cap: 128, active_cap: 256, max_conflicts: 8, guard: true, quorum: true }
    }
}

/// One glyph offered for learning.
#[derive(Clone)]
pub struct Teach {
    /// 0 = Arabic-Indic, 1 = Western.
    pub script: usize,
    pub class: u8,
    pub f: Feat,
    /// Typed by the user (M4 does not apply).
    pub typed: bool,
    /// Simulation bookkeeping only: the label is not what is printed.
    pub bad: bool,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Learned {
    pub refused_duplicate: bool,
    pub refused_paused: bool,
    pub offered: u32,
    pub guarded: u32,
    /// Of those, glyphs whose label was not what is printed (simulation bookkeeping).
    pub bad_guarded: u32,
    pub kept_by_quota: u32,
    pub pending_added: u32,
    pub activated: u32,
    pub known: u32,
    pub conflicts: u32,
    pub evicted: u32,
}

#[derive(Clone)]
pub struct Memory {
    pub p: Params,
    pub scripts: [Vec<Class>; 2],
    pub conflicts: u32,
    pub seen: VecDeque<[u8; 8]>,
    pub generation: u64,
}

/// Remove one of the closest pair (the later one), keeping the class diverse.
fn evict_closest(v: &mut Vec<Ex>) {
    if v.len() < 2 {
        v.clear();
        return;
    }
    let (mut best, mut at) = (f32::INFINITY, 1);
    for i in 0..v.len() {
        for j in i + 1..v.len() {
            let d = dist(&v[i].f, &v[j].f);
            if d < best {
                (best, at) = (d, j);
            }
        }
    }
    v.remove(at);
}

impl Memory {
    pub fn new(p: Params) -> Self {
        Memory { p, scripts: [vec![Class::default(); CLASSES], vec![Class::default(); CLASSES]], conflicts: 0, seen: VecDeque::new(), generation: 0 }
    }

    pub fn paused(&self) -> bool {
        self.conflicts > self.p.max_conflicts
    }

    pub fn active(&self, script: usize) -> usize {
        self.scripts[script].iter().map(|c| c.active.len()).sum()
    }

    /// Active exemplars whose label is not what was printed (simulation bookkeeping).
    pub fn bad_active(&self, script: usize) -> usize {
        self.scripts[script].iter().map(|c| c.active.iter().filter(|e| e.bad).count()).sum()
    }

    pub fn pending(&self, script: usize) -> usize {
        self.scripts[script].iter().map(|c| c.pending.len()).sum()
    }

    /// Bytes of what a file would hold (rows + one pending tag per pending row + the ring).
    pub fn bytes(&self) -> usize {
        let rows: usize = self.scripts.iter().flatten().flat_map(|c| c.active.iter().chain(&c.pending)).map(|e| e.q.len()).sum();
        let pend: usize = self.scripts.iter().flatten().map(|c| c.pending.len()).sum();
        rows + pend + self.seen.len() * 8
    }

    /// Classes the memory can read at all (for `can_read`).
    pub fn classes(&self, script: usize) -> Vec<u8> {
        if self.paused() {
            return vec![];
        }
        (0..CLASSES).filter(|&c| !self.scripts[script][c].active.is_empty()).map(|c| c as u8).collect()
    }

    /// Active exemplars within τ_d of `f`: (distance, class). Empty while paused.
    pub fn near(&self, script: usize, f: &Feat) -> Vec<(f32, u8)> {
        if self.paused() {
            return vec![];
        }
        let mut out = Vec::new();
        for (c, cl) in self.scripts[script].iter().enumerate() {
            for e in &cl.active {
                let d = dist(&e.f, f);
                if d <= self.p.tau_d[script] {
                    out.push((d, c as u8));
                }
            }
        }
        out
    }

    /// All active exemplars as engine templates (phase-2 use inside IndicB).
    pub fn as_templates(&self, script: usize, base: &Templates) -> Templates {
        let mut t = base.clone();
        if !self.paused() {
            for (c, cl) in self.scripts[script].iter().enumerate() {
                for e in &cl.active {
                    t.push(e.f, c as u8);
                }
            }
        }
        t
    }

    /// The quota (P3): per class at most `per_class_doc`, evenly spread in canonical (byte)
    /// order; then at most `per_doc` in all, taken class by class in turn.
    fn quota(&self, glyphs: Vec<Teach>) -> Vec<Teach> {
        let mut groups: Vec<Vec<Teach>> = Vec::new();
        let mut keyed: Vec<((usize, u8), Teach)> = glyphs.into_iter().map(|g| ((g.script, g.class), g)).collect();
        keyed.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| quantize(&a.1.f).cmp(&quantize(&b.1.f))));
        for (k, g) in keyed {
            match groups.last_mut() {
                Some(v) if (v[0].script, v[0].class) == k => v.push(g),
                _ => groups.push(vec![g]),
            }
        }
        let n = self.p.per_class_doc;
        let picked: Vec<Vec<Teach>> = groups.into_iter().map(|v| if v.len() <= n { v } else { (0..n).map(|i| v[i * v.len() / n].clone()).collect() }).collect();
        let mut out = Vec::new();
        for round in 0..n {
            for g in &picked {
                if let Some(x) = g.get(round)
                    && out.len() < self.p.per_doc
                {
                    out.push(x.clone());
                }
            }
        }
        out
    }

    /// Learn one reviewed document's teaching glyphs. `doc_key` is the dedupe key (P2);
    /// `guard(script, f)` = the class the font templates give unanimously (5/5), if any.
    pub fn learn(&mut self, doc_key: [u8; 8], glyphs: Vec<Teach>, guard: &dyn Fn(usize, &Feat) -> Option<u8>) -> Learned {
        let mut r = Learned::default();
        if self.paused() {
            r.refused_paused = true;
            return r;
        }
        if self.seen.contains(&doc_key) {
            r.refused_duplicate = true;
            return r;
        }
        self.seen.push_back(doc_key);
        while self.seen.len() > 256 {
            self.seen.pop_front();
        }
        self.generation += 1;
        let tag = (self.generation % 256) as u8;
        r.offered = glyphs.len() as u32;
        let glyphs: Vec<Teach> = glyphs
            .into_iter()
            .filter(|g| {
                let drop = self.p.guard && !g.typed && guard(g.script, &g.f).is_some_and(|c| c != g.class);
                r.guarded += u32::from(drop);
                r.bad_guarded += u32::from(drop && g.bad);
                !drop
            })
            .collect();
        let kept = self.quota(glyphs);
        r.kept_by_quota = kept.len() as u32;
        for g in kept {
            if self.paused() {
                break;
            }
            self.insert(g, tag, &mut r);
        }
        r
    }

    fn insert(&mut self, g: Teach, tag: u8, r: &mut Learned) {
        let (tq, active_cap, pending_cap, quorum) = (self.p.tau_q[g.script], self.p.active_cap, self.p.pending_cap, self.p.quorum);
        let e = Ex::new(&g.f, tag, g.bad);
        let cls = &mut self.scripts[g.script];
        // P4: a near-duplicate of an active exemplar with another label removes both.
        let mut conflict = false;
        for (c, cl) in cls.iter_mut().enumerate() {
            if c as u8 == g.class {
                continue;
            }
            let before = cl.active.len();
            cl.active.retain(|a| dist(&a.f, &e.f) > tq);
            conflict |= cl.active.len() != before;
        }
        if conflict {
            self.conflicts += 1;
            r.conflicts += 1;
            return;
        }
        let cl = &mut cls[g.class as usize];
        if cl.active.iter().any(|a| dist(&a.f, &e.f) <= tq) {
            r.known += 1;
            return;
        }
        if !quorum {
            cl.active.push(e);
            r.activated += 1;
            if cl.active.len() > active_cap {
                evict_closest(&mut cl.active);
                r.evicted += 1;
            }
            return;
        }
        // P3: a pending exemplar from another document confirmed by this one becomes active.
        let near = cl
            .pending
            .iter()
            .enumerate()
            .filter(|(_, p)| p.doc != tag)
            .map(|(i, p)| (i, dist(&p.f, &e.f)))
            .filter(|(_, d)| *d <= tq)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((i, _)) = near {
            let mut p = cl.pending.remove(i);
            p.doc = 0;
            cl.active.push(p);
            r.activated += 1;
            if cl.active.len() > active_cap {
                evict_closest(&mut cl.active);
                r.evicted += 1;
            }
            return;
        }
        cl.pending.push(e);
        r.pending_added += 1;
        if cl.pending.len() > pending_cap {
            evict_closest(&mut cl.pending);
            r.evicted += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feat(seed: u32, class: u8) -> Feat {
        let mut f = [0f32; D];
        // A class-specific pattern plus a little per-glyph noise.
        for (i, v) in f.iter_mut().enumerate().take(400) {
            let on = (i as u32 * 7 + u32::from(class) * 31) % 13 < 5;
            let n = ((seed.wrapping_mul(2654435761).wrapping_add(i as u32 * 40503)) % 1000) as f32 / 1000.0;
            *v = if on { 0.9 } else { 0.05 } + 0.04 * n;
        }
        f[400] = 3.0;
        f
    }

    fn teach(seed: u32, class: u8) -> Teach {
        Teach { script: 0, class, f: feat(seed, class), typed: false, bad: false }
    }

    fn key(n: u8) -> [u8; 8] {
        [n, 0, 0, 0, 0, 0, 0, 0]
    }

    const NO_GUARD: &dyn Fn(usize, &Feat) -> Option<u8> = &|_, _| None;

    fn mem() -> Memory {
        Memory::new(Params::council([2.0; 2], [8.0; 2]))
    }

    #[test]
    fn quantization_round_trip_is_close() {
        let f = feat(3, 4);
        let g = dequantize(&quantize(&f));
        assert!(dist(&f, &g) < 1e-3, "{}", dist(&f, &g));
        assert_eq!(quantize(&g), quantize(&f), "stable");
    }

    #[test]
    fn a_single_document_never_activates_anything() {
        let mut m = mem();
        let r = m.learn(key(1), (0..40).map(|s| teach(s, (s % 3) as u8)).collect(), NO_GUARD);
        assert_eq!(r.activated, 0);
        assert_eq!(m.active(0), 0);
        assert!(m.pending(0) > 0);
    }

    #[test]
    fn quota_is_four_per_class_and_32_in_all() {
        let mut m = mem();
        let r = m.learn(key(1), (0..400).map(|s| teach(s, (s % 14) as u8)).collect(), NO_GUARD);
        assert_eq!(r.kept_by_quota, 32);
        for c in &m.scripts[0] {
            assert!(c.pending.len() <= 4);
        }
    }

    #[test]
    fn a_second_document_confirms_and_the_same_document_is_refused() {
        let mut m = mem();
        m.learn(key(1), vec![teach(1, 2)], NO_GUARD);
        assert!(m.learn(key(1), vec![teach(2, 2)], NO_GUARD).refused_duplicate);
        let r = m.learn(key(2), vec![teach(2, 2)], NO_GUARD);
        assert_eq!(r.activated, 1);
        assert_eq!(m.classes(0), vec![2]);
    }

    #[test]
    fn a_conflicting_label_removes_both_and_pauses_after_eight() {
        let mut m = mem();
        m.learn(key(1), vec![teach(1, 2)], NO_GUARD);
        m.learn(key(2), vec![teach(2, 2)], NO_GUARD);
        assert_eq!(m.active(0), 1);
        // The same shape labelled 5.
        let mut t = teach(3, 2);
        t.class = 5;
        let r = m.learn(key(3), vec![t], NO_GUARD);
        assert_eq!((r.conflicts, m.active(0)), (1, 0));
        m.conflicts = 9;
        assert!(m.paused());
        assert!(m.learn(key(4), vec![teach(4, 2)], NO_GUARD).refused_paused);
        assert!(m.near(0, &feat(1, 2)).is_empty() && m.classes(0).is_empty(), "a paused memory reads nothing");
    }

    #[test]
    fn the_guard_drops_contradicted_glyphs_unless_typed() {
        let mut m = mem();
        let says_three: &dyn Fn(usize, &Feat) -> Option<u8> = &|_, _| Some(3);
        let r = m.learn(key(1), vec![teach(1, 8)], says_three);
        assert_eq!((r.guarded, m.pending(0)), (1, 0));
        let mut typed = teach(1, 8);
        typed.typed = true;
        let r = m.learn(key(2), vec![typed], says_three);
        assert_eq!((r.guarded, m.pending(0)), (0, 1));
    }

    #[test]
    fn caps_hold_under_a_flood() {
        let mut m = mem();
        for d in 0..600u32 {
            // Far-apart shapes: every one is new.
            let glyphs = (0..32).map(|i| {
                let mut f = [0f32; D];
                for (j, v) in f.iter_mut().enumerate().take(400) {
                    *v = (((d * 32 + i) as usize * 97 + j * 13) % 17) as f32 / 16.0;
                }
                Teach { script: 0, class: (i % 14) as u8, f, typed: false, bad: false }
            });
            let k = d.to_le_bytes();
            m.learn([k[0], k[1], k[2], k[3], 0, 0, 0, 1], glyphs.collect(), NO_GUARD);
        }
        for c in &m.scripts[0] {
            assert!(c.pending.len() <= 128 && c.active.len() <= 256);
        }
        assert!(m.seen.len() <= 256);
    }
}
