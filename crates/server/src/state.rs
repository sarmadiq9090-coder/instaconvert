//! Shared server state: settings, open documents, the per-launch token.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use image::GrayImage;
use model::{CropRef, Document, Images};
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, RwLock};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// "auto" (follow Windows), "ar" or "en".
    pub lang: String,
    /// "auto", "light" or "dark".
    pub theme: String,
    /// Default reading mode: "fast" or "accurate". Online is chosen per document.
    pub mode: String,
    /// Add the Review sheet/section to exports.
    pub review: bool,
    /// Keep a local list of converted files.
    pub history: bool,
    /// Default export format id.
    pub format: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self { lang: "auto".into(), theme: "auto".into(), mode: "fast".into(), review: true, history: true, format: "xlsx".into() }
    }
}

impl Settings {
    pub fn load(p: &std::path::Path) -> Self {
        std::fs::read_to_string(p).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }
    pub fn save(&self, p: &std::path::Path) -> std::io::Result<()> {
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).unwrap_or_default())?;
        std::fs::rename(tmp, p)
    }
}

/// An open document with its page images.
pub struct Entry {
    pub doc: Document,
    /// Grayscale PNGs from the worker.
    pub pages: Vec<Vec<u8>>,
    decoded: std::sync::Mutex<HashMap<u32, Arc<GrayImage>>>,
}

impl Entry {
    pub fn new(doc: Document, pages: Vec<Vec<u8>>) -> Self {
        Self { doc, pages, decoded: Default::default() }
    }
    fn page(&self, n: u32) -> Option<Arc<GrayImage>> {
        let mut m = self.decoded.lock().ok()?;
        if let Some(g) = m.get(&n) {
            return Some(g.clone());
        }
        let png = self.pages.get(n as usize)?;
        let g = Arc::new(image::load_from_memory_with_format(png, image::ImageFormat::Png).ok()?.to_luma8());
        m.insert(n, g.clone());
        Some(g)
    }
}

fn encode(g: &GrayImage, fmt: image::ImageFormat) -> Option<Vec<u8>> {
    let mut v = Vec::new();
    match fmt {
        image::ImageFormat::Jpeg => {
            let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut v, 90);
            enc.encode_image(g).ok()?;
        }
        _ => g.write_to(&mut std::io::Cursor::new(&mut v), fmt).ok()?,
    }
    Some(v)
}

impl Images for Entry {
    fn crop_png(&self, c: &CropRef) -> Option<Vec<u8>> {
        let g = self.page(c.page)?;
        let [x, y, w, h] = c.bbox;
        // A little context around the cell.
        let pad = 6;
        let (x0, y0) = (x.saturating_sub(pad), y.saturating_sub(pad));
        let (x1, y1) = ((x + w + pad).min(g.width()), (y + h + pad).min(g.height()));
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        encode(&image::imageops::crop_imm(g.as_ref(), x0, y0, x1 - x0, y1 - y0).to_image(), image::ImageFormat::Png)
    }
    fn page_png(&self, page: u32) -> Option<Vec<u8>> {
        self.pages.get(page as usize).cloned()
    }
    fn page_jpeg(&self, page: u32) -> Option<Vec<u8>> {
        encode(self.page(page)?.as_ref(), image::ImageFormat::Jpeg)
    }
}

#[derive(Clone)]
pub struct AppState {
    pub token: String,
    pub paths: platform::data::Paths,
    pub settings: Arc<RwLock<Settings>>,
    pub docs: Arc<Mutex<HashMap<String, Arc<RwLock<Entry>>>>>,
    /// The exe to start with `--worker` (None = convert in this process: tests only).
    pub worker_exe: Option<PathBuf>,
    /// Folder holding pdfium.dll / onnxruntime.dll / models.
    pub lib_dir: PathBuf,
}

impl AppState {
    pub fn new(paths: platform::data::Paths, worker_exe: Option<PathBuf>, lib_dir: PathBuf) -> Self {
        let mut b = [0u8; 32];
        getrandom::fill(&mut b).expect("OS random numbers");
        let token = b.iter().map(|x| format!("{x:02x}")).collect();
        Self { token, settings: Arc::new(RwLock::new(Settings::load(&paths.settings))), paths, docs: Default::default(), worker_exe, lib_dir }
    }

    pub async fn ui_lang(&self) -> &'static str {
        match self.settings.read().await.lang.as_str() {
            "ar" => "ar",
            "en" => "en",
            _ => platform::lang::os_lang(),
        }
    }
}
