//! Page geometry: deskew by projection-profile search, then a ruling-line grid
//! detector (adaptive threshold → long horizontal/vertical runs → components →
//! line projections). Deterministic, milliseconds, no models.
//! Port of bakeoff/prep.py (found every row and column on all 9 synthetic pages).

use image::{GrayImage, Luma};

/// A detected ruled table. `xs` / `ys` are line centres, sorted ascending.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grid {
    pub bbox: [u32; 4],
    pub xs: Vec<u32>,
    pub ys: Vec<u32>,
    /// Typical ruling-line thickness in pixels.
    pub line: u32,
}

impl Grid {
    pub fn rows(&self) -> usize {
        self.ys.len().saturating_sub(1)
    }
    pub fn cols(&self) -> usize {
        self.xs.len().saturating_sub(1)
    }
    /// Cell box (x, y, w, h) inset from the ruling lines by thickness + 3 px.
    pub fn cell(&self, row: usize, col: usize) -> [u32; 4] {
        let inset = self.line + 3;
        let (x0, x1) = (self.xs[col] + inset, self.xs[col + 1].saturating_sub(inset));
        let (y0, y1) = (self.ys[row] + inset, self.ys[row + 1].saturating_sub(inset));
        [x0, y0, x1.saturating_sub(x0).max(1), y1.saturating_sub(y0).max(1)]
    }
}

/// Binary ink mask (true = ink) by adaptive mean threshold (block 31, C 15).
pub fn binarize(g: &GrayImage) -> Vec<bool> {
    let (w, h) = (g.width() as usize, g.height() as usize);
    let mut integral = vec![0u64; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut row = 0u64;
        for x in 0..w {
            row += u64::from(g.as_raw()[y * w + x]);
            integral[(y + 1) * (w + 1) + x + 1] = integral[y * (w + 1) + x + 1] + row;
        }
    }
    let r = 15usize;
    let mut out = vec![false; w * h];
    for y in 0..h {
        let (y0, y1) = (y.saturating_sub(r), (y + r + 1).min(h));
        for x in 0..w {
            let (x0, x1) = (x.saturating_sub(r), (x + r + 1).min(w));
            let s = integral[y1 * (w + 1) + x1] + integral[y0 * (w + 1) + x0] - integral[y0 * (w + 1) + x1] - integral[y1 * (w + 1) + x0];
            let n = ((y1 - y0) * (x1 - x0)) as u64;
            let mean = s as f64 / n as f64;
            out[y * w + x] = f64::from(g.as_raw()[y * w + x]) < mean - 15.0;
        }
    }
    out
}

/// Keep only runs of at least `len` ink pixels along rows (`horizontal`) or columns.
fn long_runs(b: &[bool], w: usize, h: usize, len: usize, horizontal: bool) -> Vec<bool> {
    let mut out = vec![false; w * h];
    let (outer, inner) = if horizontal { (h, w) } else { (w, h) };
    let idx = |o: usize, i: usize| if horizontal { o * w + i } else { i * w + o };
    for o in 0..outer {
        let mut start = None;
        for i in 0..=inner {
            let ink = i < inner && b[idx(o, i)];
            match (ink, start) {
                (true, None) => start = Some(i),
                (false, Some(s)) => {
                    if i - s >= len {
                        for k in s..i {
                            out[idx(o, k)] = true;
                        }
                    }
                    start = None;
                }
                _ => {}
            }
        }
    }
    out
}

fn dilate3(m: &[bool], w: usize, h: usize) -> Vec<bool> {
    let mut out = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            if m[y * w + x] {
                for dy in y.saturating_sub(1)..(y + 2).min(h) {
                    for dx in x.saturating_sub(1)..(x + 2).min(w) {
                        out[dy * w + dx] = true;
                    }
                }
            }
        }
    }
    out
}

