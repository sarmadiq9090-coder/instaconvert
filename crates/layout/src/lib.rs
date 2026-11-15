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

/// 8-connected components of `m` with their pixel count and mean gray level in `g`.
fn components_ink(m: &[bool], g: &GrayImage, w: usize, h: usize) -> Vec<([usize; 4], usize, f32)> {
    let px = g.as_raw();
    let mut seen = vec![false; w * h];
    let mut out = Vec::new();
    let mut stack = Vec::new();
    for start in 0..w * h {
        if !m[start] || seen[start] {
            continue;
        }
        let (mut x0, mut y0, mut x1, mut y1, mut n, mut sum) = (usize::MAX, usize::MAX, 0, 0, 0usize, 0u64);
        stack.push(start);
        seen[start] = true;
        while let Some(p) = stack.pop() {
            let (x, y) = (p % w, p / w);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
            n += 1;
            sum += u64::from(px[p]);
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
        out.push(([x0, y0, x1 - x0 + 1, y1 - y0 + 1], n, sum as f32 / n as f32));
    }
    out
}

/// Letter-sized light components in a row of at least this many are pale print.
const PALE_ROW: usize = 3;

/// The light components that are pale print (a grey footer or caption), with the dots among
/// them. A figure printed there has no other reader to catch its loss, so only lone light
/// components count as specks.
fn pale_rows(light: Vec<([u32; 4], u32)>) -> Vec<([u32; 4], u32)> {
    let cy = |c: &[u32; 4]| c[1] + c[3] / 2;
    let mut letters: Vec<[u32; 4]> = light.iter().filter(|(c, n)| *n >= 25 && c[3] >= 8).map(|(c, _)| *c).collect();
    letters.sort_by_key(cy);
    let mut rows: Vec<[u32; 4]> = Vec::new();
    let mut i = 0;
    while i < letters.len() {
        let (h, y) = (letters[i][3], cy(&letters[i]));
        let n = letters[i..].iter().take_while(|c| cy(c).abs_diff(y) <= h * 3 / 5).count();
        let mut band: Vec<[u32; 4]> = letters[i..i + n].iter().filter(|c| c[3] * 2 >= h && c[3] <= h * 2).copied().collect();
        band.sort_by_key(|c| c[0]);
        let mut run: Vec<[u32; 4]> = Vec::new();
        for c in band.into_iter().chain([[u32::MAX / 2, 0, 0, 0]]) {
            if run.last().is_some_and(|l| c[0] > l[0] + l[2] + h * 3) {
                if run.len() >= PALE_ROW {
                    rows.push(pad(run.iter().skip(1).fold(run[0], |a, r| union(a, *r)), h, u32::MAX / 2, u32::MAX / 2));
                }
                run.clear();
            }
            run.push(c);
        }
        i += n;
    }
    light.into_iter().filter(|(c, _)| rows.iter().any(|r| c[0] + c[2] > r[0] && c[0] < r[0] + r[2] && cy(c) >= r[1] && cy(c) <= r[1] + r[3])).collect()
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

/// How many glyph-sized blobs of ink a page holds: how much writing is on it, from pixels alone.
/// Dots and specks are too small to count; ruling lines and pictures are too big; scan noise is
/// light and small, so a light blob counts only from the size of a letter.
pub fn glyph_count(g: &GrayImage, dpi: u32) -> usize {
    let (w, h) = (g.width() as usize, g.height() as usize);
    if w == 0 || h == 0 {
        return 0;
    }
    let (min, max) = ((dpi / 60).max(3), dpi.max(30));
    components_ink(&binarize(g), g, w, h)
        .iter()
        .filter(|(_, n, mean)| *mean < 150.0 || *n >= 25)
        .filter(|(c, _, _)| c[2].max(c[3]) as u32 >= min && c[2] as u32 <= max && c[3] as u32 <= max)
        .count()
}

/// Does the writing run down the page? Letters have their nearest neighbour along the line, so on
/// a page turned sideways most nearest neighbours sit above or below. From pixels alone, and
/// indifferent to skew and to paper noise (only dark blobs of a letter's size count, and only
/// those with a neighbour about a letter away: lone marks in table cells say nothing).
pub fn runs_sideways(g: &GrayImage, dpi: u32) -> bool {
    let (w, h) = (g.width() as usize, g.height() as usize);
    if w == 0 || h == 0 {
        return false;
    }
    let max = (dpi as usize / 3).max(10);
    let blobs: Vec<(i64, i64, i64)> = components_ink(&binarize(g), g, w, h)
        .iter()
        .filter(|(c, n, mean)| *mean < 150.0 && *n >= 25 && c[2] <= max && c[3] <= max)
        .map(|(c, _, _)| ((c[0] + c[2] / 2) as i64, (c[1] + c[3] / 2) as i64, c[2].min(c[3]) as i64))
        .collect();
    let (mut close, mut along_y) = (0usize, 0usize);
    for (i, a) in blobs.iter().enumerate() {
        let nearest = blobs.iter().enumerate().filter(|(j, _)| *j != i).min_by_key(|(_, b)| (a.0 - b.0).pow(2) + (a.1 - b.1).pow(2));
        let Some((_, b)) = nearest else { continue };
        let (dx, dy) = ((a.0 - b.0).abs(), (a.1 - b.1).abs());
        if dx.max(dy) <= a.2 * 2 {
            close += 1;
            along_y += usize::from(dy > dx);
        }
    }
    close >= 30 && along_y * 10 > close * 6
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

/// A line of text outside the tables, split into segments at wide gaps (e.g. the left
/// and right halves of a letterhead). Boxes are x, y, w, h in page pixels, with 3 px of
/// original pixels around the ink.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextLine {
    pub bbox: [u32; 4],
    pub segments: Vec<[u32; 4]>,
    /// Typical letter height (median component height of the line).
    pub x_height: u32,
}

/// A large non-text mark: a stamp (round or square dense blob), a signature (thin, wide
/// strokes) or another image (logo).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkKind {
    Stamp,
    Signature,
    Image,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mark {
    pub kind: MarkKind,
    pub bbox: [u32; 4],
}

fn overlaps(a: [u32; 4], b: [u32; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

fn union(a: [u32; 4], b: [u32; 4]) -> [u32; 4] {
    let (x0, y0) = (a[0].min(b[0]), a[1].min(b[1]));
    let (x1, y1) = ((a[0] + a[2]).max(b[0] + b[2]), (a[1] + a[3]).max(b[1] + b[3]));
    [x0, y0, x1 - x0, y1 - y0]
}

fn pad(b: [u32; 4], p: u32, w: u32, h: u32) -> [u32; 4] {
    let (x0, y0) = (b[0].saturating_sub(p), b[1].saturating_sub(p));
    let (x1, y1) = ((b[0] + b[2] + p).min(w), (b[1] + b[3] + p).min(h));
    [x0, y0, x1 - x0, y1 - y0]
}

/// Text lines and large marks outside `exclude` (the table grids), top to bottom.
pub fn page_text(g: &GrayImage, exclude: &[[u32; 4]]) -> (Vec<TextLine>, Vec<Mark>) {
    let (w, h) = (g.width() as usize, g.height() as usize);
    if w < 50 || h < 50 {
        return (vec![], vec![]);
    }
    let mut b = binarize(g);
    for e in exclude {
        let [x, y, ew, eh] = pad(*e, 4, w as u32, h as u32);
        for yy in y..y + eh {
            for xx in x..x + ew {
                b[yy as usize * w + xx as usize] = false;
            }
        }
    }
    // Components with their ink: scan specks are light (paper noise passes the adaptive
    // threshold), printed text and stamps are dark. Light components are dropped, unless
    // they stand in a row like print.
    let (dark, light): (Vec<_>, Vec<_>) =
        components_ink(&b, g, w, h).into_iter().filter(|(c, n, _)| c[2] * c[3] >= 6 && *n >= 6).partition(|(_, _, mean)| *mean < 150.0);
    let strip = |v: Vec<([usize; 4], usize, f32)>| v.into_iter().map(|(c, n, _)| (c.map(|x| x as u32), n as u32)).collect::<Vec<_>>();
    let mut comps = strip(dark);
    let light = strip(light);
    comps.extend(pale_rows(light.clone()));
    // Text height from letter-sized components (not dots, not specks).
    let mut hs: Vec<u32> = comps.iter().filter(|(c, n)| *n >= 25 && c[3] >= 8).map(|(c, _)| c[3]).collect();
    if hs.is_empty() {
        return (vec![], vec![]);
    }
    hs.sort_unstable();
    let med = hs[hs.len() / 2].max(8);
    // Big components: marks (stamps, signatures, logos); page-sized ones are borders.
    let mut marks: Vec<Mark> = Vec::new();
    let mut seeds: Vec<[u32; 4]> = Vec::new();
    let mut small: Vec<[u32; 4]> = Vec::new();
    for (c, n) in comps {
        let big = c[3] > med * 4 && c[2] > med * 2;
        if big {
            if (c[2] as usize) < w * 7 / 10 && (c[3] as usize) < h / 3 {
                let density = n as f32 / (c[2] * c[3]) as f32;
                let aspect = c[2] as f32 / c[3] as f32;
                let kind = if density < 0.12 && aspect > 1.4 {
                    MarkKind::Signature
                } else if (0.6..=1.7).contains(&aspect) {
                    MarkKind::Stamp
                } else {
                    MarkKind::Image
                };
                marks.push(Mark { kind, bbox: c });
            }
        } else if n >= 25 && c[3] * 2 >= med {
            seeds.push(c);
        } else {
            small.push(c);
        }
    }
    // Lines from letter-sized seeds: a seed joins the line whose mean centre is within
    // 0.6 × text height (fixed tolerance: a band cannot grow into its neighbours).
    seeds.sort_by_key(|c| c[1] + c[3] / 2);
    struct L {
        cy_sum: u64,
        n: u64,
        comps: Vec<[u32; 4]>,
    }
    let tol = (med * 3 / 5).max(4) as u64;
    let mut ls: Vec<L> = Vec::new();
    for c in seeds {
        let cy = u64::from(c[1] + c[3] / 2);
        match ls.iter_mut().rev().take(3).find(|l| (l.cy_sum / l.n).abs_diff(cy) <= tol) {
            Some(l) => {
                l.cy_sum += cy;
                l.n += 1;
                l.comps.push(c);
            }
            None => ls.push(L { cy_sum: cy, n: 1, comps: vec![c] }),
        }
    }
    // The dots of a large title can form a band of their own: inside a wider line's box they
    // are that line (a separate line would be read as noise words).
    let boxed = |l: &L| l.comps.iter().skip(1).fold(l.comps[0], |a, c| union(a, *c));
    ls.sort_by_key(|l| std::cmp::Reverse(boxed(l)[2]));
    let slack = med / 2;
    let mut merged: Vec<L> = Vec::new();
    for l in ls {
        let b = boxed(&l);
        let host = merged.iter_mut().find(|m| {
            let a = boxed(m);
            b[0] + slack >= a[0] && b[0] + b[2] <= a[0] + a[2] + slack && b[1] + slack >= a[1] && b[1] + b[3] <= a[1] + a[3] + slack
        });
        match host {
            Some(m) => m.comps.extend(l.comps),
            None => merged.push(l),
        }
    }
    let mut ls = merged;
    // Dots and marks attach to the nearest line they sit on or next to; others are specks.
    for c in small {
        let cy = u64::from(c[1] + c[3] / 2);
        let near = ls
            .iter_mut()
            .filter(|l| {
                let (x0, x1) = (l.comps.iter().map(|k| k[0]).min().unwrap_or(0), l.comps.iter().map(|k| k[0] + k[2]).max().unwrap_or(0));
                c[0] + c[2] + med * 2 >= x0 && c[0] <= x1 + med * 2
            })
            .min_by_key(|l| (l.cy_sum / l.n).abs_diff(cy));
        if let Some(l) = near
            && (l.cy_sum / l.n).abs_diff(cy) <= u64::from(med)
        {
            l.comps.push(c);
        }
    }
    // A blurred ٠ or point is light, like paper noise, and a few of them can cut a line in two or
    // leave a number's tail outside it: light dots close to a line's ink, in its band, are ink.
    for l in &mut ls {
        let cy = l.cy_sum / l.n;
        let mut band: Vec<[u32; 4]> = light
            .iter()
            .filter(|(c, n)| *n >= 6 && c[3] * 2 < med && c[2] * 2 < med && u64::from(c[1] + c[3] / 2).abs_diff(cy) <= u64::from(med) * 3 / 5)
            .map(|(c, _)| *c)
            .collect();
        band.sort_by_key(|c| c[0]);
        for _ in 0..2 {
            for c in band.iter().chain(band.iter().rev()) {
                let touches = |k: &[u32; 4]| c[0] <= k[0] + k[2] + med && k[0] <= c[0] + c[2] + med;
                if !l.comps.contains(c) && l.comps.iter().any(touches) {
                    l.comps.push(*c);
                }
            }
        }
    }
    let mut lines: Vec<TextLine> = Vec::new();
    for l in ls {
        let mut v = l.comps;
        v.sort_by_key(|c| c[0]);
        let mut chs: Vec<u32> = v.iter().map(|c| c[3]).filter(|&ch| ch * 2 >= med).collect();
        chs.sort_unstable();
        let xh = chs.get(chs.len() / 2).copied().unwrap_or(med).max(4);
        let mut segs: Vec<([u32; 4], bool)> = Vec::new();
        for c in v {
            let seed = c[3] * 2 >= med;
            match segs.last_mut() {
                Some((s, has)) if c[0] <= s[0] + s[2] + xh * 3 => {
                    *s = union(*s, c);
                    *has |= seed;
                }
                _ => segs.push((c, seed)),
            }
        }
        // A segment needs a letter-sized part (a lone dot is not text).
        let segs: Vec<[u32; 4]> = segs.into_iter().filter(|(_, has)| *has).map(|(s, _)| pad(s, 3, w as u32, h as u32)).collect();
        if segs.is_empty() {
            continue;
        }
        let bbox = segs.iter().skip(1).fold(segs[0], |a, s| union(a, *s));
        lines.push(TextLine { bbox, segments: segs, x_height: xh });
    }
    lines.sort_by_key(|l| (l.bbox[1], l.bbox[0]));
    (lines, marks)
}

/// Does any mark of kind `Stamp` overlap `b`?
pub fn under_stamp(marks: &[Mark], b: [u32; 4]) -> bool {
    marks.iter().any(|m| m.kind == MarkKind::Stamp && overlaps(m.bbox, b))
}

/// Word boxes inside `bbox`, left → right: ink columns split at gaps wider than a quarter
/// of the ink height (Otsu inside the box).
pub fn word_boxes(g: &GrayImage, bbox: [u32; 4]) -> Vec<[u32; 4]> {
    let [bx, by, bw, bh] = bbox;
    let (bw, bh) = (bw.min(g.width().saturating_sub(bx)), bh.min(g.height().saturating_sub(by)));
    if bw < 3 || bh < 3 {
        return vec![];
    }
    let sub = image::imageops::crop_imm(g, bx, by, bw, bh).to_image();
    let (thr, ink, paper) = otsu(sub.as_raw());
    if paper - ink < 50.0 {
        return vec![];
    }
    let col: Vec<bool> = (0..bw).map(|x| (0..bh).any(|y| sub.get_pixel(x, y)[0] <= thr)).collect();
    let rows: Vec<u32> = (0..bh).filter(|&y| (0..bw).any(|x| sub.get_pixel(x, y)[0] <= thr)).collect();
    let (Some(&y0), Some(&y1)) = (rows.first(), rows.last()) else { return vec![] };
    let gap = ((y1 - y0 + 1) / 4).max(4);
    let mut out: Vec<[u32; 4]> = Vec::new();
    let (mut start, mut last): (Option<u32>, u32) = (None, 0);
    for x in 0..bw {
        if !col[x as usize] {
            continue;
        }
        match start {
            Some(s) if x - last > gap => {
                out.push([bx + s, by + y0, last + 1 - s, y1 - y0 + 1]);
                start = Some(x);
            }
            None => start = Some(x),
            _ => {}
        }
        last = x;
    }
    if let Some(s) = start {
        out.push([bx + s, by + y0, last + 1 - s, y1 - y0 + 1]);
    }
    out
}

// ------------------------------------------------------------------ photographed pages

/// The four corners of a photographed page (top-left, top-right, bottom-right, bottom-left, in
/// pixels of `g`): the largest bright region, clearly set off from a darker surround (a desk, a
/// screen's bezel) and smaller than the frame. `None` for a scan or a screenshot (the page fills
/// the frame), or when the region is no convex four-sided shape.
///
/// Cutting throws away everything around the region, so it is refused whenever what lies around
/// it may be part of the document (PR #15 council): a surround on fewer than three sides (a phone
/// screenshot with a dark header and a dark navigation bar, a scan with the scanner's bed along
/// two edges), a region square on in the frame (a page in a dark-mode viewer: a plain crop gives
/// the grid search nothing), and bright marks beyond noise in what would be thrown away (white
/// figures in a header, a toolbar's text, a logo; a desk or a bezel has none).
pub fn page_quad(g: &GrayImage) -> Option<[[f32; 2]; 4]> {
    let f = (g.width().max(g.height()) / 500).max(1);
    let small = image::imageops::resize(g, (g.width() / f).max(1), (g.height() / f).max(1), image::imageops::FilterType::Triangle);
    let (w, h) = (small.width() as usize, small.height() as usize);
    if w < 50 || h < 50 {
        return None;
    }
    let px = small.as_raw();
    let (thr, dark, bright) = otsu(px);
    // A page set off from its surround: two distinct levels, not ink on paper.
    if bright - dark < 40.0 {
        return None;
    }
    // The surround: dark pixels joined to the frame's edge. Everything else is page, its ink
    // and ruling lines included (they never reach the edge through the page's margin).
    let mut outside = vec![false; w * h];
    let mut stack: Vec<usize> = (0..w).flat_map(|x| [x, (h - 1) * w + x]).chain((0..h).flat_map(|y| [y * w, y * w + w - 1])).collect();
    while let Some(i) = stack.pop() {
        if outside[i] || px[i] > thr {
            continue;
        }
        outside[i] = true;
        let (x, y) = (i % w, i / w);
        if x > 0 {
            stack.push(i - 1);
        }
        if x + 1 < w {
            stack.push(i + 1);
        }
        if y > 0 {
            stack.push(i - w);
        }
        if y + 1 < h {
            stack.push(i + w);
        }
    }
    let mask: Vec<bool> = outside.iter().map(|o| !o).collect();
    // Largest 4-connected region of page.
    let mut label = vec![u32::MAX; w * h];
    let mut best: (usize, u32) = (0, 0);
    let mut id = 0u32;
    for s in 0..w * h {
        if !mask[s] || label[s] != u32::MAX {
            continue;
        }
        let mut n = 0usize;
        label[s] = id;
        stack.push(s);
        while let Some(i) = stack.pop() {
            n += 1;
            let (x, y) = (i % w, i / w);
            let mut go = |j: usize| {
                if mask[j] && label[j] == u32::MAX {
                    label[j] = id;
                    stack.push(j);
                }
            };
            if x > 0 {
                go(i - 1);
            }
            if x + 1 < w {
                go(i + 1);
            }
            if y > 0 {
                go(i - w);
            }
            if y + 1 < h {
                go(i + w);
            }
        }
        if n > best.0 {
            best = (n, id);
        }
        id += 1;
    }
    let (area, id) = best;
    // A page that fills the frame needs no help; a small bright patch is no page.
    if area < w * h * 3 / 10 || area > w * h * 95 / 100 {
        return None;
    }
    // A surround on three sides at least. A region that runs along two sides of the frame is a
    // screenshot between its dark header and its dark navigation bar, or a scan with the bed
    // along two edges: what is around it is part of the document (a header's figures). A tilted
    // page whose corner just reaches the frame's edge still has its surround on that side.
    let (mx, my) = ((w / 100).max(2), (h / 100).max(2));
    let (mut left, mut right, mut top, mut bottom) = (0usize, 0usize, 0usize, 0usize);
    for y in 0..h {
        left += usize::from((0..mx).any(|x| label[y * w + x] == id));
        right += usize::from((w - mx..w).any(|x| label[y * w + x] == id));
    }
    for x in 0..w {
        top += usize::from((0..my).any(|y| label[y * w + x] == id));
        bottom += usize::from((h - my..h).any(|y| label[y * w + x] == id));
    }
    let surround = [left * OPEN_SIDE < h, right * OPEN_SIDE < h, top * OPEN_SIDE < w, bottom * OPEN_SIDE < w];
    if surround.iter().filter(|b| **b).count() < 3 {
        return None;
    }
    // Corners: the region's extreme points along the two diagonals.
    let (mut tl, mut tr, mut br, mut bl) = ((i64::MAX, 0, 0), (i64::MIN, 0, 0), (i64::MIN, 0, 0), (i64::MAX, 0, 0));
    for (i, _) in label.iter().enumerate().filter(|(_, l)| **l == id) {
        let (x, y) = ((i % w) as i64, (i / w) as i64);
        if x + y < tl.0 {
            tl = (x + y, x, y);
        }
        if x + y > br.0 {
            br = (x + y, x, y);
        }
        if x - y > tr.0 {
            tr = (x - y, x, y);
        }
        if x - y < bl.0 {
            bl = (x - y, x, y);
        }
    }
    let q = [tl, tr, br, bl].map(|c| [c.1 as f32 + 0.5, c.2 as f32 + 0.5]);
    // Shoelace area: the quad must hold (nearly) the whole region, and be convex.
    let cross = |o: [f32; 2], a: [f32; 2], b: [f32; 2]| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let quad_area = (0..4).map(|k| q[k][0] * q[(k + 1) % 4][1] - q[(k + 1) % 4][0] * q[k][1]).sum::<f32>().abs() / 2.0;
    let convex = (0..4).all(|k| cross(q[k], q[(k + 1) % 4], q[(k + 2) % 4]) > 0.0);
    if !convex || quad_area < area as f32 * 0.9 || quad_area > area as f32 * 1.1 {
        return None;
    }
    // Square on in the frame: a crop, no perspective to undo. The grid search gains nothing, and
    // the page's surround (a viewer's toolbar) would be lost.
    let tilt = |a: [f32; 2], b: [f32; 2]| {
        let deg = (b[1] - a[1]).abs().atan2((b[0] - a[0]).abs()).to_degrees();
        deg.min(90.0 - deg)
    };
    if (0..4).map(|k| tilt(q[k], q[(k + 1) % 4])).fold(0.0f32, f32::max) < SQUARE_ON_DEG {
        return None;
    }
    let page: Vec<bool> = label.iter().map(|l| *l == id).collect();
    if bright_marks_outside(g, (w, h), &page, &q, thr, f) {
        return None;
    }
    let s = f as f32;
    Some(q.map(|c| [c[0] * s, c[1] * s]))
}

/// A side of the frame along which the region runs for this fraction (1/n) of its length or more
/// has no surround.
const OPEN_SIDE: usize = 3;

/// Edges all within this many degrees of the frame's axes: the region is square on.
const SQUARE_ON_DEG: f32 = 1.0;

/// Bright marks in what a cut would throw away: an 8-connected bright component of `g`, larger
/// than noise, outside both the page (`page`, a mask on the `w`×`h` reduced image) and its quad
/// `q` (in reduced pixels), each widened by a band: the reduced image's coarse edge, a bent
/// page's edge bulging past the quad, and a dim patch of paper cut off from the page's mask all
/// leave bright page pixels there. A desk or a bezel has none; a header's white figures, a
/// toolbar's text or a logo has.
fn bright_marks_outside(g: &GrayImage, (w, h): (usize, usize), page: &[bool], q: &[[f32; 2]; 4], thr: u8, f: u32) -> bool {
    // The page's mask widened by a band of at least 6 pixels of `g`.
    let r = 6usize.div_ceil(f as usize).max(2);
    let mut wide = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            wide[y * w + x] = (x.saturating_sub(r)..(x + r + 1).min(w)).any(|xx| page[y * w + xx]);
        }
    }
    let mut keep = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            keep[y * w + x] = (y.saturating_sub(r)..(y + r + 1).min(h)).any(|yy| wide[yy * w + x]);
        }
    }
    // Inside the quad, or less than `margin` reduced pixels outside one of its edges.
    let margin = (w.max(h) as f32 / 100.0).max(2.0);
    let near_quad = |x: f32, y: f32| {
        (0..4).all(|k| {
            let (a, b) = (q[k], q[(k + 1) % 4]);
            let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt().max(1.0);
            ((b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0])) / len >= -margin
        })
    };
    let (gw, gh) = (g.width() as usize, g.height() as usize);
    let raw = g.as_raw();
    let mut mark: Vec<bool> = (0..gw * gh)
        .map(|i| {
            let (x, y) = (i % gw, i / gw);
            raw[i] > thr
                && !keep[((y * h / gh).min(h - 1)) * w + (x * w / gw).min(w - 1)]
                && !near_quad((x as f32 + 0.5) * w as f32 / gw as f32, (y as f32 + 0.5) * h as f32 / gh as f32)
        })
        .collect();
    // Noise: a speck of dust, a glint, a few pixels of JPEG ringing.
    let noise = (f as usize * f as usize).max(12);
    let mut stack = Vec::new();
    for s in 0..gw * gh {
        if !mark[s] {
            continue;
        }
        mark[s] = false;
        stack.push(s);
        let mut n = 0usize;
        while let Some(i) = stack.pop() {
            n += 1;
            if n > noise {
                return true;
            }
            let (x, y) = (i % gw, i / gw);
            for yy in y.saturating_sub(1)..(y + 2).min(gh) {
                for xx in x.saturating_sub(1)..(x + 2).min(gw) {
                    let j = yy * gw + xx;
                    if mark[j] {
                        mark[j] = false;
                        stack.push(j);
                    }
                }
            }
        }
    }
    false
}

