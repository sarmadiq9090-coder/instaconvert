//! Phase 2 inside IndicB, with the council's rules (2026-11-13, second sitting, part B), and the
//! cheaper alternative (S5): a separator/format prior in IndicB that stores nothing.
//!
//! - R2 settle, never create: memory may change B only on an open `agr_disagree` between A and
//!   B0, and only to A's exact text; anything else is discarded.
//! - R3 per glyph: nearest active memory exemplar of the winning class within τ_d; ≥ 2 of the
//!   K = 5 combined neighbours are memory exemplars of that class within τ_d; share ≥ 0.8;
//!   nearest other-class neighbour ≥ μ × the nearest winning-class memory distance.
//! - R4 arithmetic coverage: a debit/credit/balance cell of a `Balance` table; after
//!   `revalidate` the row and its neighbours pass every balance check, the table difference is
//!   0 and the row has no other open error flag; otherwise B0 comes back.
//! - R5 page competence: memory alone has a say on ≥ 8 glyphs of the page's A = B0 cells and
//!   contradicts none.

use std::collections::{BTreeMap, BTreeSet};

use engine_indic_digits::{CRNN_TAG, KNN_TAG, Templates, VOC, indic_string};
use model::{Document, Role, Shape};

use crate::corpus::{Conv, is_indic};
use crate::mem::{Feat, K};
use crate::mem2::Mem2;

pub const MEM_TAG: &str = "indic-knn+pcmem@1";
pub const MIN_SHARE: f32 = 0.8;
pub const COMPETENCE_MIN_SAY: u32 = 8;
const COMMA: u8 = 10;
const DOT: u8 = 11;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rules {
    pub r3: bool,
    pub r4: bool,
    pub r5: bool,
    /// τ_d applies (off = ∞ everywhere, the step-0 setting).
    pub tau_d: bool,
}

impl Rules {
    pub const ALL: Rules = Rules { r3: true, r4: true, r5: true, tau_d: true };
}

pub use crate::mem::glyph_feats;

fn norm(f: &Feat) -> f32 {
    f.iter().map(|v| v * v).sum()
}

fn dot(a: &Feat, b: &Feat) -> f32 {
    a.iter().zip(b.iter()).map(|(x, y)| x * y).sum()
}

/// Template-side kNN facts for one glyph: the K nearest (distance, class) and the nearest
/// distance per class.
pub struct TemplNn {
    pub top: Vec<(f32, u8)>,
    pub per_class: [f32; 14],
}

pub fn templ_nn(t: &Templates, f: &Feat) -> TemplNn {
    let fn2 = norm(f);
    let mut top: Vec<(f32, u8)> = Vec::with_capacity(K + 1);
    let mut per_class = [f32::INFINITY; 14];
    for (i, x) in t.x.iter().enumerate() {
        let d = fn2 - 2.0 * dot(x, f) + t.norms[i];
        let c = t.y[i];
        if d < per_class[c as usize] {
            per_class[c as usize] = d;
        }
        if top.len() < K || d < top[top.len() - 1].0 {
            let pos = top.iter().position(|b| d < b.0).unwrap_or(top.len());
            top.insert(pos, (d, c));
            top.truncate(K);
        }
    }
    TemplNn { top, per_class }
}

/// The engine's own vote (ties to the nearest's class).
fn vote(top: &[(f32, u8, bool)]) -> (u8, u32) {
    let mut votes = [0u32; 14];
    for c in top {
        votes[c.1 as usize] += 1;
    }
    let nearest = top.first().map_or(0, |b| b.1 as usize);
    let best = (0..VOC.len()).max_by_key(|&i| (votes[i], i == nearest)).unwrap_or(0);
    (best as u8, votes[best])
}

/// B0's class for a glyph, exactly as `Templates::classify` gives it.
pub fn b0_class(nn: &TemplNn) -> u8 {
    let top: Vec<(f32, u8, bool)> = nn.top.iter().map(|(d, c)| (*d, *c, false)).collect();
    vote(&top).0
}

#[derive(Default, Clone, Copy, Debug)]
pub struct R3Stats {
    /// Glyphs where the combined kNN differs from B0.
    pub glyph_changes: u32,
    pub rejected_tau: u32,
    pub rejected_quorum2: u32,
    pub rejected_share: u32,
    pub rejected_margin: u32,
}

