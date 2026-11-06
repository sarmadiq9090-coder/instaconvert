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

/// The C++ runtime DLLs `onnxruntime.dll` imports (`packaging/msix/imports-allowed.json`), each
/// after the ones it needs. Not ours to ship: the package gets them from Microsoft's framework
/// package, a portable install from the Microsoft Visual C++ Redistributable.
pub const VC_RUNTIME_DLLS: [&str; 4] = ["vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll", "msvcp140_1.dll"];

/// Set by the parent for the sandboxed worker in a package: the framework package's folder, to
/// load [`VC_RUNTIME_DLLS`] from by full path. A process in its own AppContainer may not have
/// the package's dependency graph on its DLL search path.
pub const VC_RUNTIME_DIR_ENV: &str = "INSTACONVERT_VC_RUNTIME_DIR";

const ERROR_MOD_NOT_FOUND: u32 = 126;
const ERROR_PROC_NOT_FOUND: u32 = 127;

/// Why Windows would not load `onnxruntime.dll`, although the file is there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadFailure {
    /// The Microsoft Visual C++ Redistributable is missing or too old.
    VcRuntime {
        code: u32,
        missing: Vec<String>,
    },
    Other {
        code: u32,
    },
}

impl std::fmt::Display for LoadFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::VcRuntime { code, missing } if missing.is_empty() => write!(f, "the Microsoft Visual C++ Redistributable is too old (Windows error {code})"),
            Self::VcRuntime { code, missing } => {
                write!(f, "the Microsoft Visual C++ Redistributable is missing: {} (Windows error {code})", missing.join(", "))
            }
            Self::Other { code } => write!(f, "Windows error {code}"),
        }
    }
}

/// `LoadLibrary`'s error on a file that exists, and which of [`VC_RUNTIME_DLLS`] do not load by
/// themselves. 126 is a dependency not found: the runtime only if one of its DLLs is what is
/// gone (the other imports are Windows' own). 127 is an entry point not found in a DLL that did
/// load: an old runtime, since Windows' own DLLs carry what a supported Windows needs.
pub fn classify_load_failure(code: u32, missing: Vec<String>) -> LoadFailure {
    match code {
        ERROR_MOD_NOT_FOUND if !missing.is_empty() => LoadFailure::VcRuntime { code, missing },
        ERROR_PROC_NOT_FOUND => LoadFailure::VcRuntime { code, missing },
        _ => LoadFailure::Other { code },
    }
}

/// Whether this process found the C++ runtime missing when it tried to load ONNX Runtime: what
/// tells the user to install it, instead of to reinstall the app.
static VC_RUNTIME_MISSING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn vc_runtime_missing() -> bool {
    VC_RUNTIME_MISSING.load(std::sync::atomic::Ordering::Relaxed)
}

/// What became of [`VC_RUNTIME_DIR_ENV`]: "not asked", "ok" or what failed.
static VC_PRELOAD: OnceLock<String> = OnceLock::new();

pub fn vc_preload_state() -> &'static str {
    VC_PRELOAD.get().map_or("not tried", String::as_str)
}

