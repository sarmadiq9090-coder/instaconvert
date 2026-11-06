//! Module traits and their link-time registries (linkme distributed slices).
//!
//! A module registers itself with, e.g.:
//! ```ignore
//! #[linkme::distributed_slice(model::CHECKS)]
//! static MINE: &dyn model::Check = &MyCheck;
//! ```
//! Nobody edits a central list. `cargo xtask sync` makes the app link every crate.

use std::io::Write;

use linkme::distributed_slice;

use crate::{CropRef, Document, Flag, Read, Role};

/// Frozen technical identity (ENGINEERING.md §2, renamed 2026-11-04). Never follows the marketing name.
pub mod ids {
    pub const REPO: &str = "sarmadiq9090-coder/instaconvert";
    pub const EXE: &str = "instaconvert.exe";
    /// The GUI-free sandboxed worker (no user32/gdi32/WebView2), spawned by full path from the
    /// exe folder. `instaconvert.exe --worker` stays accepted for compatibility.
    pub const WORKER_EXE: &str = "instaconvert-worker.exe";
    pub const DATA_DIR: &str = "InstaConvert";
    pub const DATA_ENV: &str = "INSTACONVERT_DATA_DIR";
    pub const MUTEX: &str = "Local\\FastKiwi.InstaConvert.SingleInstance";
    pub const PIPE_PREFIX: &str = "\\\\.\\pipe\\FastKiwi.InstaConvert.";
    pub const SHELL_DLL: &str = "instaconvert-shell.dll";
    pub const MSIX_TEST_ID: &str = "FastKiwi.InstaConvert.Test";
    pub const URI_SCHEME: &str = "fastkiwi-instaconvert";
    pub const SUPPORT_URL: &str = "https://fastkiwi.app/support/";
    /// AppContainer profile name of the sandboxed worker.
    pub const APPCONTAINER: &str = "FastKiwi.InstaConvert.Worker";
    /// COM CLSID of the Explorer "Convert with InstaConvert" command (instaconvert-shell.dll).
    pub const SHELL_CLSID: &str = "{44161E1D-BD2A-4125-92BC-4C063ADC9DDB}";
    /// MSIX StartupTask id (off by default).
    pub const STARTUP_TASK: &str = "InstaConvertStartup";
}

/// A translatable message: `key` is global, so prefix it with the module id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reason {
    pub key: &'static str,
    pub ar: &'static str,
    pub en: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    Ar,
    En,
}

impl Lang {
    pub fn code(self) -> &'static str {
        match self {
            Lang::Ar => "ar",
            Lang::En => "en",
        }
    }
    pub fn parse(s: &str) -> Self {
        if s.starts_with("en") { Lang::En } else { Lang::Ar }
    }
}

impl Reason {
    pub fn text(&self, lang: Lang) -> &'static str {
        match lang {
            Lang::Ar => self.ar,
            Lang::En => self.en,
        }
    }
}

/// Every registered reason, across checks and the summary.
pub fn all_reasons() -> impl Iterator<Item = &'static Reason> {
    CHECKS.iter().flat_map(|c| c.reasons().iter()).chain(crate::summary::REASONS.iter()).chain(REASONS.iter().flat_map(|r| r.iter()))
}

/// Look up `key` and fill `{name}` placeholders from `args`.
pub fn reason_text(key: &str, args: &std::collections::BTreeMap<String, String>, lang: Lang) -> String {
    let base = all_reasons().find(|r| r.key == key).map(|r| r.text(lang)).unwrap_or(key);
    let mut s = base.to_string();
    for (k, v) in args {
        // A reader is named for the user, not by its slot.
        let slot = (k == "slot").then(|| format!("slot_{v}")).and_then(|sk| all_reasons().find(|r| r.key == sk));
        s = s.replace(&format!("{{{k}}}"), slot.map_or(v.as_str(), |r| r.text(lang)));
    }
    s
}

// ---------------------------------------------------------------- engines

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    /// Runs in the sandboxed `--worker` process (parses untrusted bytes or pixels).
    Worker,
    /// Runs in the app process (works only on already-extracted data).
    Main,
}

/// Which reading job an engine fills (ENGINEERING.md §1 readers table).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Slot {
    /// Characters from a PDF text layer.
    TextLayer,
    /// Western-digit numbers, reader A (every cell) and B (doubtful cells).
    NumA,
    NumB,
    /// Arabic-Indic digits, reader A and B.
    IndicA,
    IndicB,
    /// Details text.
    Text,
}