/// One glyph's B_mem class under R3 (or B0's when R3 rejects it).
/// `(class, passed)`: B_mem's class for the glyph and whether R3 lets a change through (as the
/// crate's `phase2::settle`: one failing glyph keeps B0 for the whole cell).
pub fn bmem_glyph(nn: &TemplNn, mem: &[(&Feat, f32, u8)], f: &Feat, b0: u8, tau_d: f32, mu: f32, rules: Rules, st: &mut R3Stats) -> (u8, bool) {
    let fn2 = norm(f);
    let md: Vec<(f32, u8)> = mem.iter().map(|(x, n, c)| (fn2 - 2.0 * dot(x, f) + n, *c)).collect();
    let mut all: Vec<(f32, u8, bool)> = nn.top.iter().map(|(d, c)| (*d, *c, false)).chain(md.iter().map(|(d, c)| (*d, *c, true))).collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    all.truncate(K);
    let (w, votes) = vote(&all);
    if w == b0 {
        return (b0, true);
    }
    st.glyph_changes += 1;
    if !rules.r3 {
        return (w, true);
    }
    let tau = if rules.tau_d { tau_d } else { f32::INFINITY };
    let nearest_mem_w = md.iter().filter(|(_, c)| *c == w).map(|(d, _)| *d).fold(f32::INFINITY, f32::min);
    if nearest_mem_w > tau {
        st.rejected_tau += 1;
        return (w, false);
    }
    if all.iter().filter(|(d, c, m)| *m && *c == w && *d <= tau).count() < 2 {
        st.rejected_quorum2 += 1;
        return (w, false);
    }
    if (votes as f32) / (K as f32) < MIN_SHARE {
        st.rejected_share += 1;
        return (w, false);
    }
    let other_t = nn.per_class.iter().enumerate().filter(|(c, _)| *c as u8 != w).map(|(_, d)| *d).fold(f32::INFINITY, f32::min);
    let other_m = md.iter().filter(|(_, c)| *c != w).map(|(d, _)| *d).fold(f32::INFINITY, f32::min);
    let other = other_t.min(other_m);
    if other < mu * nearest_mem_w || other <= nearest_mem_w {
        st.rejected_margin += 1;
        return (w, false);
    }
    (w, true)
}

/// Memory alone on one glyph (R5's "has a say", as the crate's `phase2::competence`): the kNN
/// vote over the active exemplars alone, which has a say when its nearest exemplar of the voted
/// class is within τ_d.
pub fn memory_say(mem: &[(&Feat, f32, u8)], f: &Feat, tau_d: f32) -> Option<u8> {
    let fn2 = norm(f);
    let mut near: Vec<(f32, u8, bool)> = mem.iter().map(|(x, n, c)| (fn2 - 2.0 * dot(x, f) + n, *c, true)).collect();
    if near.is_empty() {
        return None;
    }
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (c, _) = vote(&near[..K.min(near.len())]);
    let nearest = near.iter().find(|x| x.1 == c).map_or(f32::INFINITY, |x| x.0);
    (nearest <= tau_d).then_some(c)
}

// ------------------------------------------------------------------ format prior (S5)

/// Money format: digits, optional leading '-', thousands separators every 3 digits (or none),
/// at most one decimal separator with 2–3 digits after it.
pub fn valid_money(s: &str) -> bool {
    let s = s.strip_prefix('-').unwrap_or(s);
    let (int, frac) = match s.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (s, None),
    };
    if let Some(f) = frac
        && (!(2..=3).contains(&f.len()) || !f.chars().all(|c| c.is_ascii_digit()))
    {
        return false;
    }
    if int.is_empty() {
        return false;
    }
    let groups: Vec<&str> = int.split(',').collect();
    if groups.iter().any(|g| g.is_empty() || !g.chars().all(|c| c.is_ascii_digit())) {
        return false;
    }
    groups.len() == 1 || (groups[0].len() <= 3 && groups[1..].iter().all(|g| g.len() == 3))
}

