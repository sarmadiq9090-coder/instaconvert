//! Connected components → per-glyph features → kNN on templates (port of mleng/ccknn.py, E1).
//! Script-agnostic: the same code reads Western digits when given Western templates
//! (same-page harvesting, `harvest.rs`).

use std::ops::Range;

use model::Read;
use ocr_common::Crop;

use crate::{K_ALTS, KNN_TAG, VOC, indic_string};

/// Side of the normalised glyph bitmap.
pub const S: usize = 20;
pub const D: usize = S * S + 4;
pub const K: usize = 5;

#[derive(Debug, Clone)]
pub struct Comp {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
    /// w×h, true = ink.
    pub mask: Vec<bool>,
}

/// Otsu threshold (ink = value ≤ threshold).
fn otsu(px: &[u8]) -> u8 {
    let mut hist = [0u64; 256];
    for &p in px {
        hist[p as usize] += 1;
    }
    let total = px.len() as f64;
    let sum: f64 = hist.iter().enumerate().map(|(i, &c)| i as f64 * c as f64).sum();
    let (mut sum_b, mut w_b, mut best, mut thr) = (0.0, 0.0, -1.0, 127u8);
    for (t, &c) in hist.iter().enumerate() {
        w_b += c as f64;
        if w_b == 0.0 {
            continue;
        }
        let w_f = total - w_b;
        if w_f == 0.0 {
            break;
        }
        sum_b += t as f64 * c as f64;
        let (m_b, m_f) = (sum_b / w_b, (sum - sum_b) / w_f);
        let between = w_b * w_f * (m_b - m_f).powi(2);
        if between > best {
            best = between;
            thr = t as u8;
        }
    }
    thr
}

/// Glyph components left → right: border-touching parts (ruling-line remains), speckle
/// and marks smaller than any glyph are dropped; strongly x-overlapping parts are merged.
pub fn components(c: &Crop) -> Vec<Comp> {
    let (w, h) = (c.w as usize, c.h as usize);
    if w < 3 || h < 3 {
        return vec![];
    }
    let thr = otsu(&c.px);
    // A blank crop has no real ink: require contrast.
    let (lo, hi) = (*c.px.iter().min().unwrap_or(&0), *c.px.iter().max().unwrap_or(&255));
    if hi.saturating_sub(lo) < 40 {
        return vec![];
    }
    let ink: Vec<bool> = c.px.iter().map(|&p| p <= thr).collect();
    let mut seen = vec![false; w * h];
    let mut comps = Vec::new();
    let mut stack = Vec::new();
    for start in 0..w * h {
        if !ink[start] || seen[start] {
            continue;
        }
        let mut pts = Vec::new();
        seen[start] = true;
        stack.push(start);
        while let Some(p) = stack.pop() {
            pts.push(p);
            let (x, y) = (p % w, p / w);
            for dy in y.saturating_sub(1)..(y + 2).min(h) {
                for dx in x.saturating_sub(1)..(x + 2).min(w) {
                    let q = dy * w + dx;
                    if ink[q] && !seen[q] {
                        seen[q] = true;
                        stack.push(q);
                    }
                }
            }
        }
        let x0 = pts.iter().map(|p| p % w).min().unwrap_or(0);
        let x1 = pts.iter().map(|p| p % w).max().unwrap_or(0);
        let y0 = pts.iter().map(|p| p / w).min().unwrap_or(0);
        let y1 = pts.iter().map(|p| p / w).max().unwrap_or(0);
        let touches = x0 == 0 || y0 == 0 || x1 == w - 1 || y1 == h - 1;
        if touches || pts.len() < 6 {
            continue;
        }
        let (cw, ch) = (x1 - x0 + 1, y1 - y0 + 1);
        let mut mask = vec![false; cw * ch];
        for p in pts {
            mask[(p / w - y0) * cw + (p % w - x0)] = true;
        }
        comps.push(Comp { x: x0, y: y0, w: cw, h: ch, mask });
    }
    if comps.is_empty() {
        return comps;
    }
    let maxh = comps.iter().map(|c| c.h).max().unwrap_or(1);
    let band = median(comps.iter().filter(|c| c.h * 2 >= maxh).map(|c| c.h as f32).collect());
    comps.retain(|c| c.w.max(c.h) as f32 >= 0.12 * band);
    comps.sort_by_key(|c| c.x);
    let mut out: Vec<Comp> = Vec::new();
    for c in comps {
        if let Some(p) = out.last_mut() {
            let ov = (p.x + p.w).min(c.x + c.w) as i64 - p.x.max(c.x) as i64;
            if ov as f32 > 0.6 * p.w.min(c.w) as f32 && p.h.min(c.h) as f32 > 0.35 * band {
                *p = merge(p, &c);
                continue;
            }
        }
        out.push(c);
    }
    out
}