/// Windows' own loader, for what ONNX Runtime needs. Everything else about the runtime goes
/// through `ort`.
#[cfg(windows)]
mod native {
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows_sys::Win32::Foundation::{GetLastError, HMODULE};
    use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW};

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    /// The module stays loaded on success. `flags` 0 searches as `ort`'s own load will.
    fn load(name: &std::ffi::OsStr, flags: u32) -> Result<HMODULE, u32> {
        let w = wide(name);
        // SAFETY: a NUL-terminated string, no file handle (the second argument must be null).
        let h = unsafe { LoadLibraryExW(w.as_ptr(), std::ptr::null_mut(), flags) };
        if h.is_null() { Err(unsafe { GetLastError() }) } else { Ok(h) }
    }

    /// Would Windows load the library at `path`? `Err` says why not, naming what of `needed` is gone.
    pub fn load_check(path: &Path, needed: &[&str]) -> Result<(), super::LoadFailure> {
        let code = match load(path.as_os_str(), 0) {
            Ok(_) => return Ok(()),
            Err(c) => c,
        };
        let missing = if code == super::ERROR_MOD_NOT_FOUND {
            needed.iter().filter(|n| load(n.as_ref(), 0).is_err()).map(|n| n.to_string()).collect()
        } else {
            Vec::new()
        };
        Err(super::classify_load_failure(code, missing))
    }

    /// Load `names` from `dir` by full path. Windows looks in the list of loaded modules before
    /// any folder, so the libraries that import them bind to these.
    pub fn preload(dir: &Path, names: &[&str]) -> Result<(), String> {
        for n in names {
            let p = dir.join(n);
            load(p.as_os_str(), LOAD_WITH_ALTERED_SEARCH_PATH).map_err(|c| format!("{}: Windows error {c}", p.display()))?;
        }
        Ok(())
    }

    /// The full path a loaded module really came from.
    pub fn module_path(name: &str) -> Option<String> {
        let w = wide(name.as_ref());
        // SAFETY: a NUL-terminated string; the buffer's length is passed with it.
        unsafe {
            let h = GetModuleHandleW(w.as_ptr());
            if h.is_null() {
                return None;
            }
            let mut buf = vec![0u16; 32 * 1024];
            let n = GetModuleFileNameW(h, buf.as_mut_ptr(), buf.len() as u32) as usize;
            (n > 0).then(|| String::from_utf16_lossy(&buf[..n]))
        }
    }
}

/// Each of [`VC_RUNTIME_DLLS`] with the full path it was really loaded from in this process, if
/// it is loaded. Ask after [`runtime`].
pub fn vc_runtime_paths() -> Vec<(String, Option<String>)> {
    #[cfg(windows)]
    return VC_RUNTIME_DLLS.iter().map(|n| (n.to_string(), native::module_path(n))).collect();
    #[cfg(not(windows))]
    Vec::new()
}

/// Before ONNX Runtime: the runtime DLLs from the folder the parent named, if it named one.
fn preload_vc_runtime() {
    let state = match std::env::var_os(VC_RUNTIME_DIR_ENV) {
        None => "not asked".to_string(),
        #[cfg(windows)]
        Some(d) => match native::preload(std::path::Path::new(&d), &VC_RUNTIME_DLLS) {
            Ok(()) => "ok".to_string(),
            Err(e) => e,
        },
        #[cfg(not(windows))]
        Some(_) => "not on this OS".to_string(),
    };
    let _ = VC_PRELOAD.set(state);
}

/// Load the runtime once. `Err` (cached) when no library is found or it fails to load;
/// engines then report `available() == false` and the pipeline flags instead of guessing.
pub fn runtime() -> Result<&'static ort::environment::Environment, String> {
    ENV.get_or_init(|| {
        let Some(p) = runtime_candidates().into_iter().find(|p| p.is_file()) else {
            return Err("ONNX Runtime library not found".into());
        };
        preload_vc_runtime();
        // `ort` keeps only a sentence of LoadLibrary's error: ask Windows first, the same way.
        #[cfg(windows)]
        if let Err(e) = native::load_check(&p, &VC_RUNTIME_DLLS) {
            VC_RUNTIME_MISSING.store(matches!(e, LoadFailure::VcRuntime { .. }), std::sync::atomic::Ordering::Relaxed);
            return Err(format!("{}: {e}", p.display()));
        }
        let b = ort::init_from(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        // Microsoft's ONNX Runtime builds send usage telemetry (ETW) unless told not to.
        // The app is offline: nothing about the user's models or runs leaves the machine.
        b.with_name("instaconvert").with_telemetry(false).build().map_err(|e| e.to_string())
    })
    .as_ref()
    .map_err(Clone::clone)
}

