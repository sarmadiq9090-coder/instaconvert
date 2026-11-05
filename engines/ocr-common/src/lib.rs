//! Shared helpers for the ONNX readers in `engines/`:
//! - [`runtime`]: load ONNX Runtime once per process (`load-dynamic`), CPU only;
//! - [`Pool`]: one `Session` per concurrent caller (`Session::run` needs `&mut`);
//! - [`crop`]: cut a job's box out of the page (the pipeline already applied the crop rules);
//! - [`ctc_decode`]: greedy CTC with a character mask, per-character probabilities,
//!   `p_min` and k-best single-substitution alternatives;
//! - [`visual_to_logical`]: recognisers emit left-to-right visual order; Arabic words are
//!   turned into logical order the same way the text layer is (pipeline/src/text.rs).

use std::path::PathBuf;
use std::sync::{Condvar, Mutex, OnceLock};

use model::Gray;
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;

/// Model runs in this process (a load-independent measure of work for speed work).
static RUNS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn inference_count() -> u64 {
    RUNS.load(std::sync::atomic::Ordering::Relaxed)
}

static ENV: OnceLock<Result<ort::environment::Environment, String>> = OnceLock::new();

/// Candidate paths of the ONNX Runtime library, in search order:
/// `ORT_DYLIB_PATH`, next to the executable, then the model folders (`models::dirs()`).
pub fn runtime_candidates() -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Some(p) = std::env::var_os("ORT_DYLIB_PATH") {
        v.push(PathBuf::from(p));
    }
    let name = if cfg!(windows) { "onnxruntime.dll" } else { "libonnxruntime.so" };
    if let Ok(exe) = std::env::current_exe()
        && let Some(d) = exe.parent()
    {
        v.push(d.join(name));
    }
    if let Some(p) = models::present("onnxruntime") {
        v.push(p);
    }
    v
}

/// Load the runtime once. `Err` (cached) when no library is found or it fails to load;
/// engines then report `available() == false` and the pipeline flags instead of guessing.
pub fn runtime() -> Result<&'static ort::environment::Environment, String> {
    ENV.get_or_init(|| {
        let Some(p) = runtime_candidates().into_iter().find(|p| p.is_file()) else {
            return Err("ONNX Runtime library not found".into());
        };
        let b = ort::init_from(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        b.with_name("instaconvert").build().map_err(|e| e.to_string())
    })
    .as_ref()
    .map_err(Clone::clone)
}

/// A lazily-filled pool of sessions on one model file.
pub struct Pool {
    model: &'static str,
    /// Idle sessions, and how many exist in all.
    sessions: Mutex<(Vec<Session>, usize)>,
    free: Condvar,
    loaded: OnceLock<Result<PathBuf, String>>,
}

/// Sessions per model. Each holds its model and its working memory, and the worker's job has a
/// memory limit: without a cap, memory grows with the machine's core count until the worker
/// is killed. More threads than this wait their turn.
fn max_sessions() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 6)
}

impl Pool {
    pub const fn new(model: &'static str) -> Self {
        Self { model, sessions: Mutex::new((Vec::new(), 0)), free: Condvar::new(), loaded: OnceLock::new() }
    }

    /// The model file, if present in the cache with the right sha256, and the runtime loads.
    pub fn path(&self) -> Result<PathBuf, String> {
        self.loaded
            .get_or_init(|| {
                let p = models::present(self.model).ok_or_else(|| format!("model {} missing or wrong sha256", self.model))?;
                runtime()?;
                Ok(p)
            })
            .clone()
    }

    pub fn available(&self) -> bool {
        self.path().is_ok()
    }

