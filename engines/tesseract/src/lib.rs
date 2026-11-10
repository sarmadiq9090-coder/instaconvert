//! Tesseract 5 (LSTM only, Apache-2.0) as an independent reader for high accuracy (D-053: a free
//! local multi-reader ensemble). It reads the same cell crops as the PP-OCR and Arabic-Indic
//! readers and answers through the same `model::Engine` trait and `model::Read` shape.
//!
//! **Route** (spike, 2026-11-10): the C API (`capi.h`) loaded at run time from a pinned library,
//! in the sandboxed worker, with the traineddata handed over from memory (`TessBaseAPIInit5`)
//! after its sha256 is checked on those very bytes. No build-time native dependency: the
//! default build and CI need no headers, C++ toolchain or vcpkg, and no cargo feature. A
//! `tesseract.exe` child process is not possible: the worker's AppContainer and job forbid
//! child processes (`platform::sandbox`, `--selftest`).
//!
//! **Output** (same as the other readers):
//! - `raw` in logical order, as typed (the text layer's order, and PP-OCR's after
//!   `ocr_common::bidi`): Tesseract already orders an Arabic line logically. Its bidi control
//!   marks (LRM/RLM/ALM, embeddings, isolates) are removed: no other reader emits them.
//! - Digits stay in the script the model printed: nothing maps Arabic-Indic to Western or back.
//! - **Rule: Tesseract is never used for Arabic-Indic numbers.** tessdata_best 4.1.0 `ara` (the
//!   pinned file; checked with `combine_tessdata -u`) prints ٠ and ١ only, no ٢-٩, and reads
//!   ١٢٣ as Western-looking guesses ("17"); tessdata_fast is the same. The engine refuses an
//!   Arabic-Indic number job for any model whose LSTM unicharset lacks ٠-٩
//!   ([`tessdata::has_indic_digits`]); only a future model of ours that has them would be asked.
//! - `p_min` = the lowest per-symbol confidence / 100. Tesseract's confidences are not the
//!   PP-OCR softmax: they rank, they are not calibrated against `agreement::TAU`.
//! - `alts`: single substitutions by each symbol's runner-up (LSTM choice mode), as PP-OCR's.
//!
//! **Wiring** (not in this crate): the model has no slot for a third reader yet. Once it has
//! one (e.g. `Slot::NumC`), register with
//! `#[distributed_slice(ENGINES)] static NUM_C: &dyn Engine = &TessEngine::numbers("tesseract-num", Slot::NumC);`
//! and drop `registers = false` from Cargo.toml.

pub mod capi;
pub mod tessdata;

use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use model::{Digits, Engine, Hints, PageInput, Placement, Read, ReadSink, Role, Slot};
use ocr_common::{Crop, crop};
use sha2::{Digest, Sha256};

/// Alternatives kept per read (as PP-OCR).
pub const K_ALTS: usize = 4;
/// Deadline per crop, cooperative (`TessMonitor`): Tesseract checks it between passes and words,
/// so it cannot interrupt one LSTM word pass; that pass is bounded by [`MAX_W`], and the parent
/// kills a worker that hangs anyway.
pub const DEADLINE_MS: c_int = 3000;
/// Background added around a crop: Tesseract's line finder wants a margin, the pipeline's crops
/// are tight to the ink. Coloured like the crop's own background, never pure white.
pub const PAD: u32 = 10;
/// Crops lower than this are scaled up to it (Tesseract reads badly below ~20 px of text).
pub const MIN_H: u32 = 32;
/// Widest image passed in (very long details cells are squeezed beyond this).
pub const MAX_W: u32 = 4000;

/// What a crop is read for: which characters may be printed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Usage {
    /// Digits and separators (amounts, serials).
    Number,
    /// Digits, separators and Latin letters ("02 Sep 2024").
    Date,
    /// Any text (details).
    Text,
}