/// The homography taking the unit rectangle `w`×`h` onto the quad `q` (TL, TR, BR, BL): solved
/// as the 8×8 linear system of the four corner pairs.
fn homography(w: f32, h: f32, q: &[[f32; 2]; 4]) -> Option<[f64; 8]> {
    let src = [[0.0, 0.0], [f64::from(w), 0.0], [f64::from(w), f64::from(h)], [0.0, f64::from(h)]];
    let mut a = [[0.0f64; 9]; 8];
    for k in 0..4 {
        let ([x, y], [u, v]) = (src[k], [f64::from(q[k][0]), f64::from(q[k][1])]);
        a[2 * k] = [x, y, 1.0, 0.0, 0.0, 0.0, -x * u, -y * u, u];
        a[2 * k + 1] = [0.0, 0.0, 0.0, x, y, 1.0, -x * v, -y * v, v];
    }
    for c in 0..8 {
        let p = (c..8).max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs()))?;
        if a[p][c].abs() < 1e-9 {
            return None;
        }
        a.swap(c, p);
        for r in 0..8 {
            if r != c {
                let k = a[r][c] / a[c][c];
                for j in c..9 {
                    a[r][j] -= k * a[c][j];
                }
            }
        }
    }
    let mut out = [0.0; 8];
    for (i, o) in out.iter_mut().enumerate() {
        *o = a[i][8] / a[i][i];
    }
    Some(out)
}