/// Bounding boxes of 8-connected components.
fn components(m: &[bool], w: usize, h: usize) -> Vec<[usize; 4]> {
    let mut seen = vec![false; w * h];
    let mut out = Vec::new();
    let mut stack = Vec::new();
    for start in 0..w * h {
        if !m[start] || seen[start] {
            continue;
        }
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
        stack.push(start);
        seen[start] = true;
        while let Some(p) = stack.pop() {
            let (x, y) = (p % w, p / w);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
            for dy in y.saturating_sub(1)..(y + 2).min(h) {
                for dx in x.saturating_sub(1)..(x + 2).min(w) {
                    let q = dy * w + dx;
                    if m[q] && !seen[q] {
                        seen[q] = true;
                        stack.push(q);
                    }
                }
            }
        }
        out.push([x0, y0, x1 - x0 + 1, y1 - y0 + 1]);
    }
    out
}

/// Centres of runs where `proj > thr`, merging indices closer than `min_gap`. Also returns the mean run width.
fn lines_1d(proj: &[usize], thr: f64, min_gap: usize) -> (Vec<u32>, u32) {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (i, &v) in proj.iter().enumerate() {
        if v as f64 > thr {
            match groups.last_mut() {
                Some(g) if i - *g.last().unwrap() <= min_gap => g.push(i),
                _ => groups.push(vec![i]),
            }
        }
    }
    let width = if groups.is_empty() { 0 } else { (groups.iter().map(|g| g.len()).sum::<usize>() / groups.len()) as u32 };
    (groups.iter().map(|g| (g.iter().sum::<usize>() / g.len()) as u32).collect(), width)
}

/// Detect ruled tables. Right-most table first (RTL reading order).
pub fn detect(g: &GrayImage) -> Vec<Grid> {
    let (w, h) = (g.width() as usize, g.height() as usize);
    if w < 50 || h < 50 {
        return vec![];
    }
    let b = binarize(g);
    let hm = dilate3(&long_runs(&b, w, h, (w / 40).max(40), true), w, h);
    let vm = dilate3(&long_runs(&b, w, h, (h / 60).max(40), false), w, h);
    let both: Vec<bool> = hm.iter().zip(&vm).map(|(a, b)| *a || *b).collect();
    let mut out = Vec::new();
    for [x, y, bw, bh] in components(&both, w, h) {
        if (bw as f64) < w as f64 * 0.2 || (bh as f64) < h as f64 * 0.1 {
            continue;
        }
        let row_proj: Vec<usize> = (y..y + bh).map(|yy| (x..x + bw).filter(|&xx| hm[yy * w + xx]).count()).collect();
        let col_proj: Vec<usize> = (x..x + bw).map(|xx| (y..y + bh).filter(|&yy| vm[yy * w + xx]).count()).collect();
        let min_gap = 12;
        let (ys, th) = lines_1d(&row_proj, 0.5 * bw as f64, min_gap);
        let (xs, tv) = lines_1d(&col_proj, 0.5 * bh as f64, min_gap);
        if ys.len() < 2 || xs.len() < 2 {
            continue;
        }
        let line = th.max(tv).saturating_sub(2).max(1); // dilation added 2 px
        out.push(Grid {
            bbox: [x as u32, y as u32, bw as u32, bh as u32],
            xs: xs.into_iter().map(|v| v + x as u32).collect(),
            ys: ys.into_iter().map(|v| v + y as u32).collect(),
            line,
        });
    }
    out.sort_by_key(|t| std::cmp::Reverse(t.bbox[0]));
    out
}

