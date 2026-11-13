//! The glyph memory as the phase-2 council sitting revised it (2026-11-13, part C), simulated
//! here on its own so the simulation never depends on `crates/glyphmem` while it changes:
//! - Arabic-Indic only (Western learning is off: Western glyphs are never stored);
//! - caps active 256 + pending 128 per class over 14 classes = 5,376 rows, ≤ 3 MiB sealed;
//! - dedupe by a keyed **content fingerprint** per statement (HMAC-SHA256 with `k_fp`, from the
//!   reviewed values), not by file bytes; `seen` holds 512, evicted order-free (largest key);
//! - no per-exemplar document tag: a pending exemplar can only be confirmed by a later `learn`
//!   call (glyphs of the call itself are compared only with what existed before it);
//! - per-script calibrated τ_q (near-duplicate) and τ_d (vote cut-off), μ (R3 margin);
//! - P4 conflicts and the pause after 8; M4 kept (it no longer counts as a poisoning defence).

use std::collections::BTreeSet;

use sha2::{Digest, Sha256};

use crate::mem::{CLASSES, Feat, ROW_BYTES, Teach, dequantize, dist, quantize};

pub const ACTIVE_CAP: usize = 256;
pub const PENDING_CAP: usize = 128;
pub const MAX_EXEMPLARS: usize = CLASSES * (ACTIVE_CAP + PENDING_CAP);
pub const SEEN_CAP: usize = 512;
pub const MAX_SEALED: usize = 3 * 1024 * 1024;

#[derive(Clone, Copy, Debug)]
pub struct Params2 {
    pub tau_q: f32,
    pub tau_d: f32,
    pub mu: f32,
    pub per_class_doc: usize,
    pub per_doc: usize,
    pub max_conflicts: u32,
    /// M4.
    pub guard: bool,
    /// R6 quorum (off = active at once).
    pub quorum: bool,
}

impl Params2 {
    pub fn council(tau_q: f32, tau_d: f32, mu: f32) -> Self {
        Params2 { tau_q, tau_d, mu, per_class_doc: 4, per_doc: 32, max_conflicts: 8, guard: true, quorum: true }
    }
}

#[derive(Clone)]
pub struct Ex2 {
    pub q: [u8; ROW_BYTES],
    pub f: Feat,
    pub norm: f32,
    /// Added by the current `learn` call (never stored: it only exists during the call).
    pub fresh: bool,
    /// Simulation bookkeeping only (never read by the memory): the label is not what is printed.
    pub bad: bool,
}

impl Ex2 {
    pub fn new(f: &Feat, bad: bool) -> Self {
        let q = quantize(f);
        let f = dequantize(&q);
        Ex2 { q, norm: f.iter().map(|v| v * v).sum(), f, fresh: true, bad }
    }
}