    fn open(&self) -> Result<Session, String> {
        let p = self.path()?;
        let e = |e: ort::Error<_>| e.to_string();
        Session::builder(runtime()?)
            .map_err(|e| e.to_string())?
            .with_optimization_level(GraphOptimizationLevel::Level3)
            .map_err(e)?
            .with_intra_threads(1)
            .map_err(e)?
            .with_inter_threads(1)
            .map_err(e)?
            // Crops differ in size: a memory pattern or arena only keeps the largest ever seen.
            .with_memory_pattern(false)
            .map_err(e)?
            .with_execution_providers([ort::ep::CPU::default().with_arena_allocator(false).build()])
            .map_err(e)?
            .commit_from_file(&p)
            .map_err(|e| e.to_string())
    }

    /// Run `f` with a session from the pool (a new one when all are busy).
    pub fn with<R>(&self, f: impl FnOnce(&mut Session) -> Result<R, String>) -> Result<R, String> {
        let mut guard = self.sessions.lock().map_err(|e| e.to_string())?;
        let idle = loop {
            if let Some(s) = guard.0.pop() {
                break Some(s);
            }
            if guard.1 < max_sessions() {
                guard.1 += 1;
                break None;
            }
            guard = self.free.wait(guard).map_err(|e| e.to_string())?;
        };
        drop(guard);
        let mut s = match idle {
            Some(s) => s,
            None => match self.open() {
                Ok(s) => s,
                Err(e) => {
                    if let Ok(mut g) = self.sessions.lock() {
                        g.1 -= 1;
                    }
                    self.free.notify_one();
                    return Err(e);
                }
            },
        };
        let r = f(&mut s);
        RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if let Ok(mut g) = self.sessions.lock() {
            g.0.push(s);
        }
        self.free.notify_one();
        r
    }

    /// A custom metadata entry of the model (e.g. PP-OCR's `character` dictionary).
    pub fn meta(&self, key: &str) -> Result<Option<String>, String> {
        self.with(|s| Ok(s.metadata().map_err(|e| e.to_string())?.custom(key)))
    }
}

/// An owned grayscale crop.
#[derive(Debug, Clone)]
pub struct Crop {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

impl Crop {
    pub fn get(&self, x: u32, y: u32) -> u8 {
        self.px[(y * self.w + x) as usize]
    }
}

/// Cut `bbox` (x, y, w, h) out of the page, clamped. `None` when it is degenerate.
pub fn crop(page: &Gray<'_>, bbox: [u32; 4]) -> Option<Crop> {
    let [x, y, w, h] = bbox;
    if x >= page.w || y >= page.h {
        return None;
    }
    let (w, h) = (w.min(page.w - x), h.min(page.h - y));
    if w < 2 || h < 4 {
        return None;
    }
    let mut px = Vec::with_capacity((w * h) as usize);
    for yy in y..y + h {
        let row = (yy * page.w + x) as usize;
        px.extend_from_slice(&page.px[row..row + w as usize]);
    }
    Some(Crop { w, h, px })
}

/// Bilinear resize of a crop to `nw`×`nh` (area-averaged when shrinking a lot).
pub fn resize(c: &Crop, nw: u32, nh: u32) -> Vec<f32> {
    let img = image::GrayImage::from_raw(c.w, c.h, c.px.clone()).expect("crop size");
    let filter = if nh < c.h / 2 { image::imageops::FilterType::Triangle } else { image::imageops::FilterType::CatmullRom };
    let r = image::imageops::resize(&img, nw.max(1), nh.max(1), filter);
    r.into_raw().into_iter().map(f32::from).collect()
}

/// Otsu threshold of a buffer (ink = value ≤ threshold).
pub fn otsu(px: &[u8]) -> u8 {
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
        let between = w_b * w_f * (sum_b / w_b - (sum - sum_b) / w_f).powi(2);
        if between > best {
            best = between;
            thr = t as u8;
        }
    }
    thr
}

