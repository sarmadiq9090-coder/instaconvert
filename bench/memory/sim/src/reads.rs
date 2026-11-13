//! The memory as a third read (`pc-memory@v1`), its High-accuracy audit, and the phase-2
//! "inside IndicB" read that phase 1 does NOT do (measured only for the next council item).

use ab_glyph::FontVec;
use engine_indic_digits::render::{Rng, degrade, rand_string, render};
use engine_indic_digits::{Templates, VOC, template_fonts};
use ocr_common::Crop;

use crate::mem::{Feat, K, Memory, dist, glyph_feats};

pub const TAG: &str = "pc-memory@v1";
/// Same thresholds as `pipeline::harvest` (M1).
pub const MIN_SHARE: f32 = 0.8;
pub const AUDIT_SHARE: f32 = 1.0;

/// One glyph's vote: (class, share, whether a memory exemplar was among the K nearest).
/// `None` when fewer than K neighbours are eligible (no say).
fn vote(page: Option<&Templates>, mem: &Memory, script: usize, f: &Feat) -> Option<(u8, f32, bool)> {
    let mut cands: Vec<(f32, u8, bool)> = mem.near(script, f).into_iter().map(|(d, c)| (d, c, true)).collect();
    if let Some(t) = page {
        cands.extend(t.x.iter().zip(&t.y).map(|(x, y)| (dist(x, f), *y, false)));
    }
    if cands.len() < K {
        return None;
    }
    cands.sort_by(|a, b| a.0.total_cmp(&b.0));
    cands.truncate(K);
    let mut votes = [0u32; 14];
    for c in &cands {
        votes[c.1 as usize] += 1;
    }
    let nearest = cands[0].1 as usize;
    let best = (0..VOC.len()).max_by_key(|&i| (votes[i], i == nearest)).unwrap_or(0);
    Some((best as u8, votes[best] as f32 / K as f32, cands.iter().any(|c| c.2)))
}

pub struct Third {
    /// Western form.
    pub raw: String,
    pub p_min: f32,
    pub memory_voted: bool,
}

/// Read a crop with the page's templates (if the page has them) merged with the memory (M2).
pub fn third_read(page: Option<&Templates>, mem: &Memory, script: usize, c: &Crop) -> Option<Third> {
    let feats = glyph_feats(c);
    if feats.is_empty() {
        return None;
    }
    let mut out = Third { raw: String::new(), p_min: 1.0, memory_voted: false };
    for f in &feats {
        let (cl, p, m) = vote(page, mem, script, f)?;
        out.raw.push(VOC[cl as usize]);
        out.p_min = out.p_min.min(p);
        out.memory_voted |= m;
    }
    Some(out)
}

/// Memory-only read for the audit (the page-template audit already exists in the product).
pub fn memory_read(mem: &Memory, script: usize, c: &Crop) -> Option<Third> {
    third_read(None, mem, script, c)
}

/// Whether a template set with these classes could have produced `raw` (Western form).
pub fn can_read(classes: &[u8], raw: &str) -> bool {
    !raw.is_empty() && raw.chars().all(|ch| VOC.iter().position(|v| *v == ch).is_some_and(|i| classes.contains(&(i as u8))))
}

/// Western-digit font templates for the M4 guard on Western glyphs: the same renderer and the
/// same template fonts as IndicB's, drawing Western strings. (The product has no Western font
/// templates today; `crates/glyphmem` would need this to apply M4 to Western digits.)
pub fn western_templates(n: usize, seed: u64) -> Templates {
    let fonts: Vec<FontVec> = template_fonts().iter().filter_map(|p| FontVec::try_from_vec(std::fs::read(p).ok()?).ok()).collect();
    let mut t = Templates::default();
    if fonts.is_empty() {
        return t;
    }
    for i in 0..n as u64 {
        let mut r = Rng::new(seed.wrapping_mul(1_000_003).wrapping_add(i));
        let s = rand_string(&mut r);
        let f = &fonts[r.range(0, fonts.len() as i64 - 1) as usize];
        let size = r.range(22, 48) as f32;
        let img = degrade(&render(f, size, &s), &mut r);
        t.add_crop(&Crop { w: img.width(), h: img.height(), px: img.into_raw() }, &s);
    }
    t
}

/// M4: the class the font templates give a glyph unanimously (5 of 5), if any.
pub fn unanimous(t: &Templates, f: &Feat) -> Option<u8> {
    if t.is_empty() {
        return None;
    }
    let (c, share, _) = t.classify(f);
    (share >= 1.0).then_some(c as u8)
}