fn merge(a: &Comp, b: &Comp) -> Comp {
    let (x0, y0) = (a.x.min(b.x), a.y.min(b.y));
    let (x1, y1) = ((a.x + a.w).max(b.x + b.w), (a.y + a.h).max(b.y + b.h));
    let (w, h) = (x1 - x0, y1 - y0);
    let mut mask = vec![false; w * h];
    for q in [a, b] {
        for yy in 0..q.h {
            for xx in 0..q.w {
                if q.mask[yy * q.w + xx] {
                    mask[(q.y - y0 + yy) * w + (q.x - x0 + xx)] = true;
                }
            }
        }
    }
    Comp { x: x0, y: y0, w, h, mask }
}

fn median(mut v: Vec<f32>) -> f32 {
    if v.is_empty() {
        return 1.0;
    }
    v.sort_by(f32::total_cmp);
    let n = v.len();
    if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 }
}

/// Area-average resample of a `side`×`side` square to S×S.
fn area_resize(sq: &[f32], side: usize) -> [f32; S * S] {
    let mut out = [0f32; S * S];
    let scale = side as f32 / S as f32;
    for oy in 0..S {
        let (sy0, sy1) = (oy as f32 * scale, (oy + 1) as f32 * scale);
        for ox in 0..S {
            let (sx0, sx1) = (ox as f32 * scale, (ox + 1) as f32 * scale);
            let (mut acc, mut wsum) = (0.0f32, 0.0f32);
            let mut y = sy0.floor() as usize;
            while (y as f32) < sy1 && y < side {
                let wy = (sy1.min(y as f32 + 1.0) - sy0.max(y as f32)).max(0.0);
                let mut x = sx0.floor() as usize;
                while (x as f32) < sx1 && x < side {
                    let wx = (sx1.min(x as f32 + 1.0) - sx0.max(x as f32)).max(0.0);
                    acc += sq[y * side + x] * wx * wy;
                    wsum += wx * wy;
                    x += 1;
                }
                y += 1;
            }
            out[oy * S + ox] = if wsum > 0.0 { acc / wsum } else { 0.0 };
        }
    }
    out
}

/// One feature row per component: S×S shape + 3 × (height, width, vertical centre vs. the
/// text band, aspect), so ٫ and ٬ (same shape, different position) stay apart.
pub fn feats(comps: &[Comp]) -> Vec<[f32; D]> {
    if comps.is_empty() {
        return vec![];
    }
    let maxh = comps.iter().map(|c| c.h).max().unwrap_or(1);
    let tall: Vec<&Comp> = comps.iter().filter(|c| c.h * 2 >= maxh).collect();
    let band = median(tall.iter().map(|c| c.h as f32).collect()).max(1.0);
    let top = median(tall.iter().map(|c| c.y as f32).collect());
    comps
        .iter()
        .map(|c| {
            let side = c.w.max(c.h);
            let mut sq = vec![0f32; side * side];
            let (oy, ox) = ((side - c.h) / 2, (side - c.w) / 2);
            for yy in 0..c.h {
                for xx in 0..c.w {
                    if c.mask[yy * c.w + xx] {
                        sq[(oy + yy) * side + ox + xx] = 1.0;
                    }
                }
            }
            let img = area_resize(&sq, side);
            let mut f = [0f32; D];
            f[..S * S].copy_from_slice(&img);
            let geo = [c.h as f32 / band, c.w as f32 / band, (c.y as f32 + c.h as f32 / 2.0 - top) / band, c.w as f32 / c.h.max(1) as f32];
            for (i, g) in geo.iter().enumerate() {
                f[S * S + i] = 3.0 * g;
            }
            f
        })
        .collect()
}

/// Labelled glyph features.
#[derive(Debug, Clone, Default)]
pub struct Templates {
    pub x: Vec<[f32; D]>,
    pub norms: Vec<f32>,
    /// Index into `VOC`.
    pub y: Vec<u8>,
    /// Strings that produced templates.
    pub used: usize,
}

impl Templates {
    pub fn push(&mut self, f: [f32; D], label: u8) {
        self.norms.push(f.iter().map(|v| v * v).sum());
        self.x.push(f);
        self.y.push(label);
    }