/// Word spans (x0, x1 exclusive) of a one-line crop, left → right: ink columns separated by
/// gaps wider than a quarter of the ink height. Each span keeps up to 3 px of original
/// pixels on both sides (never white padding).
pub fn word_spans(c: &Crop) -> Vec<(u32, u32)> {
    let thr = otsu(&c.px);
    let ink_col: Vec<u32> = (0..c.w).map(|x| (0..c.h).filter(|&y| c.get(x, y) <= thr).count() as u32).collect();
    let rows: Vec<u32> = (0..c.h).filter(|&y| (0..c.w).any(|x| c.get(x, y) <= thr)).collect();
    let ink_h = match (rows.first(), rows.last()) {
        (Some(a), Some(b)) => b - a + 1,
        _ => return vec![],
    };
    let min_gap = (ink_h / 4).max(4);
    let mut spans: Vec<(u32, u32)> = Vec::new();
    let (mut start, mut last_ink): (Option<u32>, u32) = (None, 0);
    for x in 0..c.w {
        if ink_col[x as usize] > 0 {
            if let Some(s) = start {
                if x - last_ink > min_gap {
                    spans.push((s, last_ink + 1));
                    start = Some(x);
                }
            } else {
                start = Some(x);
            }
            last_ink = x;
        }
    }
    if let Some(s) = start {
        spans.push((s, last_ink + 1));
    }
    spans.into_iter().map(|(a, b)| (a.saturating_sub(3), (b + 3).min(c.w))).collect()
}

/// Columns `x0..x1` of a crop.
pub fn sub_crop(c: &Crop, x0: u32, x1: u32) -> Crop {
    let w = x1 - x0;
    let mut px = Vec::with_capacity((w * c.h) as usize);
    for y in 0..c.h {
        let r = (y * c.w) as usize;
        px.extend_from_slice(&c.px[r + x0 as usize..r + x1 as usize]);
    }
    Crop { w, h: c.h, px }
}

/// One emitted character.
#[derive(Debug, Clone, PartialEq)]
pub struct DChar {
    pub ch: char,
    /// Peak probability of this class over its frames (unmasked softmax).
    pub p: f32,
    /// Frame of the peak.
    pub frame: usize,
    /// Best other allowed character at the peak frame, with its probability.
    pub alt: Option<(char, f32)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Decoded {
    pub chars: Vec<DChar>,
    /// Minimum over characters of their probability, also lowered by a likely dropped
    /// character (a non-emitted class that peaks at a blank frame).
    pub p_min: f32,
}

impl Decoded {
    pub fn text(&self) -> String {
        self.chars.iter().map(|c| c.ch).collect()
    }