/// An 8-bit grayscale image borrowed from the caller.
#[derive(Debug, Clone, Copy)]
pub struct Gray<'a> {
    pub w: u32,
    pub h: u32,
    pub px: &'a [u8],
}

impl Gray<'_> {
    pub fn get(&self, x: u32, y: u32) -> u8 {
        self.px[(y * self.w + x) as usize]
    }
}

/// One character from a text layer, in page pixels (top-left origin).
#[derive(Debug, Clone, PartialEq)]
pub struct TextChar {
    pub ch: char,
    pub bbox: [f32; 4],
}

/// A cell to read.
#[derive(Debug, Clone)]
pub struct CellJob {
    pub idx: usize,
    pub bbox: [u32; 4],
    pub role: Role,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Digits {
    #[default]
    Western,
    Indic,
}

#[derive(Debug, Clone, Default)]
pub struct Hints {
    pub digits: Digits,
}

pub struct PageInput<'a> {
    pub page: u32,
    pub dpi: u32,
    /// The rendered page (scans and images); `None` for pure text-layer reads.
    pub image: Option<Gray<'a>>,
    pub chars: &'a [TextChar],
    pub cells: &'a [CellJob],
}

pub trait ReadSink {
    fn push(&mut self, idx: usize, read: Read);
}

impl ReadSink for Vec<(usize, Read)> {
    fn push(&mut self, idx: usize, read: Read) {
        Vec::push(self, (idx, read));
    }
}

pub trait Engine: Sync {
    fn id(&self) -> &'static str;
    fn placement(&self) -> Placement;
    fn slot(&self) -> Slot;
    /// False when its model files are missing; the pipeline then flags instead of guessing.
    fn available(&self) -> bool {
        true
    }
    /// What the app's parent process may ask (`/info`): are its files here? At most a hash
    /// check. A reader whose `available` loads a runtime or opens a model must override this:
    /// models are parsed only in the worker.
    fn installed(&self) -> bool {
        self.available()
    }
    fn read(&self, page: &PageInput<'_>, hints: &Hints, out: &mut dyn ReadSink) -> Result<(), String>;
}

#[distributed_slice]
pub static ENGINES: [&'static dyn Engine];

pub fn engine(slot: Slot) -> Option<&'static dyn Engine> {
    let mut v: Vec<_> = ENGINES.iter().copied().filter(|e| e.slot() == slot && e.available()).collect();
    v.sort_by_key(|e| e.id());
    v.into_iter().next()
}

// ---------------------------------------------------------------- checks

/// A pure validation: it may only add flags, never change values.
pub trait Check: Sync {
    fn id(&self) -> &'static str;
    fn reasons(&self) -> &'static [Reason];
    fn run(&self, doc: &Document) -> Vec<Flag>;
}

#[distributed_slice]
pub static CHECKS: [&'static dyn Check];

/// Extra reason tables (exporters, pipeline) that are not checks.
#[distributed_slice]
pub static REASONS: [&'static [Reason]];

// ---------------------------------------------------------------- exporters

/// Gives exporters the pixels behind a `CropRef` or a whole page.
pub trait Images: Sync {
    /// PNG bytes of the crop, if the page is available.
    fn crop_png(&self, crop: &CropRef) -> Option<Vec<u8>>;
    /// PNG bytes of a whole page.
    fn page_png(&self, page: u32) -> Option<Vec<u8>>;
    /// JPEG bytes of a whole page (quality 90).
    fn page_jpeg(&self, page: u32) -> Option<Vec<u8>> {
        let _ = page;
        None
    }
}

pub struct ExportOpts<'a> {
    pub lang: Lang,
    /// Add the Review sheet / section (flags with original, fix and reason).
    pub review: bool,
    pub images: Option<&'a dyn Images>,
}

pub trait Exporter: Sync {
    fn id(&self) -> &'static str;
    fn ext(&self) -> &'static str;
    fn mime(&self) -> &'static str;
    /// UI order on the export dialog.
    fn order(&self) -> u32;
    /// Some formats write one file per page into a zip (images).
    fn export(&self, doc: &Document, opts: &ExportOpts<'_>, out: &mut dyn Write) -> Result<(), String>;
}

#[distributed_slice]
pub static EXPORTERS: [&'static dyn Exporter];

pub fn exporter(id: &str) -> Option<&'static dyn Exporter> {
    EXPORTERS.iter().copied().find(|e| e.id() == id)
}

/// Exporters sorted by `order`.
pub fn exporters() -> Vec<&'static dyn Exporter> {
    let mut v: Vec<_> = EXPORTERS.iter().copied().collect();
    v.sort_by_key(|e| (e.order(), e.id()));
    v
}