    /// Add one labelled crop (`label` in Western form). False when its components
    /// do not match the label one-to-one (then nothing is added).
    pub fn add_crop(&mut self, c: &Crop, label: &str) -> bool {
        let comps = components(c);
        let labels: Option<Vec<u8>> = label.chars().map(|ch| VOC.iter().position(|v| *v == ch).map(|i| i as u8)).collect();
        let Some(labels) = labels else { return false };
        if comps.len() != labels.len() {
            return false;
        }
        for (f, l) in feats(&comps).into_iter().zip(labels) {
            self.push(f, l);
        }
        self.used += 1;
        true
    }

    pub fn len(&self) -> usize {
        self.y.len()
    }

    pub fn is_empty(&self) -> bool {
        self.y.is_empty()
    }

    /// (best class, its vote share, runner-up class and share) for one glyph.
    pub fn classify(&self, f: &[f32; D]) -> (usize, f32, Option<(usize, f32)>) {
        self.classify_without(f, 0..0)
    }

    /// [`Self::classify`] without the template rows in `skip`: a cell that taught the set must
    /// not vote on its own glyphs.
    pub fn classify_without(&self, f: &[f32; D], skip: Range<usize>) -> (usize, f32, Option<(usize, f32)>) {
        let fn2: f32 = f.iter().map(|v| v * v).sum();
        let mut best: Vec<(f32, u8)> = Vec::with_capacity(K + 1);
        for (i, t) in self.x.iter().enumerate() {
            if skip.contains(&i) {
                continue;
            }
            let dot: f32 = t.iter().zip(f.iter()).map(|(a, b)| a * b).sum();
            let d = fn2 - 2.0 * dot + self.norms[i];
            if best.len() < K || d < best[best.len() - 1].0 {
                let pos = best.iter().position(|b| d < b.0).unwrap_or(best.len());
                best.insert(pos, (d, self.y[i]));
                best.truncate(K);
            }
        }
        let k = best.len().max(1) as f32;
        let mut votes = vec![0u32; VOC.len()];
        for (_, l) in &best {
            votes[*l as usize] += 1;
        }
        // Ties go to the class of the nearest neighbour.
        let nearest = best.first().map_or(0, |b| b.1 as usize);
        let p = (0..VOC.len()).max_by_key(|&i| (votes[i], i == nearest)).unwrap_or(0);
        let alt = (0..VOC.len()).filter(|&i| i != p && votes[i] > 0).max_by_key(|&i| votes[i]).map(|i| (i, votes[i] as f32 / k));
        (p, votes[p] as f32 / k, alt)
    }
}

/// Read a crop with `t`. Raw text in Arabic-Indic form; `p_min` = lowest vote share.
pub fn read_knn(t: &Templates, c: &Crop) -> Read {
    read_with(t, c, KNN_TAG, true)
}

/// Same, choosing the reader tag and the output script.
pub fn read_with(t: &Templates, c: &Crop, tag: &str, indic: bool) -> Read {
    read_without(t, c, tag, indic, 0..0)
}

/// Same, without the template rows in `skip` (see [`Templates::classify_without`]).
pub fn read_without(t: &Templates, c: &Crop, tag: &str, indic: bool, skip: Range<usize>) -> Read {
    let comps = components(c);
    let script = |s: String| if indic { indic_string(&s) } else { s };
    if comps.is_empty() || t.len() <= skip.len() {
        return Read { reader: tag.into(), raw: String::new(), p_min: 0.0, alts: vec![] };
    }
    let res: Vec<(usize, f32, Option<(usize, f32)>)> = feats(&comps).iter().map(|f| t.classify_without(f, skip.clone())).collect();
    let text: String = res.iter().map(|r| VOC[r.0]).collect();
    let p_min = res.iter().map(|r| r.1).fold(1.0f32, f32::min);
    let mut alts: Vec<(f32, String)> = res
        .iter()
        .enumerate()
        .filter_map(|(i, r)| r.2.map(|(a, q)| (q, res.iter().enumerate().map(|(j, x)| if j == i { VOC[a] } else { VOC[x.0] }).collect::<String>())))
        .collect();
    alts.sort_by(|a, b| b.0.total_cmp(&a.0));
    Read { reader: tag.into(), raw: script(text), p_min, alts: alts.into_iter().take(K_ALTS).map(|(_, s)| script(s)).collect() }
}