    /// Up to `k` alternative strings: single substitutions by each character's runner-up,
    /// most probable first. They feed suggestions only; never applied automatically.
    pub fn alts(&self, k: usize) -> Vec<String> {
        let mut cands: Vec<(f32, String)> = Vec::new();
        for (i, c) in self.chars.iter().enumerate() {
            if let Some((a, q)) = c.alt
                && q > 0.005
            {
                let s: String = self.chars.iter().enumerate().map(|(j, d)| if j == i { a } else { d.ch }).collect();
                cands.push((q / c.p.max(1e-6), s));
            }
        }
        cands.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut out: Vec<String> = Vec::new();
        for (_, s) in cands {
            if !out.contains(&s) && out.len() < k {
                out.push(s);
            }
        }
        out
    }
}

/// Greedy CTC over `probs` (`t` frames × `c` classes, row-major). `blank` is the blank
/// class; `vocab(i)` maps a class to its character; `allowed(ch)` masks the decision
/// (e.g. digits and separators in a number column). Probabilities stay unmasked, so a
/// frame whose true argmax is a disallowed character gets a low `p` and is flagged later.
/// When `softmax` is true the scores are logits and are normalised per frame first.
pub fn ctc_decode(
    raw: &[f32],
    t: usize,
    c: usize,
    blank: usize,
    vocab: &dyn Fn(usize) -> Option<char>,
    allowed: &dyn Fn(char) -> bool,
    softmax: bool,
) -> Decoded {
    let mut probs = raw[..t * c].to_vec();
    if softmax {
        for f in probs.chunks_mut(c) {
            let m = f.iter().copied().fold(f32::MIN, f32::max);
            let mut s = 0.0;
            for v in f.iter_mut() {
                *v = (*v - m).exp();
                s += *v;
            }
            for v in f.iter_mut() {
                *v /= s;
            }
        }
    }
    let ok = |i: usize| i == blank || vocab(i).is_some_and(allowed);
    let mut chars: Vec<DChar> = Vec::new();
    let mut classes: Vec<usize> = Vec::new();
    let mut prev = blank;
    // (frame, class, prob) of characters that nearly won a blank frame.
    let mut near: Vec<(usize, usize, f32)> = Vec::new();
    for fi in 0..t {
        let f = &probs[fi * c..(fi + 1) * c];
        // Best and second-best allowed classes.
        let (mut b1, mut b2) = (usize::MAX, usize::MAX);
        for i in 0..c {
            if !ok(i) {
                continue;
            }
            if b1 == usize::MAX || f[i] > f[b1] {
                b2 = b1;
                b1 = i;
            } else if b2 == usize::MAX || f[i] > f[b2] {
                b2 = i;
            }
        }
        if b1 == usize::MAX {
            continue;
        }
        if b1 == blank {
            if b2 != usize::MAX && b2 != blank {
                near.push((fi, b2, f[b2]));
            }
            prev = blank;
            continue;
        }
        let ch = vocab(b1).unwrap_or('\u{FFFD}');
        let alt = (b2 != usize::MAX && b2 != blank).then(|| (vocab(b2).unwrap_or('\u{FFFD}'), f[b2]));
        if b1 == prev {
            if let Some(last) = chars.last_mut()
                && f[b1] > last.p
            {
                last.p = f[b1];
                last.frame = fi;
                last.alt = alt;
            }
        } else {
            chars.push(DChar { ch, p: f[b1], frame: fi, alt });
            classes.push(b1);
        }
        prev = b1;
    }
    // A near-winner at a blank frame that is neither neighbour is a character that may
    // have been dropped (boundary frames between two emitted characters are normal).
    let mut drop_risk = 0.0f32;
    for (fi, cls, p) in near {
        let before = chars.iter().rposition(|d| d.frame < fi).map(|i| classes[i]);
        let after = chars.iter().position(|d| d.frame > fi).map(|i| classes[i]);
        if Some(cls) != before && Some(cls) != after {
            drop_risk = drop_risk.max(p);
        }
    }
    let p_chars = chars.iter().map(|c| c.p).fold(1.0f32, f32::min);
    let p_min = if chars.is_empty() { 0.0 } else { p_chars.min(1.0 - drop_risk) };
    Decoded { chars, p_min }
}

fn is_rtl(c: char) -> bool {
    matches!(c, '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}')
        && !matches!(c, '\u{0660}'..='\u{0669}' | '\u{06F0}'..='\u{06F9}' | '\u{066B}' | '\u{066C}')
}

/// Visual (left-to-right) recogniser output → logical order. Words split on spaces;
/// Arabic words are reversed; in a line with any Arabic letter the word order is reversed
/// too, except that runs of non-Arabic words keep their order (same rule as the text layer).
pub fn visual_to_logical(visual: &str) -> String {
    let words: Vec<(bool, String)> = visual
        .split(' ')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let r = w.chars().any(is_rtl);
            (r, if r { w.chars().rev().collect() } else { w.to_string() })
        })
        .collect();
    let mut ws = words;
    if ws.iter().any(|w| w.0) {
        ws.reverse();
        let mut i = 0;
        while i < ws.len() {
            if ws[i].0 {
                i += 1;
                continue;
            }
            let j = (i..ws.len()).find(|&k| ws[k].0).unwrap_or(ws.len());
            ws[i..j].reverse();
            i = j;
        }
    }
    ws.into_iter().map(|w| w.1).collect::<Vec<_>>().join(" ")
}