// With a whitelist, the LSTM prints a space only when ' ' is in it: dates ("02 Sep 2024") and
// numbers grouped by spaces ("1 250.00") keep their spaces, as PP-OCR's number mask does.
const WESTERN: &str = "0123456789,./-() ";
const INDIC: &str = "٠١٢٣٤٥٦٧٨٩٬٫,./-() ";
const LATIN: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// Tesseract's whitelist for a usage and digit script ("" = every character of the model).
pub fn whitelist(usage: Usage, digits: Digits) -> String {
    let base = match digits {
        Digits::Western => WESTERN,
        Digits::Indic => INDIC,
    };
    match usage {
        Usage::Number => base.into(),
        Usage::Date => format!("{base}{LATIN}"),
        Usage::Text => String::new(),
    }
}

/// Where a reader's traineddata comes from.
enum Source {
    /// A model manifest entry: read, and its sha256 checked on the bytes handed to Tesseract.
    Pinned(&'static str),
    /// Bytes from the caller (tests and the bench only; not checked).
    Bytes(Arc<Vec<u8>>),
}

/// One traineddata (one language) with a pool of initialised Tesseract instances. A
/// `TessBaseAPI` is not thread-safe: each concurrent caller takes its own.
pub struct Reader {
    pub tag: &'static str,
    lang: &'static str,
    source: Source,
    /// The bytes and their sha256.
    data: OnceLock<Result<(Arc<Vec<u8>>, String), String>>,
    indic: OnceLock<bool>,
    idle: Mutex<(Vec<Tess>, usize)>,
    free: Condvar,
}

/// Instances per reader. Each holds its weights (tessdata_best eng: about 15 MB on disk) and
/// working memory, and the worker's job has a memory limit.
fn max_instances() -> usize {
    std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 4)
}

impl Reader {
    pub const fn pinned(model: &'static str, lang: &'static str, tag: &'static str) -> Self {
        Self::with_source(Source::Pinned(model), lang, tag)
    }

    /// A reader on traineddata bytes the caller already has (tests and the bench).
    pub fn from_bytes(bytes: Vec<u8>, lang: &'static str, tag: &'static str) -> Self {
        Self::with_source(Source::Bytes(Arc::new(bytes)), lang, tag)
    }

    const fn with_source(source: Source, lang: &'static str, tag: &'static str) -> Self {
        Self { tag, lang, source, data: OnceLock::new(), indic: OnceLock::new(), idle: Mutex::new((Vec::new(), 0)), free: Condvar::new() }
    }

    /// The traineddata bytes and their sha256 (pinned: present, and the hash of these bytes matches).
    fn data(&self) -> Result<(Arc<Vec<u8>>, String), String> {
        self.data
            .get_or_init(|| match &self.source {
                Source::Bytes(b) => Ok((b.clone(), sha256_hex(b))),
                Source::Pinned(name) => {
                    let spec = models::spec(name).ok_or_else(|| format!("{name}: not in the model manifest"))?;
                    let p = models::present(name).ok_or_else(|| format!("model {name} missing or wrong sha256"))?;
                    let b = std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?;
                    let got = sha256_hex(&b);
                    if got != spec.file_sha256() {
                        return Err(format!("{}: sha256 changed after the check", p.display()));
                    }
                    Ok((Arc::new(b), got))
                }
            })
            .clone()
    }

    /// The library loads and the traineddata is here (and pinned).
    pub fn available(&self) -> bool {
        capi::api().is_ok() && self.data().is_ok()
    }

    /// Its files are here. Loads nothing (the parent process may ask, `/info`); a pinned file
    /// is hash-checked, as `models::present` does.
    pub fn installed(&self) -> bool {
        let data = match &self.source {
            Source::Pinned(name) => models::present(name).is_some(),
            Source::Bytes(_) => true,
        };
        data && capi::candidates().iter().any(|p| p.is_file())
    }

    /// The model can print every Arabic-Indic digit.
    pub fn reads_indic(&self) -> bool {
        *self.indic.get_or_init(|| self.data().is_ok_and(|d| tessdata::has_indic_digits(&d.0)))
    }