/// A photographed page cut out of its surround and seen square on: the page quad
/// ([`page_quad`]) warped back to a rectangle (bilinear, white outside). `None` when there is
/// no such quad: the page is used as it is.
pub fn rectify_page(g: &GrayImage) -> Option<GrayImage> {
    let q = page_quad(g)?;
    let d = |a: [f32; 2], b: [f32; 2]| ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt();
    let (w, h) = (d(q[0], q[1]).max(d(q[3], q[2])), d(q[0], q[3]).max(d(q[1], q[2])));
    if w < 50.0 || h < 50.0 {
        return None;
    }
    let m = homography(w, h, &q)?;
    let (ow, oh) = (w.round() as u32, h.round() as u32);
    let (gw, gh) = (g.width(), g.height());
    let mut out = GrayImage::from_pixel(ow, oh, Luma([255]));
    for y in 0..oh {
        for x in 0..ow {
            let (xf, yf) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
            let z = m[6] * xf + m[7] * yf + 1.0;
            let sx = ((m[0] * xf + m[1] * yf + m[2]) / z - 0.5) as f32;
            let sy = ((m[3] * xf + m[4] * yf + m[5]) / z - 0.5) as f32;
            if sx < 0.0 || sy < 0.0 || sx >= (gw - 1) as f32 || sy >= (gh - 1) as f32 {
                continue;
            }
            let (x0, y0) = (sx as u32, sy as u32);
            let (fx, fy) = (sx - x0 as f32, sy - y0 as f32);
            let p = |xx, yy| f32::from(g.get_pixel(xx, yy)[0]);
            let v = p(x0, y0) * (1.0 - fx) * (1.0 - fy) + p(x0 + 1, y0) * fx * (1.0 - fy) + p(x0, y0 + 1) * (1.0 - fx) * fy + p(x0 + 1, y0 + 1) * fx * fy;
            out.put_pixel(x, y, Luma([v.round() as u8]));
        }
    }
    Some(out)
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
    fn lines_outside_the_grid() {
        let mut g = ruled(5, 3);
        // Two "words" on one line above the table and a lone line below it.
        let blob = |g: &mut GrayImage, x0: u32, y0: u32, w: u32| {
            for x in x0..x0 + w {
                for y in y0..y0 + 24 {
                    g.put_pixel(x, y, Luma([10]));
                }
            }
        };
        blob(&mut g, 200, 100, 80);
        blob(&mut g, 300, 100, 60);
        blob(&mut g, 900, 100, 40); // far right: a second segment
        blob(&mut g, 150, 700, 120);
        let grids = detect(&g);
        let (lines, marks) = page_text(&g, &[grids[0].bbox]);
        assert!(marks.is_empty());
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(lines[0].segments.len(), 2);
        assert_eq!(word_boxes(&g, lines[0].segments[0]).len(), 2);
    }

    #[test]
    fn light_specks_are_not_text_and_bands_do_not_run_away() {
        // Paper with light specks everywhere (scan noise) and one dark title line.
        let mut g = GrayImage::from_fn(1200, 1600, |x, y| Luma([if (x * 7 + y * 13) % 97 < 2 { 185 } else { 235 }]));
        for i in 0..12u32 {
            for x in 300 + i * 40..330 + i * 40 {
                for y in 100..130 {
                    g.put_pixel(x, y, Luma([25]));
                }
            }
        }
        // Isolated light blobs the size of letters: still noise.
        for (x0, y0) in [(100u32, 800u32), (900, 1200), (500, 1500)] {
            for x in x0..x0 + 12 {
                for y in y0..y0 + 14 {
                    g.put_pixel(x, y, Luma([190]));
                }
            }
        }
        let (lines, marks) = page_text(&g, &[]);
        assert!(marks.is_empty(), "{marks:?}");
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].bbox[3] < 50, "one line, not a page-high band: {:?}", lines[0].bbox);
    }

    #[test]
    fn the_dots_of_a_title_are_not_a_line() {
        let mut g = GrayImage::from_pixel(1200, 400, Luma([245]));
        let mut block = |x0: u32, y0: u32, w: u32, h: u32| {
            for x in x0..x0 + w {
                for y in y0..y0 + h {
                    g.put_pixel(x, y, Luma([25]));
                }
            }
        };
        // Letters, one of them tall, and dots high above the others.
        for i in 0..14u32 {
            block(200 + i * 40, 130, 20, 30);
        }
        block(240, 112, 20, 48);
        for i in 0..4u32 {
            block(320 + i * 90, 108, 16, 16);
        }
        let (lines, marks) = page_text(&g, &[]);
        assert!(marks.is_empty(), "{marks:?}");
        assert_eq!(lines.len(), 1, "{lines:?}");
    }

    #[test]
    fn pale_print_in_a_row_is_text() {
        // A grey footer on clean paper, among the same specks as above: it must not vanish
        // (a figure outside the tables has no other reader to catch it).
        let mut g = GrayImage::from_fn(1200, 1600, |x, y| Luma([if (x * 7 + y * 13) % 97 < 2 { 215 } else { 245 }]));
        for i in 0..5u32 {
            for x in 300 + i * 40..318 + i * 40 {
                for y in 700..730 {
                    g.put_pixel(x, y, Luma([165]));
                }
            }
        }
        for (x0, y0) in [(100u32, 300u32), (900, 1200), (500, 1500)] {
            for x in x0..x0 + 12 {
                for y in y0..y0 + 14 {
                    g.put_pixel(x, y, Luma([190]));
                }
            }
        }
        let (lines, _) = page_text(&g, &[]);
        assert_eq!(lines.len(), 1, "{lines:?}");
        let b = lines[0].bbox;
        assert!(b[1] < 705 && b[1] + b[3] > 725 && b[2] >= 170, "{b:?}");
    }

    #[test]
    fn writing_that_runs_down_the_page_is_told_apart() {
        // Lines of glyph-sized blobs, close along the line, far apart across it.
        let mut g = GrayImage::from_pixel(1200, 1600, Luma([240]));
        for row in 0..10u32 {
            for col in 0..30u32 {
                for y in 100 + row * 90..128 + row * 90 {
                    for x in 100 + col * 30..118 + col * 30 {
                        g.put_pixel(x, y, Luma([20]));
                    }
                }
            }
        }
        assert!(!runs_sideways(&g, 300));
        assert!(runs_sideways(&image::imageops::rotate90(&g), 300));
        assert!(!runs_sideways(&image::imageops::rotate180(&g), 300));
        assert!(!runs_sideways(&GrayImage::from_pixel(1200, 1600, Luma([240])), 300), "an empty page");
    }

    #[test]
    fn scan_noise_is_not_counted_as_glyphs() {
        let mut g = GrayImage::from_fn(1200, 1600, |x, y| Luma([if (x * 7 + y * 13) % 97 < 2 { 185 } else { 235 }]));
        let clean = glyph_count(&g, 300);
        assert!(clean < 20, "paper noise alone: {clean}");
        for i in 0..30u32 {
            for y in 300..330 {
                for x in 100 + i * 30..116 + i * 30 {
                    g.put_pixel(x, y, Luma([20]));
                }
            }
        }
        let n = glyph_count(&g, 300);
        assert!((30..50).contains(&n), "30 glyphs: {n}");
    }

    #[test]
    fn faint_dots_stay_with_their_line() {
        // Digits, then light dots (a blurred ٠٠٠), then more digits far beyond a segment's gap.
        let mut g = GrayImage::from_pixel(1400, 400, Luma([240]));
        let mut put = |x0: u32, w: u32, y0: u32, h: u32, v: u8| {
            for y in y0..y0 + h {
                for x in x0..x0 + w {
                    g.put_pixel(x, y, Luma([v]));
                }
            }
        };
        for i in 0..4u32 {
            put(100 + i * 26, 18, 100, 30, 20);
        }
        for i in 0..9u32 {
            put(210 + i * 22, 5, 120, 5, 170);
        }
        for i in 0..4u32 {
            put(420 + i * 26, 18, 100, 30, 20);
        }
        let (lines, _) = page_text(&g, &[]);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].segments.len(), 1, "{:?}", lines[0].segments);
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