#[derive(Clone, Default)]
pub struct Class2 {
    pub active: Vec<Ex2>,
    pub pending: Vec<Ex2>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Learned2 {
    pub refused_duplicate: bool,
    pub refused_paused: bool,
    pub offered: u32,
    pub western_dropped: u32,
    pub guarded: u32,
    pub bad_guarded: u32,
    pub kept_by_quota: u32,
    pub pending_added: u32,
    pub bad_pending_added: u32,
    pub activated: u32,
    pub bad_activated: u32,
    pub known: u32,
    pub conflicts: u32,
    pub evicted: u32,
}

#[derive(Clone)]
pub struct Mem2 {
    pub p: Params2,
    pub classes: Vec<Class2>,
    pub conflicts: u32,
    pub seen: BTreeSet<[u8; 8]>,
    /// R9 (b): a user typed another value in a cell the memory settled.
    pub overturns: u32,
}

fn evict_closest(v: &mut Vec<Ex2>) {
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

impl Mem2 {
    pub fn new(p: Params2) -> Self {
        Mem2 { p, classes: vec![Class2::default(); CLASSES], conflicts: 0, seen: BTreeSet::new(), overturns: 0 }
    }

    pub fn paused(&self) -> bool {
        self.conflicts > self.p.max_conflicts
    }

    /// Phase 2 may read: not paused and never overturned (R9 a, b).
    pub fn phase2_on(&self) -> bool {
        !self.paused() && self.overturns == 0
    }

    pub fn active(&self) -> usize {
        self.classes.iter().map(|c| c.active.len()).sum()
    }

    pub fn pending(&self) -> usize {
        self.classes.iter().map(|c| c.pending.len()).sum()
    }

    pub fn bad_active(&self) -> usize {
        self.classes.iter().map(|c| c.active.iter().filter(|e| e.bad).count()).sum()
    }

    /// Active exemplars as (feature, norm, class).
    pub fn active_rows(&self) -> Vec<(&Feat, f32, u8)> {
        self.classes.iter().enumerate().flat_map(|(c, cl)| cl.active.iter().map(move |e| (&e.f, e.norm, c as u8))).collect()
    }

    fn quota(&self, glyphs: Vec<Teach>) -> Vec<Teach> {
        let mut keyed: Vec<(u8, [u8; ROW_BYTES], Teach)> = glyphs.into_iter().map(|g| (g.class, quantize(&g.f), g)).collect();
        keyed.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let mut groups: Vec<Vec<Teach>> = Vec::new();
        for (k, _, g) in keyed {
            match groups.last_mut() {
                Some(v) if v[0].class == k => v.push(g),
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

    /// Learn one reviewed statement. `fps` = its tables' content fingerprints (C2): if any was
    /// seen, the statement is refused. `guard(f)` = the class the font templates give 5/5.
    pub fn learn(&mut self, fps: &[[u8; 8]], glyphs: Vec<Teach>, guard: &dyn Fn(&Feat) -> Option<u8>) -> Learned2 {
        let mut r = Learned2::default();
        if self.paused() {
            r.refused_paused = true;
            return r;
        }
        if fps.is_empty() || fps.iter().any(|f| self.seen.contains(f)) {
            r.refused_duplicate = !fps.is_empty();
            return r;
        }
        for f in fps {
            self.seen.insert(*f);
        }
        while self.seen.len() > SEEN_CAP {
            let last = *self.seen.iter().next_back().expect("non-empty");
            self.seen.remove(&last);
        }
        r.offered = glyphs.len() as u32;
        let glyphs: Vec<Teach> = glyphs
            .into_iter()
            .filter(|g| {
                let west = g.script != 0;
                r.western_dropped += u32::from(west);
                !west
            })
            .filter(|g| {
                let drop = self.p.guard && !g.typed && guard(&g.f).is_some_and(|c| c != g.class);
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
            self.insert(g, &mut r);
        }
        for cl in &mut self.classes {
            for e in cl.active.iter_mut().chain(cl.pending.iter_mut()) {
                e.fresh = false;
            }
        }
        r
    }

    fn insert(&mut self, g: Teach, r: &mut Learned2) {
        let tq = self.p.tau_q;
        let e = Ex2::new(&g.f, g.bad);
        let mut conflict = false;
        for (c, cl) in self.classes.iter_mut().enumerate() {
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
        let quorum = self.p.quorum;
        let cl = &mut self.classes[g.class as usize];
        if cl.active.iter().any(|a| dist(&a.f, &e.f) <= tq) {
            r.known += 1;
            return;
        }
        let promote = |cl: &mut Class2, x: Ex2, r: &mut Learned2| {
            r.activated += 1;
            r.bad_activated += u32::from(x.bad);
            cl.active.push(x);
            if cl.active.len() > ACTIVE_CAP {
                evict_closest(&mut cl.active);
                r.evicted += 1;
            }
        };
        if !quorum {
            promote(cl, e, r);
            return;
        }
        // Only pending exemplars from earlier statements can confirm (no document tags).
        let near = cl
            .pending
            .iter()
            .enumerate()
            .filter(|(_, p)| !p.fresh)
            .map(|(i, p)| (i, dist(&p.f, &e.f)))
            .filter(|(_, d)| *d <= tq)
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((i, _)) = near {
            let p = cl.pending.remove(i);
            promote(cl, p, r);
            return;
        }
        r.pending_added += 1;
        r.bad_pending_added += u32::from(e.bad);
        cl.pending.push(e);
        if cl.pending.len() > PENDING_CAP {
            evict_closest(&mut cl.pending);
            r.evicted += 1;
        }
    }

    /// The memory file as it would be sealed: JSON with base64 rows (canonical byte order per
    /// class), `seen` as hex, the counters and a MAC. Returns the text.
    pub fn sealed(&self) -> String {
        let row = |e: &Ex2| format!("\"{}\"", b64(&e.q));
        let mut classes = Vec::new();
        for cl in &self.classes {
            let mut a: Vec<&Ex2> = cl.active.iter().collect();
            let mut p: Vec<&Ex2> = cl.pending.iter().collect();
            a.sort_by(|x, y| x.q.cmp(&y.q));
            p.sort_by(|x, y| x.q.cmp(&y.q));
            classes.push(format!(
                "{{\"active\":[{}],\"pending\":[{}]}}",
                a.iter().map(|e| row(e)).collect::<Vec<_>>().join(","),
                p.iter().map(|e| row(e)).collect::<Vec<_>>().join(",")
            ));
        }
        let seen: Vec<String> = self.seen.iter().map(|k| format!("\"{}\"", hex(k))).collect();
        let body = format!(
            "{{\"schema\":\"glyphmem@1\",\"indic\":[{}],\"western\":{{}},\"seen\":[{}],\"conflicts\":{},\"overturns\":{},\"shadow\":{{\"would_resolve\":0,\"would_resolve_overturned\":0,\"competence_pass\":0,\"competence_fail\":0}}",
            classes.join(","),
            seen.join(","),
            self.conflicts,
            self.overturns
        );
        let mac = hmac(b"sim k_mac", body.as_bytes());
        format!("{body},\"mac\":\"{}\"}}", hex(&mac))
    }

    /// Load a sealed file back (MAC, base64, dequantize): the memory load step.
    pub fn load(text: &str, p: Params2) -> Option<Mem2> {
        let (body, mac) = text.rsplit_once(",\"mac\":\"")?;
        let mac = mac.strip_suffix("\"}")?;
        if hex(&hmac(b"sim k_mac", body.as_bytes())) != mac {
            return None;
        }
        let v: serde_json::Value = serde_json::from_str(&format!("{body}}}")).ok()?;
        let mut m = Mem2::new(p);
        for (c, cl) in v["indic"].as_array()?.iter().enumerate().take(CLASSES) {
            for (key, dst) in [("active", 0), ("pending", 1)] {
                for s in cl[key].as_array()? {
                    let b = unb64(s.as_str()?)?;
                    let q: [u8; ROW_BYTES] = b.try_into().ok()?;
                    let f = dequantize(&q);
                    let e = Ex2 { q, norm: f.iter().map(|x| x * x).sum(), f, fresh: false, bad: false };
                    if dst == 0 { m.classes[c].active.push(e) } else { m.classes[c].pending.push(e) }
                }
            }
        }
        m.conflicts = v["conflicts"].as_u64()? as u32;
        Some(m)
    }
}

// ------------------------------------------------------------------ keyed hashes

pub fn hmac(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let pad = |b: u8| k.iter().map(|x| x ^ b).collect::<Vec<u8>>();
    let inner = Sha256::new().chain_update(pad(0x36)).chain_update(msg).finalize();
    Sha256::new().chain_update(pad(0x5c)).chain_update(inner).finalize().into()
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn b64(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for ch in b.chunks(3) {
        let n = (u32::from(ch[0]) << 16) | (u32::from(*ch.get(1).unwrap_or(&0)) << 8) | u32::from(*ch.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= ch.len() {
                s.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

pub fn unb64(s: &str) -> Option<Vec<u8>> {
    let mut lut = [255u8; 256];
    for (i, c) in B64.iter().enumerate() {
        lut[*c as usize] = i as u8;
    }
    let b = s.as_bytes();
    if b.len() % 4 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(b.len() / 4 * 3);
    for ch in b.chunks(4) {
        let pad = ch.iter().rev().take_while(|c| **c == b'=').count();
        let mut n = 0u32;
        for &c in ch {
            let v = if c == b'=' { 0 } else { lut[c as usize] };
            if v == 255 {
                return None;
            }
            n = (n << 6) | u32::from(v);
        }
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend_from_slice(&bytes[..3 - pad.min(2)]);
    }
    Some(out)
}

/// C2: the per-table content fingerprint of a reviewed statement (no open flags), from its
/// values only, so a rescan, re-save, crop or other DPI of the same statement gives the same key.
pub fn content_fp(doc: &model::Document, k_fp: &[u8]) -> Vec<[u8; 8]> {
    use model::{Role, RowKind, Value};
    let money = |v: Option<&Value>| match v {
        Some(Value::Money { minor, scale }) => format!("{minor}e-{scale}"),
        _ => String::new(),
    };
    let printed = |p: &Option<model::PrintedTotal>| p.as_ref().map(|p| format!("{}e-{}", p.minor.clone().unwrap_or_default(), p.scale)).unwrap_or_default();
    let mut out = Vec::new();
    for t in &doc.tables {
        let mut m = format!("glyphmem-fp@1|{:?}|", t.shape);
        let cur = t.columns.iter().find_map(|c| c.cur.clone()).unwrap_or_default();
        m += &format!("{cur}|{}|{}|", printed(&t.opening_balance), printed(&t.printed_total));
        let data: Vec<&model::Row> = t.rows.iter().filter(|r| r.kind == RowKind::Data).collect();
        m += &format!("{}|", data.len());
        for r in data {
            for role in [Role::Debit, Role::Amount, Role::Credit, Role::Balance] {
                let v = t.columns.iter().find(|c| c.role == role).and_then(|c| r.cell(&c.key)).and_then(|c| c.effective());
                m += &money(v);
                m.push(',');
            }
            m.push(';');
        }
        let h = hmac(k_fp, m.as_bytes());
        let mut k = [0u8; 8];
        k.copy_from_slice(&h[..8]);
        out.push(k);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mem::D;

    fn feat(seed: u32, class: u8) -> Feat {
        let mut f = [0f32; D];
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

    const NO_GUARD: &dyn Fn(&Feat) -> Option<u8> = &|_| None;

    fn mem() -> Mem2 {
        Mem2::new(Params2::council(2.0, 8.0, 2.0))
    }

    #[test]
    fn hmac_matches_rfc4231_case_2() {
        let h = hmac(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(hex(&h), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
    }

    #[test]
    fn base64_round_trip() {
        for n in 0..10 {
            let b: Vec<u8> = (0..n).map(|i| (i * 37) as u8).collect();
            assert_eq!(unb64(&b64(&b)).unwrap(), b);
        }
        assert_eq!(b64(b"foob"), "Zm9vYg==");
    }

    #[test]
    fn the_same_content_is_refused_and_a_later_statement_confirms() {
        let mut m = mem();
        let r = m.learn(&[[1; 8]], vec![teach(1, 2), teach(2, 2)], NO_GUARD);
        assert_eq!((r.activated, m.active()), (0, 0), "glyphs of one statement never confirm each other");
        assert!(m.learn(&[[1; 8]], vec![teach(3, 2)], NO_GUARD).refused_duplicate);
        let r = m.learn(&[[2; 8]], vec![teach(3, 2)], NO_GUARD);
        assert_eq!(r.activated, 1);
    }

    #[test]
    fn western_glyphs_are_never_stored() {
        let mut m = mem();
        let mut t = teach(1, 2);
        t.script = 1;
        let r = m.learn(&[[1; 8]], vec![t], NO_GUARD);
        assert_eq!((r.western_dropped, m.pending()), (1, 0));
    }

    #[test]
    fn seen_is_capped_and_order_free() {
        let mut m = mem();
        for i in 0..600u32 {
            let k = i.to_le_bytes();
            m.learn(&[[k[0], k[1], k[2], k[3], 0, 0, 0, 0]], vec![], NO_GUARD);
        }
        assert_eq!(m.seen.len(), SEEN_CAP);
    }

    #[test]
    fn a_full_memory_seals_under_three_mib_and_loads_back() {
        let mut m = mem();
        for c in 0..CLASSES {
            for i in 0..(ACTIVE_CAP + PENDING_CAP) {
                let mut f = [0f32; D];
                for (j, v) in f.iter_mut().enumerate().take(400) {
                    *v = (((c * 1000 + i) * 97 + j * 13) % 256) as f32 / 255.0;
                }
                f[400..].copy_from_slice(&[3.0, -2.5, 1.25, 7.0]);
                let e = Ex2::new(&f, false);
                if i < ACTIVE_CAP { m.classes[c].active.push(e) } else { m.classes[c].pending.push(e) }
            }
        }
        for i in 0..SEEN_CAP as u32 {
            let k = i.to_be_bytes();
            m.seen.insert([0xff, 0xee, k[0], k[1], k[2], k[3], 0xdd, 0xcc]);
        }
        assert_eq!(m.active() + m.pending(), MAX_EXEMPLARS);
        let s = m.sealed();
        assert!(s.len() <= MAX_SEALED, "{} bytes", s.len());
        let back = Mem2::load(&s, m.p).unwrap();
        assert_eq!((back.active(), back.pending()), (m.active(), m.pending()));
        let mut tampered = s.clone();
        tampered.replace_range(40..41, "x");
        assert!(Mem2::load(&tampered, m.p).is_none());
    }
}