/// The prior: when B's money read breaks the format, the one assignment of its separator
/// glyphs (٬ or ٫) that makes it valid with the fewest changes; `None` = keep B.
pub fn prior(classes: &[u8]) -> Option<Vec<u8>> {
    let label = |cs: &[u8]| cs.iter().map(|c| VOC[*c as usize]).collect::<String>();
    if valid_money(&label(classes)) {
        return None;
    }
    let seps: Vec<usize> = (0..classes.len()).filter(|&i| classes[i] == COMMA || classes[i] == DOT).collect();
    if seps.is_empty() || seps.len() > 8 {
        return None;
    }
    let mut best: Option<(u32, Vec<u8>)> = None;
    let mut tie = false;
    for m in 0u32..(1 << seps.len()) {
        let mut cs = classes.to_vec();
        for (b, &i) in seps.iter().enumerate() {
            cs[i] = if m >> b & 1 == 1 { DOT } else { COMMA };
        }
        if !valid_money(&label(&cs)) {
            continue;
        }
        let changes = seps.iter().filter(|&&i| cs[i] != classes[i]).count() as u32;
        match &best {
            Some((c, _)) if *c < changes => {}
            Some((c, _)) if *c == changes => tie = true,
            _ => {
                best = Some((changes, cs));
                tie = false;
            }
        }
    }
    best.filter(|_| !tie).map(|(_, cs)| cs)
}

fn knn_index(c: &model::Cell) -> Option<usize> {
    c.reads.iter().position(|r| r.reader == KNN_TAG)
}

/// The prior applied to every Arabic-Indic money cell's B read (recomputed from the crop, as
/// the parent can). Returns the number of B reads changed; revalidates when any did.
pub fn apply_prior(conv: &Conv, doc: &mut Document, t: &Templates) -> u32 {
    let mut changes = Vec::new();
    for (ti, tb) in doc.tables.iter().enumerate() {
        for (ri, r) in tb.rows.iter().enumerate() {
            for (ci, (c, col)) in r.cells.iter().zip(&tb.columns).enumerate() {
                if !col.role.is_money() {
                    continue;
                }
                let Some(bi) = knn_index(c) else { continue };
                if !is_indic(&c.reads[bi].raw) {
                    continue;
                }
                let Some(crop) = c.crop_ref.as_ref().and_then(|cr| conv.crops.get(&cr.bbox)) else { continue };
                let classes: Vec<u8> = glyph_feats(crop).iter().map(|f| b0_class(&templ_nn(t, f))).collect();
                let s: String = indic_string(&classes.iter().map(|c| VOC[*c as usize]).collect::<String>());
                if s != c.reads[bi].raw {
                    continue; // not what the worker's B read: leave it
                }
                if let Some(p) = prior(&classes) {
                    changes.push((ti, ri, ci, bi, indic_string(&p.iter().map(|c| VOC[*c as usize]).collect::<String>())));
                }
            }
        }
    }
    let n = changes.len() as u32;
    for (ti, ri, ci, bi, raw) in changes {
        doc.tables[ti].rows[ri].cells[ci].reads[bi].raw = raw;
    }
    if n > 0 {
        pipeline::revalidate(doc);
    }
    n
}

// ------------------------------------------------------------------ phase 2

#[derive(Default, Clone, Debug)]
pub struct P2 {
    pub ran: bool,
    pub competence_pass: bool,
    pub competence_say: u32,
    pub competence_contra: u32,
    /// Open A/B0 disagreements on Arabic-Indic cells.
    pub targets: u32,
    /// Of those, cells R4's role/shape part allows.
    pub eligible: u32,
    /// B_mem differs from B0 on at least one glyph (before R2).
    pub bmem_differs: u32,
    pub r2_rejected: u32,
    /// Cells where a changed glyph failed R3 (the whole cell keeps B0).
    pub r3_rejected_cells: u32,
    /// Cells where the parent's B0 is not the recorded B (never acted on).
    pub b0_mismatch: u32,
    pub r4_reverted: u32,
    /// Settled cells (keys), with B0's old text.
    pub settled: BTreeMap<String, String>,
    pub r3: R3Stats,
}

fn r4_role(shape: Shape, role: Role) -> bool {
    shape == Shape::Balance && matches!(role, Role::Debit | Role::Credit | Role::Balance | Role::Amount)
}