    fn open(&self) -> Result<Tess, String> {
        let a = capi::api()?;
        let (data, sha) = self.data()?;
        claim_lang(self.lang, &sha)?;
        let len = c_int::try_from(data.len()).map_err(|_| "traineddata too large")?;
        // Choice mode 2: each symbol's alternatives (for `alts`). The LSTM's dictionaries stay as
        // trained (Tesseract 5.3 loads them from in-memory data whatever `load_*_dawg` says); with
        // a digits whitelist they cannot add a word.
        let vars: Vec<(&str, &str)> = vec![("lstm_choice_mode", "2")];
        let names: Vec<_> = vars.iter().map(|v| capi::cstr(v.0)).collect();
        let values: Vec<_> = vars.iter().map(|v| capi::cstr(v.1)).collect();
        let mut np: Vec<*mut c_char> = names.iter().map(|c| c.as_ptr().cast_mut()).collect();
        let mut vp: Vec<*mut c_char> = values.iter().map(|c| c.as_ptr().cast_mut()).collect();
        let lang = capi::cstr(self.lang);
        // SAFETY: capi.h contract; every pointer outlives the call, Tesseract copies the data and
        // reads (never writes) the variable strings.
        unsafe {
            let h = (a.create)();
            if h.is_null() {
                return Err("TessBaseAPICreate failed".into());
            }
            let rc = (a.init5)(
                h,
                data.as_ptr().cast(),
                len,
                lang.as_ptr(),
                capi::OEM_LSTM_ONLY,
                std::ptr::null_mut(),
                0,
                np.as_mut_ptr(),
                vp.as_mut_ptr(),
                np.len(),
                0,
            );
            if rc != 0 {
                (a.delete)(h);
                return Err(format!("{}: Tesseract init failed ({rc})", self.tag));
            }
            (a.set_page_seg_mode)(h, capi::PSM_SINGLE_LINE);
            Ok(Tess { api: h })
        }
    }

    /// Run `f` with an instance from the pool (a new one when all are busy, up to the cap).
    fn with<R>(&self, f: impl FnOnce(&capi::CApi, &Tess) -> Result<R, String>) -> Result<R, String> {
        let a = capi::api()?;
        let mut g = self.idle.lock().map_err(|e| e.to_string())?;
        let idle = loop {
            if let Some(t) = g.0.pop() {
                break Some(t);
            }
            if g.1 < max_instances() {
                g.1 += 1;
                break None;
            }
            g = self.free.wait(g).map_err(|e| e.to_string())?;
        };
        drop(g);
        let t = match idle {
            Some(t) => t,
            None => match self.open() {
                Ok(t) => t,
                Err(e) => {
                    if let Ok(mut g) = self.idle.lock() {
                        g.1 -= 1;
                    }
                    self.free.notify_one();
                    return Err(e);
                }
            },
        };
        let r = f(a, &t);
        if let Ok(mut g) = self.idle.lock() {
            g.0.push(t);
        }
        self.free.notify_one();
        r
    }

    /// Recognise one crop: its symbols with confidences and runner-ups.
    pub fn recognise(&self, c: &Crop, usage: Usage, digits: Digits, dpi: u32) -> Result<Vec<Sym>, String> {
        let (px, w, h, scale) = prepare(c);
        let dpi = (dpi as f32 * scale).round() as u32;
        let wl = capi::cstr(&whitelist(usage, digits));
        let key = capi::cstr("tessedit_char_whitelist");
        self.with(|a, t| {
            // SAFETY: capi.h contract; `px` lives until `clear`, which drops Tesseract's view of it.
            unsafe {
                (a.set_variable)(t.api, key.as_ptr(), wl.as_ptr());
                (a.set_image)(t.api, px.as_ptr(), w as c_int, h as c_int, 1, w as c_int);
                (a.set_source_resolution)(t.api, dpi.clamp(70, 1200) as c_int);
                let mon = (a.monitor_create)();
                if !mon.is_null() {
                    (a.monitor_set_deadline_msecs)(mon, DEADLINE_MS);
                }
                let rc = (a.recognize)(t.api, mon);
                if !mon.is_null() {
                    (a.monitor_delete)(mon);
                }
                let out = if rc == 0 { Ok(symbols(a, (a.get_iterator)(t.api))) } else { Err(format!("{}: recognition failed or timed out", self.tag)) };
                (a.clear)(t.api);
                out
            }
        })
    }