/// Western ASCII digits and the separators a number cell may hold.
pub fn numeric_char(c: char) -> bool {
    c.is_ascii_digit() || matches!(c, ',' | '.' | '/' | '-' | '(' | ')' | ' ')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(rows: &[&[f32]]) -> (Vec<f32>, usize, usize) {
        let c = rows[0].len();
        (rows.iter().flat_map(|r| r.iter().copied()).collect(), rows.len(), c)
    }

    #[test]
    fn ctc_collapses_and_keeps_runner_up() {
        // classes: 0 blank, 1 '1', 2 '7', 3 'x'
        let v = |i: usize| ['\0', '1', '7', 'x'].get(i).copied().filter(|&c| c != '\0');
        let (p, t, c) = frames(&[&[0.1, 0.8, 0.1, 0.0], &[0.1, 0.9, 0.0, 0.0], &[0.9, 0.05, 0.05, 0.0], &[0.15, 0.0, 0.6, 0.25], &[0.95, 0.0, 0.05, 0.0]]);
        let d = ctc_decode(&p, t, c, 0, &v, &|_| true, false);
        assert_eq!(d.text(), "17");
        assert!((d.chars[0].p - 0.9).abs() < 1e-6);
        assert!((d.p_min - 0.6).abs() < 1e-6);
        assert_eq!(d.alts(3)[0], "1x");
        // With 'x' masked it is never proposed.
        let d = ctc_decode(&p, t, c, 0, &v, &|ch| ch != 'x', false);
        assert_eq!(d.text(), "17");
        assert!(d.alts(3).iter().all(|a| !a.contains('x')));
    }

    #[test]
    fn masked_argmax_keeps_unmasked_probability() {
        let v = |i: usize| ['\0', '1', 'l'].get(i).copied().filter(|&c| c != '\0');
        let (p, t, c) = frames(&[&[0.05, 0.25, 0.7], &[0.9, 0.05, 0.05]]);
        let d = ctc_decode(&p, t, c, 0, &v, &|ch| ch.is_ascii_digit(), false);
        assert_eq!(d.text(), "1");
        assert!(d.p_min < 0.3, "a forced digit must stay doubtful");
    }

    #[test]
    fn dropped_character_lowers_p_min() {
        let v = |i: usize| ['\0', '5', '0', '3'].get(i).copied().filter(|&c| c != '\0');
        // A boundary frame (runner-up = the next character) is normal …
        let (p, t, c) = frames(&[&[0.0, 1.0, 0.0, 0.0], &[0.55, 0.0, 0.45, 0.0], &[0.0, 0.0, 1.0, 0.0]]);
        assert_eq!(ctc_decode(&p, t, c, 0, &v, &|_| true, false).p_min, 1.0);
        // … a third character that nearly appeared is not.
        let (p, t, c) = frames(&[&[0.0, 1.0, 0.0, 0.0], &[0.55, 0.0, 0.0, 0.45], &[0.0, 0.0, 1.0, 0.0]]);
        let d = ctc_decode(&p, t, c, 0, &v, &|_| true, false);
        assert_eq!(d.text(), "50");
        assert!((d.p_min - 0.55).abs() < 1e-6);
    }

    #[test]
    fn words_split_on_wide_gaps() {
        // Three blobs: 5 px gap (inside a word at height 30) and 40 px gap (between words).
        let (w, h) = (200u32, 40u32);
        let mut px = vec![230u8; (w * h) as usize];
        for (x0, x1) in [(10u32, 40u32), (45, 80), (120, 170)] {
            for y in 5..35 {
                for x in x0..x1 {
                    px[(y * w + x) as usize] = 20;
                }
            }
        }
        let c = Crop { w, h, px };
        assert_eq!(word_spans(&c), vec![(7, 83), (117, 173)]);
    }

    #[test]
    fn logical_order() {
        assert_eq!(visual_to_logical("589,000 عاديإ"), "إيداع 589,000");
        assert_eq!(visual_to_logical("Microsoft 365 كارتشا"), "اشتراك Microsoft 365");
        assert_eq!(visual_to_logical("1,234.50"), "1,234.50");
    }
}