/// Rotate around the centre by `deg` (positive = counter-clockwise), bilinear, white fill.
pub fn rotate(g: &GrayImage, deg: f32) -> GrayImage {
    let (w, h) = (g.width(), g.height());
    let (s, c) = (deg.to_radians().sin(), deg.to_radians().cos());
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let mut out = GrayImage::from_pixel(w, h, Luma([255]));
    for y in 0..h {
        for x in 0..w {
            let (dx, dy) = (x as f32 - cx, y as f32 - cy);
            let sx = c * dx - s * dy + cx;
            let sy = s * dx + c * dy + cy;
            if sx < 0.0 || sy < 0.0 || sx >= (w - 1) as f32 || sy >= (h - 1) as f32 {
                continue;
            }
            let (x0, y0) = (sx as u32, sy as u32);
            let (fx, fy) = (sx - x0 as f32, sy - y0 as f32);
            let p = |xx, yy| f32::from(g.get_pixel(xx, yy)[0]);
            let v = p(x0, y0) * (1.0 - fx) * (1.0 - fy) + p(x0 + 1, y0) * fx * (1.0 - fy) + p(x0, y0 + 1) * (1.0 - fx) * fy + p(x0 + 1, y0 + 1) * fx * fy;
            out.put_pixel(x, y, Luma([v.round() as u8]));
        }
    }
    out
}

/// Skew angle in degrees within ±3°, by maximising the row-profile variance (on a 1/4 image).
pub fn deskew_angle(g: &GrayImage) -> f32 {
    let small = image::imageops::resize(g, (g.width() / 4).max(1), (g.height() / 4).max(1), image::imageops::FilterType::Triangle);
    let (w, h) = (small.width() as i32, small.height() as i32);
    let ink: Vec<(f32, f32)> =
        small.enumerate_pixels().filter(|(_, _, p)| p[0] < 128).map(|(x, y, _)| (x as f32 - w as f32 / 2.0, y as f32 - h as f32 / 2.0)).collect();
    if ink.is_empty() {
        return 0.0;
    }
    let mut best = (0.0f32, -1.0f64);
    for step in -30..=30 {
        let a = step as f32 / 10.0;
        let (s, c) = (a.to_radians().sin(), a.to_radians().cos());
        let mut prof = vec![0u32; h as usize * 2 + 4];
        for (x, y) in &ink {
            // Row after rotating by `a` (inverse of `rotate`'s sampling).
            let ry = (-s * x + c * y + h as f32 / 2.0).round() as i32 + 1;
            if ry >= 0 && (ry as usize) < prof.len() {
                prof[ry as usize] += 1;
            }
        }
        let v: f64 = prof.windows(2).map(|p| (f64::from(p[1]) - f64::from(p[0])).powi(2)).sum();
        if v > best.1 + 1e-9 {
            best = (a, v);
        }
    }
    best.0
}

/// Otsu threshold of a grayscale buffer, and the mean gray levels below / above it.
pub fn otsu(px: &[u8]) -> (u8, f64, f64) {
    let mut hist = [0u64; 256];
    for &p in px {
        hist[p as usize] += 1;
    }
    let total = px.len() as f64;
    let sum: f64 = hist.iter().enumerate().map(|(i, &c)| i as f64 * c as f64).sum();
    let (mut sum_b, mut w_b, mut best, mut out) = (0.0, 0.0, -1.0, (127u8, 0.0, 255.0));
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
            out = (t as u8, m_b, m_f);
        }
    }
    out
}