/// R4's after-check for one settled cell.
fn r4_holds(doc: &Document, key: &str) -> bool {
    let Some(cref) = model::CellRef::parse(key) else { return false };
    let Some(t) = doc.table(&cref.table) else { return false };
    if !model::table_diff(t).is_some_and(|d| d.is_zero()) {
        return false;
    }
    let data: Vec<&str> = t.rows.iter().map(|r| r.id.as_str()).collect();
    let at = data.iter().position(|r| *r == cref.row).unwrap_or(0);
    let near: BTreeSet<&str> = data[at.saturating_sub(1)..(at + 2).min(data.len())].iter().copied().collect();
    for f in doc.flags.iter().filter(|f| f.is_open()) {
        let Some(c) = f.cell.as_deref() else { continue };
        let mut p = c.split('/');
        let (ft, fr) = (p.next().unwrap_or(""), p.next());
        if ft != cref.table {
            continue;
        }
        if f.check == "balance" && fr.is_none_or(|r| near.contains(r)) {
            return false;
        }
        if f.severity == model::Severity::Error && fr == Some(cref.row.as_str()) {
            return false;
        }
    }
    true
}

/// Phase 2 on one document (in the parent). `doc` already carries B0 (and the prior, if on).
pub fn phase2(conv: &Conv, doc: &mut Document, t: &Templates, mem: &Mem2, rules: Rules, prior_on: bool) -> P2 {
    let mut out = P2 { ran: true, ..P2::default() };
    let rows = mem.active_rows();
    if rows.is_empty() || !mem.phase2_on() {
        out.ran = false;
        return out;
    }
    let tau = if rules.tau_d { mem.p.tau_d } else { f32::INFINITY };
    let open_cells: BTreeMap<String, Vec<&model::Flag>> = doc.flags.iter().filter(|f| f.is_open()).fold(BTreeMap::new(), |mut m, f| {
        if let Some(c) = &f.cell {
            m.entry(c.clone()).or_insert_with(Vec::new).push(f);
        }
        m
    });
    // R5: competence on the page's A = B0 Arabic-Indic cells with no open flag.
    let mut cands = Vec::new();
    for (ti, tb) in doc.tables.iter().enumerate() {
        for (ri, r) in tb.rows.iter().enumerate() {
            for (ci, (c, col)) in r.cells.iter().zip(&tb.columns).enumerate() {
                let key = format!("{}/{}/{}", tb.id, r.id, c.col);
                let (Some(bi), Some(ai)) = (knn_index(c), c.reads.iter().position(|x| x.reader == CRNN_TAG)) else { continue };
                if !is_indic(&c.reads[ai].raw) && !is_indic(&c.reads[bi].raw) {
                    continue;
                }
                let Some(crop) = c.crop_ref.as_ref().and_then(|cr| conv.crops.get(&cr.bbox)) else { continue };
                let flags = open_cells.get(&key);
                let disagree = flags.is_some_and(|v| v.iter().any(|f| f.reason == "agr_disagree"));
                if disagree {
                    out.targets += 1;
                    if rules.r4 && !r4_role(tb.shape, col.role) {
                        continue;
                    }
                    out.eligible += 1;
                    cands.push((ti, ri, ci, ai, bi, key, crop, col.role.is_money()));
                } else if rules.r5 && flags.is_none() && c.reads[ai].raw == c.reads[bi].raw && !c.reads[ai].raw.is_empty() {
                    let label: Vec<u8> = c.reads[ai]
                        .raw
                        .chars()
                        .filter_map(engine_indic_digits::harvest::to_label)
                        .filter_map(|l| VOC.iter().position(|v| *v == l))
                        .map(|i| i as u8)
                        .collect();
                    let fs = glyph_feats(crop);
                    if fs.len() != label.len() {
                        continue;
                    }
                    for (f, l) in fs.iter().zip(&label) {
                        if let Some(c) = memory_say(&rows, f, tau) {
                            out.competence_say += 1;
                            out.competence_contra += u32::from(c != *l);
                        }
                    }
                }
            }
        }
    }
    out.competence_pass = !rules.r5 || (out.competence_say >= COMPETENCE_MIN_SAY && out.competence_contra == 0);
    if !out.competence_pass {
        return out;
    }
    // B_mem on each candidate; R2.
    let mut changes = Vec::new();
    for (ti, ri, ci, ai, bi, key, crop, money) in cands {
        let c = &doc.tables[ti].rows[ri].cells[ci];
        let fs = glyph_feats(crop);
        if fs.is_empty() || fs.len() != c.reads[ai].raw.chars().count() {
            continue;
        }
        let nns: Vec<TemplNn> = fs.iter().map(|f| templ_nn(t, f)).collect();
        let mut b0s: Vec<u8> = nns.iter().map(b0_class).collect();
        if prior_on
            && money
            && let Some(p) = prior(&b0s)
        {
            b0s = p;
        }
        // The parent's B0 must be what the worker recorded (same fonts), as the crate requires.
        if indic_string(&b0s.iter().map(|c| VOC[*c as usize]).collect::<String>()) != c.reads[bi].raw {
            out.b0_mismatch += 1;
            continue;
        }
        let mut bm = Vec::with_capacity(fs.len());
        let mut pass = true;
        for ((f, nn), b0) in fs.iter().zip(&nns).zip(&b0s) {
            let (cl, ok) = bmem_glyph(nn, &rows, f, *b0, mem.p.tau_d, mem.p.mu, rules, &mut out.r3);
            pass &= ok;
            bm.push(cl);
        }
        if bm == b0s {
            continue;
        }
        out.bmem_differs += 1;
        if !pass {
            out.r3_rejected_cells += 1;
            continue;
        }
        let text = indic_string(&bm.iter().map(|c| VOC[*c as usize]).collect::<String>());
        if text != c.reads[ai].raw {
            out.r2_rejected += 1;
            continue;
        }
        changes.push((ti, ri, ci, bi, key, c.reads[bi].clone()));
    }
    if changes.is_empty() {
        return out;
    }
    let mut live: Vec<(usize, usize, usize, usize, String, model::Read)> = changes;
    for (ti, ri, ci, bi, _, old) in &live {
        let c = &mut doc.tables[*ti].rows[*ri].cells[*ci];
        let a = c.reads.iter().find(|x| x.reader == CRNN_TAG).map(|x| x.raw.clone()).unwrap_or_default();
        c.reads[*bi] = model::Read { reader: MEM_TAG.into(), raw: a, p_min: old.p_min, alts: vec![] };
    }
    pipeline::revalidate(doc);
    if rules.r4 {
        loop {
            let (bad, good): (Vec<_>, Vec<_>) = live.into_iter().partition(|x| !r4_holds(doc, &x.4));
            live = good;
            if bad.is_empty() {
                break;
            }
            out.r4_reverted += bad.len() as u32;
            for (ti, ri, ci, bi, _, old) in bad {
                doc.tables[ti].rows[ri].cells[ci].reads[bi] = old;
            }
            pipeline::revalidate(doc);
            if live.is_empty() {
                break;
            }
        }
    }
    out.settled = live.into_iter().map(|x| (x.4, x.5.raw)).collect();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cls(s: &str) -> Vec<u8> {
        s.chars().map(|c| VOC.iter().position(|v| *v == c).unwrap() as u8).collect()
    }

    fn lab(v: &[u8]) -> String {
        v.iter().map(|c| VOC[*c as usize]).collect()
    }

    #[test]
    fn money_format() {
        for ok in ["1,234.50", "12,345,678.00", "999", "1234.50", "1234.567", "-5,000.00", "0.25"] {
            assert!(valid_money(ok), "{ok}");
        }
        for bad in ["12.345.67", "12,34.00", "1,2345.00", ".50", "1..2", "1,234,56", "1234.5"] {
            assert!(!valid_money(bad), "{bad}");
        }
    }

    #[test]
    fn the_prior_fixes_a_thousands_separator_read_as_decimal() {
        assert_eq!(lab(&prior(&cls("12.345.67")).unwrap()), "12,345.67");
        assert_eq!(lab(&prior(&cls("1.234.567,00")).unwrap()), "1,234,567.00");
        assert_eq!(prior(&cls("12,345.67")), None, "already valid: B stays");
        assert_eq!(prior(&cls("12345")), None, "no separator: nothing to choose");
        assert_eq!(prior(&cls("1,2,3")), None, "no valid assignment");
    }
}