    /// [`recognise`](Self::recognise) as a `Read`; an empty read when it fails.
    pub fn read(&self, c: Option<&Crop>, usage: Usage, digits: Digits, dpi: u32) -> Read {
        match c.map(|c| self.recognise(c, usage, digits, dpi)) {
            Some(Ok(s)) => to_read(self.tag, &s),
            _ => empty(self.tag),
        }
    }
}

fn sha256_hex(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

/// Languages initialised in this process, with the sha256 of their traineddata.
static LANGS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// Tesseract caches a language's dictionaries by its name for the whole process (`ObjectCache`,
/// ids such as "englstm-word-dawg"): a second traineddata under the same name would silently get
/// the first one's. So one name serves one file per process; a different file is refused.
pub fn claim_lang(lang: &str, sha256: &str) -> Result<(), String> {
    let mut v = LANGS.lock().map_err(|e| e.to_string())?;
    match v.iter().find(|(l, _)| l == lang) {
        Some((_, s)) if s == sha256 => Ok(()),
        Some((_, s)) => Err(format!("Tesseract language {lang:?} is already in use with another traineddata ({s})")),
        None => {
            v.push((lang.into(), sha256.into()));
            Ok(())
        }
    }
}

/// An initialised `TessBaseAPI`.
struct Tess {
    api: *mut c_void,
}

// SAFETY: one instance is only ever used by one thread at a time (the pool hands it out).
unsafe impl Send for Tess {}

impl Drop for Tess {
    fn drop(&mut self) {
        if let Ok(a) = capi::api() {
            // SAFETY: created by TessBaseAPICreate, not used after this.
            unsafe {
                (a.end)(self.api);
                (a.delete)(self.api);
            }
        }
    }
}

/// One recognised symbol (a character, or a grapheme cluster such as a letter with its mark).
#[derive(Debug, Clone, PartialEq)]
pub struct Sym {
    pub text: String,
    /// Confidence 0..=1 (Tesseract's 0..100 / 100).
    pub p: f32,
    /// The best other choice and its confidence.
    pub alt: Option<(String, f32)>,
    /// First symbol of a word (a space goes before it, except at the start).
    pub word_start: bool,
}

/// Walk a result iterator symbol by symbol, then delete it.
///
/// # Safety
/// `it` is null or a fresh iterator from `TessBaseAPIGetIterator` on a recognised image.
unsafe fn symbols(a: &capi::CApi, it: *mut c_void) -> Vec<Sym> {
    let mut out = Vec::new();
    if it.is_null() {
        return out;
    }
    let text = |p: *mut c_char| -> Option<String> {
        if p.is_null() {
            return None;
        }
        // SAFETY: a NUL-terminated string owned by us until TessDeleteText.
        let s = unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned();
        unsafe { (a.delete_text)(p) };
        Some(s)
    };
    // SAFETY: (all calls below) capi.h contract on a live iterator.
    unsafe {
        let page = (a.ri_page_iterator)(it);
        while let Some(t) = text((a.ri_text)(it, capi::RIL_SYMBOL)) {
            let p = ((a.ri_confidence)(it, capi::RIL_SYMBOL) / 100.0).clamp(0.0, 1.0);
            let word_start = (a.pi_is_at_beginning_of)(page, capi::RIL_WORD) != 0;
            let mut alt: Option<(String, f32)> = None;
            let ci = (a.ri_choices)(it);
            if !ci.is_null() {
                loop {
                    let s = (a.ci_text)(ci);
                    if !s.is_null() {
                        let s = CStr::from_ptr(s).to_string_lossy().into_owned();
                        let q = ((a.ci_confidence)(ci) / 100.0).clamp(0.0, 1.0);
                        if s != t && alt.as_ref().is_none_or(|x| q > x.1) {
                            alt = Some((s, q));
                        }
                    }
                    if (a.ci_next)(ci) == 0 {
                        break;
                    }
                }
                (a.ci_delete)(ci);
            }
            out.push(Sym { text: t, p, alt, word_start });
            if (a.ri_next)(it, capi::RIL_SYMBOL) == 0 {
                break;
            }
        }
        (a.ri_delete)(it);
    }
    out
}

/// Bidi controls Tesseract adds around words; no other reader emits them.
fn is_bidi_control(c: char) -> bool {
    matches!(c, '\u{200E}' | '\u{200F}' | '\u{061C}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

fn clean(s: &str) -> String {
    s.chars().filter(|c| !is_bidi_control(*c)).collect()
}

/// Symbols → text in their (logical) order, a space before each word but the first.
fn join(syms: &[Sym], swap: Option<(usize, &str)>) -> String {
    let mut s = String::new();
    for (i, y) in syms.iter().enumerate() {
        if y.word_start && i > 0 {
            s.push(' ');
        }
        s.push_str(&clean(swap.filter(|w| w.0 == i).map_or(&y.text, |w| w.1)));
    }
    s.trim().to_string()
}

/// Symbols → a `Read`. Characters are kept exactly as printed (no change of digit script).
pub fn to_read(tag: &str, syms: &[Sym]) -> Read {
    let raw = join(syms, None);
    if raw.is_empty() {
        return empty(tag);
    }
    let p_min = syms.iter().map(|y| y.p).fold(1.0f32, f32::min);
    // Single substitutions by runner-ups, most likely first (as `ocr_common::Decoded::alts`).
    let mut cands: Vec<(f32, String)> = syms
        .iter()
        .enumerate()
        .filter_map(|(i, y)| y.alt.as_ref().filter(|a| a.1 > 0.005).map(|a| (a.1 / y.p.max(1e-6), join(syms, Some((i, &a.0))))))
        .collect();
    cands.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut alts: Vec<String> = Vec::new();
    for (_, s) in cands {
        if s != raw && !alts.contains(&s) && alts.len() < K_ALTS {
            alts.push(s);
        }
    }
    Read { reader: tag.into(), raw, p_min, alts }
}

fn empty(tag: &str) -> Read {
    Read { reader: tag.into(), raw: String::new(), p_min: 0.0, alts: vec![] }
}

/// A crop as Tesseract wants it: at least [`MIN_H`] high, at most [`MAX_W`] wide, with a
/// [`PAD`] margin of its own background (the 90th percentile of its pixels). Also returns the
/// scale applied (the image's resolution is the page's times that).
pub fn prepare(c: &Crop) -> (Vec<u8>, u32, u32, f32) {
    let mut hist = [0usize; 256];
    for &v in &c.px {
        hist[v as usize] += 1;
    }
    let mut seen = 0;
    let bg = (0..256).find(|&v| {
        seen += hist[v];
        seen * 10 >= c.px.len() * 9
    });
    let bg = bg.unwrap_or(255) as u8;
    let s = if c.h < MIN_H { MIN_H as f32 / c.h.max(1) as f32 } else { 1.0 };
    let (mut nw, nh) = (((c.w as f32 * s).round() as u32).max(1), ((c.h as f32 * s).round() as u32).max(1));
    nw = nw.min(MAX_W);
    let body: Vec<u8> =
        if (nw, nh) == (c.w, c.h) { c.px.clone() } else { ocr_common::resize(c, nw, nh).iter().map(|v| v.round().clamp(0.0, 255.0) as u8).collect() };
    let (w, h) = (nw + 2 * PAD, nh + 2 * PAD);
    let mut px = vec![bg; (w * h) as usize];
    for y in 0..nh {
        let dst = ((y + PAD) * w + PAD) as usize;
        px[dst..dst + nw as usize].copy_from_slice(&body[(y * nw) as usize..((y + 1) * nw) as usize]);
    }
    (px, w, h, nh as f32 / c.h.max(1) as f32)
}

/// The readers on tessdata_best 4.1.0 (`models::TESSDATA_BEST_*`).
pub static ENG: Reader = Reader::pinned(models::TESSDATA_BEST_ENG, "eng", "tesseract5-eng@best-4.1.0");
pub static ARA: Reader = Reader::pinned(models::TESSDATA_BEST_ARA, "ara", "tesseract5-ara@best-4.1.0");

/// Tesseract behind `model::Engine`.
pub struct TessEngine<'a> {
    pub id: &'static str,
    pub slot: Slot,
    /// Numbers (by role: amounts and serials, or dates) or details text.
    pub numbers: bool,
    /// Western digits.
    pub western: &'a Reader,
    /// Arabic-Indic digits (when it can print them) and details text.
    pub arabic: &'a Reader,
}

impl TessEngine<'static> {
    /// Numbers: `eng` for Western digits, `ara` for Arabic-Indic ones when it can print them.
    pub const fn numbers(id: &'static str, slot: Slot) -> Self {
        Self { id, slot, numbers: true, western: &ENG, arabic: &ARA }
    }
    /// Details text with `ara` (Arabic letters and Western digits; it has no Latin letters).
    pub const fn text(id: &'static str, slot: Slot) -> Self {
        Self { id, slot, numbers: false, western: &ENG, arabic: &ARA }
    }
}

impl TessEngine<'_> {
    fn reader(&self, usage: Usage, digits: Digits) -> &Reader {
        match (usage, digits) {
            (Usage::Text, _) | (_, Digits::Indic) => self.arabic,
            (_, Digits::Western) => self.western,
        }
    }

    fn usage(&self, role: Role) -> Usage {
        match (self.numbers, role) {
            (false, _) => Usage::Text,
            (true, Role::Date) => Usage::Date,
            (true, _) => Usage::Number,
        }
    }
}