/// Whether this process has loaded ONNX Runtime (or tried to).
pub fn runtime_loaded() -> bool {
    ENV.get().is_some()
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

    /// The model passes its hash check and a runtime library is there. Loads and opens nothing.
    pub fn installed(&self) -> bool {
        models::present(self.model).is_some() && runtime_candidates().iter().any(|p| p.is_file())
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

/// The rows of `w` that hold ink, with up to 3 px of original pixels above and below, as in a table
/// cell's crop: the Arabic-Indic readers are made for those. (PP-OCR is not: it reads a number
/// worse without the line's height around it.)
pub fn tight_rows(w: &Crop) -> Crop {
    let thr = otsu(&w.px);
    let rows: Vec<u32> = (0..w.h).filter(|&y| (0..w.w).any(|x| w.get(x, y) <= thr)).collect();
    let (Some(&a), Some(&b)) = (rows.first(), rows.last()) else { return w.clone() };
    let (y0, y1) = (a.saturating_sub(3), (b + 4).min(w.h));
    Crop { w: w.w, h: y1 - y0, px: w.px[(y0 * w.w) as usize..(y1 * w.w) as usize].to_vec() }
}

/// Columns with ink, counting faint ink (a blurred ٠ or point stays above Otsu's threshold) in
/// blobs of some pixels (paper noise at that threshold is finer), and the rows of Otsu's ink.
fn ink_columns(c: &Crop) -> Vec<bool> {
    let thr = otsu(&c.px);
    let faint = thr.saturating_add((255 - thr) / 3);
    let (w, h) = (c.w as usize, c.h as usize);
    let mut seen = vec![false; w * h];
    let mut cols = vec![false; w];
    let mut stack: Vec<usize> = Vec::new();
    let mut blob: Vec<usize> = Vec::new();
    for start in 0..w * h {
        if seen[start] || c.px[start] > faint {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        blob.clear();
        while let Some(p) = stack.pop() {
            blob.push(p % w);
            let (x, y) = (p % w, p / w);
            for ny in y.saturating_sub(1)..(y + 2).min(h) {
                for nx in x.saturating_sub(1)..(x + 2).min(w) {
                    let q = ny * w + nx;
                    if !seen[q] && c.px[q] <= faint {
                        seen[q] = true;
                        stack.push(q);
                    }
                }
            }
        }
        if blob.len() >= 6 {
            for &x in &blob {
                cols[x] = true;
            }
        }
    }
    cols
}

/// Spans of ink columns separated by gaps wider than `min_gap`, each with up to 3 px of original
/// pixels on both sides (never white padding).
fn spans_by_gap(c: &Crop, min_gap: u32) -> Vec<(u32, u32)> {
    let ink_col = ink_columns(c);
    let mut spans: Vec<(u32, u32)> = Vec::new();
    let (mut start, mut last_ink): (Option<u32>, u32) = (None, 0);
    for x in 0..c.w {
        if ink_col[x as usize] {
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

/// Word spans (x0, x1 exclusive) of a one-line crop, left → right: ink columns separated by
/// gaps wider than a quarter of the ink height. A dot-sized span next to digits is part of the
/// number: ٠ and ٫ are small and leave a wide gap on both sides.
pub fn word_spans(c: &Crop) -> Vec<(u32, u32)> {
    let ink_h = ink_height(c);
    if ink_h == 0 {
        return vec![];
    }
    let tiny = |s: (u32, u32)| s.1 - s.0 <= ink_h / 3 + 6;
    let shaped = |s: (u32, u32)| digit_shaped(c, s.0, s.1) || indic_shaped(c, s.0, s.1);
    let mut out: Vec<(u32, u32)> = Vec::new();
    let mut ends_small = false;
    for s in spans_by_gap(c, (ink_h / 4).max(4)) {
        let joins = out.last().is_some_and(|p| s.0 <= p.1 + ink_h * 7 / 10 && ((tiny(s) && shaped(*p)) || ((ends_small || tiny(*p)) && shaped(s))));
        match out.last_mut() {
            Some(p) if joins => p.1 = s.1,
            _ => out.push(s),
        }
        ends_small = tiny(s);
    }
    out
}

/// Spans cut at gaps too narrow to end a word for sure: in some fonts a number stands that close
/// to the Arabic around it.
pub fn fine_spans(c: &Crop) -> Vec<(u32, u32)> {
    spans_by_gap(c, (ink_height(c) / 7).max(3))
}

/// Connected ink components (8-neighbour) of `x0..x1` at threshold `thr`, as boxes
/// (x, y, w, h) relative to the crop, specks of under 4 pixels left out.
fn ink_boxes(c: &Crop, x0: u32, x1: u32, thr: u8) -> Vec<[u32; 4]> {
    let w = (x1 - x0) as usize;
    let h = c.h as usize;
    let at = |x: usize, y: usize| c.get(x0 + x as u32, y as u32) <= thr;
    let mut seen = vec![false; w * h];
    let mut out = Vec::new();
    let mut stack: Vec<(usize, usize)> = Vec::new();
    for sy in 0..h {
        for sx in 0..w {
            if seen[sy * w + sx] || !at(sx, sy) {
                continue;
            }
            seen[sy * w + sx] = true;
            stack.push((sx, sy));
            let (mut bx0, mut bx1, mut by0, mut by1, mut n) = (sx, sx, sy, sy, 0u32);
            while let Some((x, y)) = stack.pop() {
                n += 1;
                (bx0, bx1, by0, by1) = (bx0.min(x), bx1.max(x), by0.min(y), by1.max(y));
                for ny in y.saturating_sub(1)..(y + 2).min(h) {
                    for nx in x.saturating_sub(1)..(x + 2).min(w) {
                        if !seen[ny * w + nx] && at(nx, ny) {
                            seen[ny * w + nx] = true;
                            stack.push((nx, ny));
                        }
                    }
                }
            }
            if n >= 4 {
                out.push([x0 + bx0 as u32, by0 as u32, (bx1 - bx0 + 1) as u32, (by1 - by0 + 1) as u32]);
            }
        }
    }
    out
}

/// Height of the ink of a one-line crop.
pub fn ink_height(c: &Crop) -> u32 {
    let thr = otsu(&c.px);
    let rows: Vec<u32> = (0..c.h).filter(|&y| (0..c.w).any(|x| c.get(x, y) <= thr)).collect();
    rows.last().map_or(0, |b| b + 1) - rows.first().copied().unwrap_or(0)
}

/// Boxes of a span with the height of its tallest, unless it is too small beside its line to be
/// a number (a dot or a dash alone).
fn number_boxes(c: &Crop, x0: u32, x1: u32) -> Option<(Vec<[u32; 4]>, u32)> {
    let boxes = ink_boxes(c, x0, x1, otsu(&c.px));
    let tall = boxes.iter().map(|b| b[3]).max()?;
    (tall * 3 >= ink_height(c)).then_some((boxes, tall))
}

/// Does the ink of the word span `x0..x1` have the shape of a number in Western digits? Digits
/// stand apart, one height, on one baseline, with nothing floating above them and only a comma
/// or a point below their middle; Arabic words join their letters, vary in height and carry
/// dots. Meant to miss few numbers, so it also accepts Latin capitals and some short Arabic
/// words: what it says is a reason to look closer, never a reading.
pub fn digit_shaped(c: &Crop, x0: u32, x1: u32) -> bool {
    let Some((boxes, tall)) = number_boxes(c, x0, x1) else { return false };
    let big: Vec<&[u32; 4]> = boxes.iter().filter(|b| b[3] * 10 >= tall * 6).collect();
    let top = big.iter().map(|b| b[1]).min().unwrap_or(0);
    let bottom = big.iter().map(|b| b[1] + b[3]).max().unwrap_or(0);
    let middle = (top + bottom) / 2;
    let slack = (tall / 5).max(2);
    // Touching digits (a blurred scan) make one wide box, but Arabic words are wider still.
    let glyph_like = big.iter().all(|b| b[2] * 2 <= b[3] * 5 && b[1] <= top + slack && b[1] + b[3] + slack >= bottom);
    // Small marks above the middle are dots or hamza; a comma or a point sits at the bottom.
    let no_marks = boxes.iter().filter(|b| b[3] * 10 < tall * 6).all(|b| b[1] + b[3] / 2 > middle);
    let no_tail = boxes.iter().all(|b| b[1] + b[3] <= bottom + tall / 3);
    glyph_like && no_marks && no_tail
}

/// Marks too small to be letters (dots, hamza), faint ones included, as boxes in the crop.
pub fn small_marks(c: &Crop) -> Vec<[u32; 4]> {
    let thr = otsu(&c.px);
    let limit = (ink_height(c) / 3).max(4);
    ink_boxes(c, 0, c.w, thr.saturating_add((255 - thr) / 3)).into_iter().filter(|b| b[2] <= limit && b[3] <= limit).collect()
}

/// How many separate pieces of ink `x0..x1` holds.
pub fn ink_count(c: &Crop, x0: u32, x1: u32) -> usize {
    ink_boxes(c, x0, x1, otsu(&c.px)).len()
}

/// The same for Arabic-Indic digits: ٠ is a dot and ٬ can sit high, so marks prove nothing and
/// only joined letters speak against it.
pub fn indic_shaped(c: &Crop, x0: u32, x1: u32) -> bool {
    let Some((boxes, tall)) = number_boxes(c, x0, x1) else { return false };
    boxes.iter().all(|b| b[2] * 2 <= tall * 3)
}

/// Close enough to read as one piece? A narrow glyph ("1") stands apart in some fonts, as far as
/// a word gap, and cuts a number in two; read together, the model itself sees any real gap.
pub fn read_together(a: (u32, u32), b: (u32, u32), ink_h: u32) -> bool {
    b.0 <= a.1 + (ink_h / 4).max(4) * 3 / 2 + 6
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
    /// Those likely dropped characters: (frame, probability).
    pub drops: Vec<(usize, f32)>,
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
    let mut drops: Vec<(usize, f32)> = Vec::new();
    for (fi, cls, p) in near {
        let before = chars.iter().rposition(|d| d.frame < fi).map(|i| classes[i]);
        let after = chars.iter().position(|d| d.frame > fi).map(|i| classes[i]);
        if Some(cls) != before && Some(cls) != after {
            drops.push((fi, p));
        }
    }
    let drop_risk = drops.iter().map(|d| d.1).fold(0.0f32, f32::max);
    let p_chars = chars.iter().map(|c| c.p).fold(1.0f32, f32::min);
    let p_min = if chars.is_empty() { 0.0 } else { p_chars.min(1.0 - drop_risk) };
    Decoded { chars, p_min, drops }
}

fn is_rtl(c: char) -> bool {
    matches!(c, '\u{0590}'..='\u{08FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFF}')
        && !matches!(c, '\u{0660}'..='\u{0669}' | '\u{06F0}'..='\u{06F9}' | '\u{066B}' | '\u{066C}')
}

/// Any digit a reader can print.
pub fn is_digit(c: char) -> bool {
    c.is_ascii_digit() || matches!(c, '\u{0660}'..='\u{0669}' | '\u{06F0}'..='\u{06F9}')
}

/// The numbers in a text, in order, in Western form: digit runs joined by one separator
/// ("١٢٬٥٠٠" → "12,500", "INV-117" → "117", "12/03/2025." → "12/03/2025").
pub fn number_tokens(s: &str) -> Vec<String> {
    let c: Vec<char> = s.chars().collect();
    let sep = |x: char| matches!(x, ',' | '.' | '/' | '-' | '\u{066B}' | '\u{066C}');
    let mut out = Vec::new();
    let mut i = 0;
    while i < c.len() {
        if !is_digit(c[i]) {
            i += 1;
            continue;
        }
        let mut t = String::new();
        while i < c.len() && (is_digit(c[i]) || (sep(c[i]) && c.get(i + 1).is_some_and(|n| is_digit(*n)))) {
            t.push(match c[i] {
                '\u{0660}'..='\u{0669}' => char::from_u32('0' as u32 + c[i] as u32 - 0x0660).unwrap_or(c[i]),
                '\u{06F0}'..='\u{06F9}' => char::from_u32('0' as u32 + c[i] as u32 - 0x06F0).unwrap_or(c[i]),
                '\u{066C}' => ',',
                '\u{066B}' => '.',
                x => x,
            });
            i += 1;
        }
        out.push(t);
    }
    out
}

/// A visual word that holds Arabic letters → logical order. The letters are reversed; digits
/// and Latin inside the word keep their left-to-right order ("ق/4567" → "4567/ق").
fn word_to_logical(w: &str) -> String {
    let c: Vec<char> = w.chars().rev().collect();
    let ltr = |x: char| is_digit(x) || x.is_ascii_alphabetic();
    let mut out = Vec::with_capacity(c.len());
    let mut i = 0;
    while i < c.len() {
        if !ltr(c[i]) {
            out.push(c[i]);
            i += 1;
            continue;
        }
        // One separator between digits belongs to the number ("5,21" here is printed 12,5).
        let mut j = i + 1;
        while j < c.len() && (ltr(c[j]) || (matches!(c[j], ',' | '.' | '/' | '-' | '\u{066B}' | '\u{066C}') && c.get(j + 1).is_some_and(|n| ltr(*n)))) {
            j += 1;
        }
        out.extend(c[i..j].iter().rev());
        i = j;
    }
    out.into_iter().collect()
}

/// Visual (left-to-right) recogniser output → logical order. Words split on spaces; in a word
/// with Arabic letters the letters are reversed; in a line with any Arabic letter the word
/// order is reversed too (same rule as the text layer). Runs of non-Arabic words keep their
/// order ("Microsoft 365"), except numbers alone side by side: a right-to-left paragraph prints
/// those in reverse. (Printed as a left-to-right block they would read reversed here: the line
/// guard in `pipeline::blocks` flags such lines, because the page alone cannot settle it.)
pub fn visual_to_logical(visual: &str) -> String {
    let words: Vec<(bool, String)> = visual
        .split(' ')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let r = w.chars().any(is_rtl);
            (r, if r { word_to_logical(w) } else { w.to_string() })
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
            if !ws[i..j].iter().all(|w| w.1.chars().all(|c| is_digit(c) || matches!(c, ',' | '.' | '/' | '-' | '\u{066B}' | '\u{066C}'))) {
                ws[i..j].reverse();
            }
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

    /// No environment is built with ONNX Runtime's default telemetry. `ort` has no getter for
    /// it, so the source is checked: every place that starts the runtime turns telemetry off.
    #[test]
    fn every_runtime_start_turns_telemetry_off() {
        let src = include_str!("lib.rs");
        let code = &src[..src.find("#[cfg(test)]\nmod tests").unwrap()];
        let starts = code.matches(concat!("ort::", "init")).count();
        assert!(starts >= 1, "the runtime start moved: update this test");
        assert_eq!(code.matches(concat!(".with_telemetry", "(false)")).count(), starts);
        assert!(!code.contains(concat!(".with_telemetry", "(true)")));
    }

    #[test]
    fn a_missing_dependency_is_the_runtime_only_if_a_runtime_dll_is_gone() {
        let missing = || vec!["vcruntime140_1.dll".to_string()];
        let f = classify_load_failure(126, missing());
        assert_eq!(f, LoadFailure::VcRuntime { code: 126, missing: missing() });
        assert!(f.to_string().contains("Microsoft Visual C++ Redistributable") && f.to_string().contains("vcruntime140_1.dll"), "{f}");
        // Dependency not found, but the runtime loads: something else is gone.
        assert_eq!(classify_load_failure(126, vec![]), LoadFailure::Other { code: 126 });
        // An entry point not found: a runtime too old for this ONNX Runtime.
        assert!(classify_load_failure(127, vec![]).to_string().contains("too old"));
        // Denied, or not a Windows library for this CPU: a reinstall, not the Redistributable.
        assert_eq!(classify_load_failure(5, missing()), LoadFailure::Other { code: 5 });
        assert_eq!(classify_load_failure(193, vec![]), LoadFailure::Other { code: 193 });
    }

    /// The real shape on a real Windows: a copy of `onnxruntime.dll` whose import of the C++
    /// runtime names a DLL no PC has. LoadLibrary says 126, as on a PC without the runtime.
    #[cfg(windows)]
    #[test]
    fn windows_reports_a_missing_runtime_dll_as_error_126() {
        let Some(ort) = runtime_candidates().into_iter().find(|p| p.is_file()) else {
            eprintln!("skipped: no onnxruntime.dll on this PC");
            return;
        };
        let mut pe = std::fs::read(&ort).unwrap();
        let (from, to): (&[u8], &[u8]) = (b"MSVCP140_1.dll\0", b"NOSUCHP140.dll\0");
        let at = pe.windows(from.len()).position(|w| w.eq_ignore_ascii_case(from)).expect("onnxruntime.dll imports MSVCP140_1");
        pe[at..at + to.len()].copy_from_slice(to);
        let dir = std::env::temp_dir().join(format!("ic-vc-missing-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let copy = dir.join("onnxruntime-no-vc.dll");
        std::fs::write(&copy, pe).unwrap();
        let r = native::load_check(&copy, &["NOSUCHP140.dll"]);
        assert_eq!(r, Err(LoadFailure::VcRuntime { code: 126, missing: vec!["NOSUCHP140.dll".into()] }));
        let _ = std::fs::remove_dir_all(&dir);
    }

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

    #[test]
    fn numbers_in_a_text() {
        assert_eq!(number_tokens("نرفق فاتورة بمبلغ ١٢٥٬٠٠٠٫٥٠ دينار"), vec!["125,000.50"]);
        assert_eq!(number_tokens("INV-117 on 12/03/2025."), vec!["117", "12/03/2025"]);
        assert_eq!(number_tokens("1452/ق/7"), vec!["1452", "7"]);
        assert!(number_tokens("بلا أرقام").is_empty());
    }

    /// Draw boxes (x, y, w, h) as ink on a white line.
    fn line_of(w: u32, h: u32, boxes: &[[u32; 4]]) -> Crop {
        let mut px = vec![230u8; (w * h) as usize];
        for b in boxes {
            for y in b[1]..b[1] + b[3] {
                for x in b[0]..b[0] + b[2] {
                    px[(y * w + x) as usize] = 20;
                }
            }
        }
        Crop { w, h, px }
    }

    #[test]
    fn tight_rows_keep_only_the_ink() {
        let c = line_of(50, 40, &[[5, 15, 10, 10]]);
        let t = tight_rows(&c);
        assert_eq!((t.w, t.h), (50, 16));
    }

    #[test]
    fn marks_are_the_small_pieces() {
        let c = line_of(200, 40, &[[10, 5, 60, 30], [100, 5, 6, 6]]);
        assert_eq!(small_marks(&c), vec![[100, 5, 6, 6]]);
    }

    #[test]
    fn number_shape() {
        // "12,5": three glyphs of one height on one baseline, a low comma.
        let number = line_of(200, 50, &[[10, 10, 16, 30], [32, 10, 16, 30], [54, 34, 5, 8], [66, 10, 16, 30]]);
        assert!(digit_shaped(&number, 5, 90));
        // A long joined word with a dot above: not a number.
        let word = line_of(200, 50, &[[10, 20, 120, 20], [60, 5, 6, 6]]);
        assert!(!digit_shaped(&word, 5, 135));
        assert!(!indic_shaped(&word, 5, 135));
        // A short word with a dot above is not Western digits, but Arabic-Indic ones may sit so.
        let dotted = line_of(200, 50, &[[10, 15, 16, 30], [32, 15, 16, 30], [28, 2, 6, 6]]);
        assert!(!digit_shaped(&dotted, 5, 60));
        assert!(indic_shaped(&dotted, 5, 60));
        // A dash alone, next to tall ink elsewhere on the line.
        let dash = line_of(200, 50, &[[10, 25, 14, 3], [100, 5, 16, 40]]);
        assert!(!digit_shaped(&dash, 5, 40));
    }

    #[test]
    fn neighbours_read_together() {
        assert!(read_together((10, 25), (30, 130), 40));
        assert!(!read_together((10, 25), (200, 300), 40));
    }

    #[test]
    fn digits_inside_arabic_words_keep_their_order() {
        assert_eq!(visual_to_logical("ق/4567 ددعلا"), "العدد 4567/ق");
        assert_eq!(visual_to_logical("7/ق/1452"), "1452/ق/7");
        assert_eq!(visual_to_logical("٢٠٢٥/٠٣/١٢خيراتلا"), "التاريخ٢٠٢٥/٠٣/١٢");
        assert_eq!(visual_to_logical("رانيد 125,000 غلبمب"), "بمبلغ 125,000 دينار");
    }

    #[test]
    fn numbers_side_by_side_print_in_reverse() {
        // A phone number in a right-to-left paragraph: bidi prints its groups last to first.
        assert_eq!(visual_to_logical("يمسرلا 4567 123 0770 فتاهلا"), "الهاتف 0770 123 4567 الرسمي");
        assert_eq!(visual_to_logical("Dell Latitude زاهج"), "جهاز Dell Latitude");
    }
}