/// Tight box around the ink inside `bbox` (the crop rules of dev/ml.md (c)):
/// Otsu inside the cell; components touching the box border (ruling-line remains),
/// speckle and marks far smaller than the text are ignored; then 3 px of original
/// pixels are added (never white padding). `None` when the cell is empty.
pub fn tight_ink(g: &GrayImage, bbox: [u32; 4]) -> Option<[u32; 4]> {
    let [bx, by, bw, bh] = bbox;
    let (bw, bh) = (bw.min(g.width().saturating_sub(bx)), bh.min(g.height().saturating_sub(by)));
    if bw < 3 || bh < 3 {
        return None;
    }
    let sub = image::imageops::crop_imm(g, bx, by, bw, bh).to_image();
    let (thr, ink_mean, paper_mean) = otsu(sub.as_raw());
    // No real ink: the two Otsu classes are just paper noise.
    if paper_mean - ink_mean < 50.0 {
        return None;
    }
    let mask: Vec<bool> = sub.as_raw().iter().map(|&p| p <= thr).collect();
    let (w, h) = (bw as usize, bh as usize);
    let comps: Vec<[usize; 4]> =
        components(&mask, w, h).into_iter().filter(|&[x, y, cw, ch]| !(x == 0 || y == 0 || x + cw >= w || y + ch >= h) && cw * ch >= 6).collect();
    let band = comps.iter().map(|c| c[3]).max()?;
    let keep: Vec<[usize; 4]> = comps.into_iter().filter(|c| c[2].max(c[3]) as f64 >= 0.12 * band as f64 && c[2].max(c[3]) >= 3).collect();
    if keep.is_empty() {
        return None;
    }
    let x0 = keep.iter().map(|c| c[0]).min()?;
    let y0 = keep.iter().map(|c| c[1]).min()?;
    let x1 = keep.iter().map(|c| c[0] + c[2] - 1).max()?;
    let y1 = keep.iter().map(|c| c[1] + c[3] - 1).max()?;
    let pad = 3;
    let (x0, y0) = (x0.saturating_sub(pad), y0.saturating_sub(pad));
    let (x1, y1) = ((x1 + pad).min(w - 1), (y1 + pad).min(h - 1));
    Some([bx + x0 as u32, by + y0 as u32, (x1 - x0 + 1) as u32, (y1 - y0 + 1) as u32])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A synthetic ruled table: `rows`×`cols`, 3 px lines, with an ink blob in some cells.
    pub fn ruled(rows: u32, cols: u32) -> GrayImage {
        let (w, h) = (1200u32, 1600u32);
        let mut g = GrayImage::from_pixel(w, h, Luma([255]));
        let (x0, y0, cw, rh) = (100u32, 200u32, 200u32, 60u32);
        for r in 0..=rows {
            for x in x0..x0 + cols * cw {
                for t in 0..3 {
                    g.put_pixel(x, y0 + r * rh + t, Luma([0]));
                }
            }
        }
        for c in 0..=cols {
            for y in y0..y0 + rows * rh + 3 {
                for t in 0..3 {
                    g.put_pixel(x0 + c * cw + t, y, Luma([0]));
                }
            }
        }
        for x in 150..180 {
            for y in 220..240 {
                g.put_pixel(x, y, Luma([20]));
            }
        }
        g
    }

    #[test]
    fn finds_rows_and_cols() {
        let g = ruled(20, 5);
        let t = detect(&g);
        assert_eq!(t.len(), 1);
        assert_eq!((t[0].rows(), t[0].cols()), (20, 5));
        let cell = t[0].cell(0, 0);
        let ink = tight_ink(&g, cell).unwrap();
        assert!(ink[0] <= 150 && ink[0] + ink[2] >= 180, "{ink:?}");
        assert_eq!(tight_ink(&g, t[0].cell(3, 3)), None, "empty cell");
    }

    #[test]
    fn noise_does_not_grow_the_box() {
        // Paper noise everywhere (deterministic), one dark word in the middle.
        let mut g = GrayImage::from_fn(300, 80, |x, y| Luma([215u8.wrapping_add(((x * 7919 + y * 104_729) % 31) as u8)]));
        for x in 120..180 {
            for y in 30..50 {
                g.put_pixel(x, y, Luma([30]));
            }
        }
        let b = tight_ink(&g, [0, 0, 300, 80]).unwrap();
        assert_eq!(b, [117, 27, 66, 26]);
        let empty = GrayImage::from_fn(300, 80, |x, y| Luma([215u8.wrapping_add(((x * 7919 + y * 104_729) % 31) as u8)]));
        assert_eq!(tight_ink(&empty, [0, 0, 300, 80]), None);
    }

    #[test]
    fn deskew_recovers_angle() {
        let g = ruled(20, 5);
        let r = rotate(&g, 1.5);
        let a = deskew_angle(&r);
        assert!((a + 1.5).abs() <= 0.25, "angle {a}");
        let fixed = rotate(&r, a);
        let t = detect(&fixed);
        assert_eq!((t[0].rows(), t[0].cols()), (20, 5));
    }
}