impl Engine for TessEngine<'_> {
    fn id(&self) -> &'static str {
        self.id
    }
    fn placement(&self) -> Placement {
        Placement::Worker
    }
    fn slot(&self) -> Slot {
        self.slot
    }
    fn available(&self) -> bool {
        if self.numbers { self.western.available() } else { self.arabic.available() }
    }
    fn installed(&self) -> bool {
        if self.numbers { self.western.installed() } else { self.arabic.installed() }
    }
    fn read(&self, page: &PageInput<'_>, hints: &Hints, out: &mut dyn ReadSink) -> Result<(), String> {
        use rayon::prelude::*;
        let img = page.image.ok_or("tesseract needs page pixels")?;
        if self.numbers && hints.digits == Digits::Indic && !self.arabic.reads_indic() {
            return Err(format!("{}: this model cannot print Arabic-Indic digits", self.arabic.tag));
        }
        let reads: Vec<(usize, Read)> = page
            .cells
            .par_iter()
            .map(|j| {
                let usage = self.usage(j.role);
                (j.idx, self.reader(usage, hints.digits).read(crop(&img, j.bbox).as_ref(), usage, hints.digits, page.dpi))
            })
            .collect();
        for (i, r) in reads {
            out.push(i, r);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sym(t: &str, p: f32, alt: Option<(&str, f32)>, word_start: bool) -> Sym {
        Sym { text: t.into(), p, alt: alt.map(|a| (a.0.into(), a.1)), word_start }
    }

    #[test]
    fn digits_keep_their_script() {
        let s = [sym("١", 0.99, None, true), sym("٢", 0.98, None, false), sym("٬", 0.9, None, false), sym("٣", 0.7, Some(("٨", 0.2)), false)];
        let r = to_read("t", &s);
        assert_eq!(r.raw, "١٢٬٣");
        assert!((r.p_min - 0.7).abs() < 1e-6);
        assert_eq!(r.alts, vec!["١٢٬٨"]);
        let w = [sym("1", 0.99, Some(("7", 0.01)), true), sym("2", 0.9, Some(("٢", 0.5)), false)];
        assert_eq!(to_read("t", &w).raw, "12");
        assert_eq!(to_read("t", &w).alts, vec!["1٢", "72"], "alternatives keep the script each choice has");
    }

    #[test]
    fn words_spaces_and_bidi_marks() {
        // Tesseract gives an Arabic line in logical order; marks are dropped, words spaced.
        let s = [
            sym("\u{200F}د", 0.9, None, true),
            sym("ا", 0.9, None, false),
            sym("ر", 0.9, None, false),
            sym("1", 0.9, None, true),
            sym("2\u{200E}", 0.95, None, false),
        ];
        assert_eq!(to_read("t", &s).raw, "دار 12");
        assert_eq!(to_read("t", &[]).raw, "");
        assert_eq!(to_read("t", &[]).p_min, 0.0);
    }

    #[test]
    fn whitelists() {
        assert_eq!(whitelist(Usage::Number, Digits::Western), "0123456789,./-() ");
        assert!(whitelist(Usage::Date, Digits::Western).contains(' '), "dates keep their spaces");
        assert!(whitelist(Usage::Number, Digits::Indic).contains('٣') && !whitelist(Usage::Number, Digits::Indic).contains('3'));
        assert!(whitelist(Usage::Date, Digits::Western).contains('S'));
        assert!(whitelist(Usage::Text, Digits::Indic).is_empty());
    }

    #[test]
    fn prepare_pads_with_the_background_and_scales_small_crops() {
        let c = Crop { w: 20, h: 16, px: (0..320).map(|i| if i % 7 == 0 { 0 } else { 230 }).collect() };
        let (px, w, h, s) = prepare(&c);
        assert_eq!(h, MIN_H + 2 * PAD);
        assert_eq!(s, 2.0);
        assert_eq!(w, 40 + 2 * PAD);
        assert_eq!(px[0], 230, "margin is the crop's background, not white");
        let big = Crop { w: 50, h: 40, px: vec![200; 2000] };
        let (px, w, h, s) = prepare(&big);
        assert_eq!((w, h, s), (50 + 2 * PAD, 40 + 2 * PAD, 1.0));
        assert!(px.iter().all(|&v| v == 200));
    }

    #[test]
    fn one_traineddata_per_language_name() {
        assert!(claim_lang("test-lang-a", "11").is_ok());
        assert!(claim_lang("test-lang-a", "11").is_ok(), "the same file again");
        assert!(claim_lang("test-lang-a", "22").is_err(), "another file under the same name");
        assert!(claim_lang("test-lang-b", "22").is_ok());
        // Through a reader: the name is claimed before Tesseract is started.
        let r1 = Reader::from_bytes(b"one".to_vec(), "test-lang-c", "t1");
        let r2 = Reader::from_bytes(b"two".to_vec(), "test-lang-c", "t2");
        assert!(claim_lang(r1.lang, &r1.data().unwrap().1).is_ok());
        assert!(claim_lang(r2.lang, &r2.data().unwrap().1).is_err());
    }

    #[test]
    fn asking_what_is_installed_loads_nothing() {
        assert!(models::spec(models::TESSDATA_BEST_ENG).is_some() && models::spec(models::TESSDATA_BEST_ARA).is_some());
        let _ = ENG.installed();
        let _ = TessEngine::numbers("t", Slot::NumB).installed();
        let _ = TessEngine::text("t", Slot::Text).installed();
        assert!(!capi::loaded(), "`installed` must not load the library");
    }
}
