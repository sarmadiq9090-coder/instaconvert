//! Shared server state: settings, open documents, the per-launch token, the
//! inbox of files handed over by Explorer / later launches, background jobs
//! (update, model downloads) and the event channel the UI listens to.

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
    /// Learn the layouts the user reviews and use them as hints. On by default (owner,
    /// 2026-11-10): they stay in the data folder, only give hints and raise flags, and never
    /// change a value. While off the learned-layouts folder is neither written nor read.
    pub learn_layouts: bool,
    /// Offer online reading (the user's own key, or chat hand-off). Off by default: while off,
    /// no route saves a key, plans a sending or sends anything. Each document still needs its
    /// own confirmation of what goes where.
    pub online_enabled: bool,
    /// The user's Azure resource address (not a secret); checked when saved.
    pub azure_endpoint: String,
    pub gemini_model: String,
    /// "Help improve": anonymous error statistics (`platform::improve`). Off by default:
    /// while off nothing is collected, and switching it off deletes what was kept.
    pub improve_stats: bool,
    /// The one-time card asking about `improve_stats` was answered or dismissed.
    pub improve_prompted: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            lang: "auto".into(),
            theme: "auto".into(),
            mode: "fast".into(),
            review: true,
            history: true,
            format: "xlsx".into(),
            learn_layouts: true,
            online_enabled: false,
            azure_endpoint: String::new(),
            gemini_model: online::DEFAULT_GEMINI_MODEL.into(),
            improve_stats: false,
            improve_prompted: false,
        }
    }
}

impl Settings {
    /// What was saved, under the same checks as the settings route: the file is in the data
    /// folder, which is not only ours (`platform::data::read_capped`).
    pub fn load(p: &std::path::Path) -> Self {
        let mut s: Self = platform::data::read_capped(p, platform::data::MAX_SETTINGS_FILE).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        s.clean();
        s
    }
    /// Every value that is not one of the allowed ones goes back to its default.
    pub fn clean(&mut self) {
        let pick = |v: &str, ok: &[&str], d: &str| if ok.contains(&v) { v.to_string() } else { d.to_string() };
        self.lang = pick(&self.lang, &["auto", "ar", "en"], "auto");
        self.theme = pick(&self.theme, &["auto", "light", "dark"], "auto");
        self.mode = pick(&self.mode, &["fast", "accurate"], "fast");
        if model::exporter(&self.format).is_none() {
            self.format = "xlsx".into();
        }
        // The key goes where this points: only an address of the documented form is kept.
        self.azure_endpoint = online::clean_azure_endpoint(&self.azure_endpoint).unwrap_or_default();
        if !online::valid_model(&self.gemini_model) {
            self.gemini_model = online::DEFAULT_GEMINI_MODEL.into();
        }
    }
    pub fn save(&self, p: &std::path::Path) -> std::io::Result<()> {
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).unwrap_or_default())?;
        std::fs::rename(tmp, p)
    }
}

/// Largest page image side accepted from the worker (pixels).
pub const MAX_PAGE_PX: u32 = worker::MAX_PAGE_SIDE;
/// Decoded pages kept in memory per document.
pub const DECODED_PAGES: usize = 3;
/// Decoded page bytes the cache holds across every open document. A page is at most
/// [`MAX_PAGE_PX`]² bytes (137 MiB), so the largest page always fits. It counts held pages
/// only: a page a task is still using after it was evicted, and a page being decoded, are
/// on top of it.
pub const DECODED_BYTES: usize = 384 * 1024 * 1024;

/// Every page image from the worker is an 8-bit grayscale PNG whose IHDR size equals its
/// page's size and is at most [`MAX_PAGE_PX`] on each side, one per page, and no longer than
/// such a page can honestly be ([`worker::page_png_fits`]).
pub fn check_page_images(doc: &Document, pages: &[Vec<u8>]) -> Result<(), String> {
    if pages.len() != doc.pages.len() {
        return Err(format!("{} images for {} pages", pages.len(), doc.pages.len()));
    }
    for (i, (png, p)) in pages.iter().zip(&doc.pages).enumerate() {
        if !worker::page_png_fits(png, p.width, p.height) {
            let got = worker::gray_png_size(png);
            return Err(format!("page {i}: image {got:?} of {} bytes for a {}x{} page", png.len(), p.width, p.height));
        }
    }
    Ok(())
}

struct Cached {
    doc: u64,
    page: u32,
    img: Arc<GrayImage>,
}

/// The decoded pages of every open document, least recently used out first: at most
/// [`DECODED_PAGES`] per document and `budget` bytes in all. One page (document, page)
/// decodes at most once at a time: a burst of crop requests for it waits for that decode
/// instead of decoding the same large page many times over in parallel. Other pages, of
/// this document or another, decode meanwhile (an export of one document never holds up
/// the crops of another). Lock order: a decode key, then `held`; no document lock inside.
pub struct PageCache {
    budget: usize,
    held: std::sync::Mutex<Vec<Cached>>,
    /// (document, page) keys being decoded now.
    decoding: std::sync::Mutex<std::collections::HashSet<(u64, u32)>>,
    decoded: std::sync::Condvar,
}

/// A claimed decode key, released (and its waiters woken) when dropped.
struct Decoding<'a> {
    cache: &'a PageCache,
    key: (u64, u32),
}

impl Drop for Decoding<'_> {
    fn drop(&mut self) {
        self.cache.decoding.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.key);
        self.cache.decoded.notify_all();
    }
}

impl PageCache {
    pub fn new(budget: usize) -> Self {
        Self { budget, held: Default::default(), decoding: Default::default(), decoded: Default::default() }
    }
    /// Wait until nobody decodes `(doc, page)`, then claim it.
    fn claim(&self, doc: u64, page: u32) -> Decoding<'_> {
        let mut d = self.decoding.lock().unwrap_or_else(|e| e.into_inner());
        while d.contains(&(doc, page)) {
            d = self.decoded.wait(d).unwrap_or_else(|e| e.into_inner());
        }
        d.insert((doc, page));
        Decoding { cache: self, key: (doc, page) }
    }
    /// The one cache every document of this process shares ([`DECODED_BYTES`]).
    pub fn global() -> Arc<PageCache> {
        static G: std::sync::OnceLock<Arc<PageCache>> = std::sync::OnceLock::new();
        G.get_or_init(|| Arc::new(PageCache::new(DECODED_BYTES))).clone()
    }
    fn held(&self) -> std::sync::MutexGuard<'_, Vec<Cached>> {
        self.held.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// Decoded bytes held now.
    pub fn bytes(&self) -> usize {
        self.held().iter().map(|c| c.img.as_raw().len()).sum()
    }
    fn get(&self, doc: u64, page: u32) -> Option<Arc<GrayImage>> {
        let mut m = self.held();
        let i = m.iter().position(|c| c.doc == doc && c.page == page)?;
        let hit = m.remove(i);
        let img = hit.img.clone();
        m.push(hit);
        Some(img)
    }
    fn put(&self, doc: u64, page: u32, img: Arc<GrayImage>) {
        if img.as_raw().len() > self.budget {
            return;
        }
        let mut m = self.held();
        m.retain(|c| !(c.doc == doc && c.page == page));
        m.push(Cached { doc, page, img });
        while m.iter().filter(|c| c.doc == doc).count() > DECODED_PAGES {
            let i = m.iter().position(|c| c.doc == doc).unwrap_or(0);
            m.remove(i);
        }
        while m.iter().map(|c| c.img.as_raw().len()).sum::<usize>() > self.budget && m.len() > 1 {
            m.remove(0);
        }
    }
    fn forget(&self, doc: u64) {
        self.held().retain(|c| c.doc != doc);
    }
    fn count(&self, doc: u64) -> usize {
        self.held().iter().filter(|c| c.doc == doc).count()
    }
}

/// An open document with its page images.
pub struct Entry {
    pub doc: Document,
    /// Grayscale PNGs from the worker (checked by [`check_page_images`] on intake).
    pub pages: Vec<Vec<u8>>,
    /// This entry's key in `cache` (never reused within a process).
    uid: u64,
    cache: Arc<PageCache>,
    /// Nothing on this PC could read it, and it was kept only because the user chose online.
    /// No export until a provider has read it: never an empty successful document.
    pub held_for_online: bool,
}

impl Entry {
    pub fn new(doc: Document, pages: Vec<Vec<u8>>) -> Self {
        Self::with_cache(doc, pages, PageCache::global())
    }
    pub fn with_cache(doc: Document, pages: Vec<Vec<u8>>, cache: Arc<PageCache>) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let uid = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self { doc, pages, uid, cache, held_for_online: false }
    }
    /// How many decoded pages are held (at most [`DECODED_PAGES`]).
    pub fn cached_pages(&self) -> usize {
        self.cache.count(self.uid)
    }
    fn page(&self, n: u32) -> Option<Arc<GrayImage>> {
        if let Some(g) = self.cache.get(self.uid, n) {
            return Some(g);
        }
        let _claim = self.cache.claim(self.uid, n);
        // Another request may have decoded it while this one waited.
        if let Some(g) = self.cache.get(self.uid, n) {
            return Some(g);
        }
        let png = self.pages.get(n as usize)?;
        let g = Arc::new(decode_page(png, self.doc.pages.get(n as usize)?)?);
        self.cache.put(self.uid, n, g.clone());
        Some(g)
    }
}

impl Drop for Entry {
    fn drop(&mut self) {
        self.cache.forget(self.uid);
    }
}

/// Decode a page PNG only if its header matches the page and within memory limits.
pub fn decode_page(png: &[u8], page: &model::Page) -> Option<GrayImage> {
    worker::decode_page_png(png, page.width, page.height)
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
        let (x1, y1) = (x.saturating_add(w).saturating_add(pad).min(g.width()), y.saturating_add(h).saturating_add(pad).min(g.height()));
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        encode(&image::imageops::crop_imm(g.as_ref(), x0, y0, x1 - x0, y1 - y0).to_image(), image::ImageFormat::Png)
    }
    fn page_png(&self, page: u32) -> Option<Vec<u8>> {
        // Exporters decode this in the parent: only ever hand them what the checked decoder
        // accepted, encoded here, never the worker's own bytes.
        encode(self.page(page)?.as_ref(), image::ImageFormat::Png)
    }
    fn page_jpeg(&self, page: u32) -> Option<Vec<u8>> {
        encode(self.page(page)?.as_ref(), image::ImageFormat::Jpeg)
    }
}

/// One confirmation waiting to be used: what the user was shown about one document.
#[derive(Debug, Clone)]
pub struct OnlinePlan {
    pub doc: String,
    pub provider: &'static str,
    /// The address shown to the user. A sending to any other address is refused.
    pub base: String,
    pub made: std::time::Instant,
}

/// Where the online modes get their transport and keys. The app always builds
/// [`OnlineEnv::system`]. The other values exist for the tests' mock server: no setting,
/// environment variable or route can change them.
pub struct OnlineEnv {
    pub http: Arc<dyn online::Http>,
    pub keys: platform::keys::Store,
    /// Provider id -> base URL, replacing the provider's own address.
    pub base_override: HashMap<String, String>,
    /// Do not wait between polls.
    pub no_wait: bool,
    pub plans: std::sync::Mutex<HashMap<String, OnlinePlan>>,
}

impl OnlineEnv {
    pub fn system(root: &std::path::Path) -> Self {
        Self {
            http: Arc::new(platform::http::Client::system()),
            keys: platform::keys::Store::open(root.join("keys")),
            base_override: HashMap::new(),
            no_wait: false,
            plans: Default::default(),
        }
    }
}

/// A file waiting to be converted (from the command line, Explorer, "Open with").
#[derive(Debug, Clone, Serialize)]
pub struct InboxItem {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
    /// The folder's name when the file came from a batch folder.
    pub batch: Option<String>,
}

#[derive(Default)]
pub struct Inbox {
    items: std::sync::Mutex<Vec<InboxItem>>,
    next: std::sync::atomic::AtomicU64,
}

impl Inbox {
    pub fn list(&self) -> Vec<InboxItem> {
        self.items.lock().map(|v| v.clone()).unwrap_or_default()
    }
    pub fn take(&self, id: &str) -> Option<InboxItem> {
        let mut v = self.items.lock().ok()?;
        let i = v.iter().position(|x| x.id == id)?;
        Some(v.remove(i))
    }
    fn push(&self, path: PathBuf, size: u64, batch: Option<String>) -> InboxItem {
        let n = self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let it = InboxItem { id: format!("in{n}"), name, path, size, batch };
        if let Ok(mut v) = self.items.lock() {
            v.push(it.clone());
            // A runaway sender cannot grow it without bound.
            let excess = v.len().saturating_sub(platform::queue::MAX_FILES);
            v.drain(..excess);
        }
        it
    }
}

/// Background jobs' last known state (shown again when the UI reloads).
#[derive(Default)]
pub struct Jobs {
    pub update: std::sync::Mutex<serde_json::Value>,
    pub models: std::sync::Mutex<serde_json::Map<String, serde_json::Value>>,
    pub cancel: std::sync::Mutex<HashMap<String, Arc<std::sync::atomic::AtomicBool>>>,
    /// Running conversions by job id (`POST /jobs/{id}/cancel`).
    pub convert: std::sync::Mutex<HashMap<String, worker::Cancel>>,
    /// The signature-checked model catalogue (after a refresh).
    pub catalogue: std::sync::Mutex<Option<Vec<platform::signed::ModelEntry>>>,
    #[cfg(feature = "updater")]
    pub available: std::sync::Mutex<Option<platform::update::Available>>,
}

#[derive(Clone)]
pub struct AppState {
    pub token: String,
    /// Opens `index.html` (which carries the token): `/?k=<launch_key>`. Only the
    /// app's window URL and the `--serve` console line carry it.
    pub launch_key: String,
    pub paths: platform::data::Paths,
    pub settings: Arc<RwLock<Settings>>,
    pub docs: Arc<Mutex<HashMap<String, Arc<RwLock<Entry>>>>>,
    /// The exe to start with `--worker` (None = convert in this process: tests only).
    pub worker_exe: Option<PathBuf>,
    /// Folder holding pdfium.dll / onnxruntime.dll / models.
    pub lib_dir: PathBuf,
    pub inbox: Arc<Inbox>,
    pub jobs: Arc<Jobs>,
    /// Server-sent events for the UI (`GET /api/app/events`).
    pub events: tokio::sync::broadcast::Sender<serde_json::Value>,
    pub online: Arc<OnlineEnv>,
    /// Bumped each time `improve_stats` is switched off: what a decision derived under an
    /// earlier generation is never kept (`AppState::improve_ticket`).
    pub improve_gen: Arc<std::sync::atomic::AtomicU64>,
}

impl AppState {
    pub fn new(paths: platform::data::Paths, worker_exe: Option<PathBuf>, lib_dir: PathBuf) -> Self {
        let mut b = [0u8; 32];
        getrandom::fill(&mut b).expect("OS random numbers");
        let token = b.iter().map(|x| format!("{x:02x}")).collect();
        getrandom::fill(&mut b).expect("OS random numbers");
        let launch_key = b.iter().map(|x| format!("{x:02x}")).collect();
        let (events, _) = tokio::sync::broadcast::channel(256);
        let settings = Settings::load(&paths.settings);
        let learn_layouts = settings.learn_layouts;
        let improve_stats = settings.improve_stats;
        let online = Arc::new(OnlineEnv::system(&paths.root));
        let st = Self {
            token,
            launch_key,
            settings: Arc::new(RwLock::new(settings)),
            paths,
            docs: Default::default(),
            worker_exe,
            lib_dir,
            inbox: Default::default(),
            jobs: Default::default(),
            events,
            online,
            improve_gen: Default::default(),
        };
        if learn_layouts {
            st.sync_learned(true);
        }
        if !improve_stats {
            // Off: nothing kept from an earlier run (or planted) stays.
            let _ = platform::improve::clear(&st.improve_dir());
        }
        st
    }

    /// The opt-in statistics queue (`platform::improve`), in the local data folder.
    pub fn improve_dir(&self) -> PathBuf {
        platform::improve::dir(&self.paths.root)
    }

    /// Learned layouts live here, in the local data folder and nowhere else.
    pub fn templates_dir(&self) -> PathBuf {
        self.paths.root.join("templates")
    }

    /// What the checks see: the stored layouts while the setting is on, none while it is
    /// off (without touching the folder). Callers hold the settings lock.
    pub fn sync_learned(&self, on: bool) {
        let layouts = if on {
            check_templates::learned::Store::open(self.templates_dir()).map(|s| s.list()).unwrap_or_else(|e| {
                eprintln!("learned layouts not loaded: {e:?}");
                Vec::new()
            })
        } else {
            Vec::new()
        };
        check_templates::install_learned(layouts);
    }

    /// Send an event to every connected UI (dropped if none listens).
    pub fn emit(&self, ev: serde_json::Value) {
        let _ = self.events.send(ev);
    }

    /// Check paths handed over by another process and queue them (folders are
    /// expanded into their convertible files). Returns (accepted, rejected).
    pub fn enqueue(&self, raw: &[String], cwd: Option<&std::path::Path>) -> (usize, usize) {
        let (ok, bad) = platform::queue::sanitize(raw, cwd);
        let mut added = Vec::new();
        for a in ok {
            match a.kind {
                platform::queue::Kind::File => added.push(self.inbox.push(a.path, a.size, None)),
                platform::queue::Kind::Folder => {
                    let batch = a.path.file_name().map(|n| n.to_string_lossy().into_owned());
                    for f in platform::queue::expand_folder(&a.path) {
                        added.push(self.inbox.push(f.path, f.size, batch.clone()));
                    }
                }
            }
        }
        let n = added.len();
        if n > 0 || !bad.is_empty() {
            let rejected: Vec<serde_json::Value> =
                bad.iter().map(|(p, r)| serde_json::json!({ "name": p.rsplit(['\\', '/']).next().unwrap_or(""), "reason": r })).collect();
            self.emit(serde_json::json!({ "type": "inbox", "items": added, "rejected": rejected }));
        }
        (n, bad.len())
    }

    pub async fn ui_lang(&self) -> &'static str {
        match self.settings.read().await.lang.as_str() {
            "ar" => "ar",
            "en" => "en",
            _ => platform::lang::os_lang(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::{Images, Page};

    fn png(w: u32, h: u32) -> Vec<u8> {
        encode(&GrayImage::from_pixel(w, h, image::Luma([200])), image::ImageFormat::Png).unwrap()
    }

    fn entry(n: u32) -> Entry {
        entry_in(n, PageCache::global())
    }

    fn entry_in(n: u32, cache: Arc<PageCache>) -> Entry {
        let mut d = model::build::doc(vec![]);
        d.pages = (0..n).map(|i| Page { i, dpi: 150, width: 40, height: 30, ..Default::default() }).collect();
        Entry::with_cache(d, (0..n).map(|_| png(40, 30)).collect(), cache)
    }

    #[test]
    fn settings_from_disk_get_the_routes_checks() {
        let d = std::env::temp_dir().join(format!("ic-settings-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("settings.json");
        std::fs::write(
            &p,
            r#"{"lang":"xx","theme":"<b>","mode":"nope","format":"csv","azure_endpoint":"https://evil.example/","gemini_model":"../../x","review":false}"#,
        )
        .unwrap();
        let s = Settings::load(&p);
        assert_eq!((s.lang.as_str(), s.theme.as_str(), s.mode.as_str()), ("auto", "auto", "fast"));
        assert_eq!((s.format.as_str(), s.azure_endpoint.as_str()), ("xlsx", ""));
        assert_eq!(s.gemini_model, online::DEFAULT_GEMINI_MODEL);
        assert!(!s.review, "a valid value is kept");
        // Over the cap: not read at all.
        let big = format!(r#"{{"review":false,"lang":"{}"}}"#, "x".repeat(platform::data::MAX_SETTINGS_FILE as usize));
        std::fs::write(&p, big).unwrap();
        assert_eq!(Settings::load(&p), Settings::default());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn only_a_few_decoded_pages_stay_in_memory() {
        let cache = Arc::new(PageCache::new(DECODED_BYTES));
        let e = entry_in(10, cache.clone());
        for n in 0..10 {
            assert!(e.page(n).is_some());
            assert!(e.cached_pages() <= DECODED_PAGES);
        }
        // The most recently used page stays when another comes in.
        e.page(6).unwrap();
        e.page(0).unwrap();
        let kept: Vec<u32> = cache.held().iter().map(|c| c.page).collect();
        assert_eq!(kept.len(), DECODED_PAGES);
        assert!(kept.contains(&6) && kept.contains(&0) && !kept.contains(&1));
    }

    #[test]
    fn decoded_pages_of_every_document_share_one_byte_budget() {
        // One 40x30 page is 1200 bytes: room for five pages across all documents.
        let cache = Arc::new(PageCache::new(5 * 1200));
        let docs: Vec<Entry> = (0..4).map(|_| entry_in(3, cache.clone())).collect();
        for e in &docs {
            for n in 0..3 {
                assert!(e.page(n).is_some());
                assert!(cache.bytes() <= 5 * 1200, "{} bytes held", cache.bytes());
            }
        }
        assert_eq!(cache.bytes(), 5 * 1200);
        // The least recently used went first: the last document keeps all its pages.
        assert_eq!(docs[3].cached_pages(), 3);
        assert_eq!(docs[0].cached_pages(), 0);
        // A closed document's pages leave with it.
        let mut docs = docs;
        docs.pop();
        assert_eq!(cache.bytes(), 2 * 1200);
        // A page bigger than the whole budget is decoded for the caller but not kept.
        let tiny = Arc::new(PageCache::new(100));
        let e = entry_in(1, tiny.clone());
        assert!(e.page(0).is_some());
        assert_eq!(tiny.bytes(), 0);
    }

    #[test]
    fn a_decode_holds_up_only_its_own_page() {
        let cache = Arc::new(PageCache::new(DECODED_BYTES));
        let a = entry_in(2, cache.clone());
        let b = entry_in(1, cache.clone());
        // A long decode of a's page 0 is in flight.
        let held = cache.claim(a.uid, 0);
        // Another document's page, and another page of the same document, still decode.
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::scope(|s| {
            s.spawn(|| tx.send((b.page(0).is_some(), a.page(1).is_some())).unwrap());
            let got = rx.recv_timeout(std::time::Duration::from_secs(10));
            assert_eq!(got, Ok((true, true)), "held up by an unrelated decode");
            // The same page waits for the decode in flight, then finds it done.
            let (tx2, rx2) = std::sync::mpsc::channel();
            let a = &a;
            s.spawn(move || tx2.send(a.page(0).is_some()).unwrap());
            assert!(rx2.recv_timeout(std::time::Duration::from_millis(300)).is_err(), "decoded twice in parallel");
            drop(held);
            assert_eq!(rx2.recv_timeout(std::time::Duration::from_secs(10)), Ok(true));
        });
        assert!(cache.decoding.lock().unwrap().is_empty());
    }

    #[test]
    fn every_document_uses_the_shared_cache_by_default() {
        let a = entry(1);
        let b = entry(1);
        assert!(Arc::ptr_eq(&a.cache, &b.cache) && Arc::ptr_eq(&a.cache, &PageCache::global()));
        assert_ne!(a.uid, b.uid);
        assert!(PageCache::global().budget == DECODED_BYTES && DECODED_BYTES >= (MAX_PAGE_PX as usize).pow(2));
    }

    #[test]
    fn a_page_image_of_the_wrong_size_is_not_decoded() {
        let mut e = entry(1);
        e.pages[0] = png(41, 30);
        assert!(e.page(0).is_none());
        assert!(e.crop_png(&CropRef { page: 0, bbox: [0, 0, 5, 5], sha256: None }).is_none());
        assert!(e.page_jpeg(0).is_none());
        assert!(e.page_png(0).is_none(), "exporters never get unchecked worker bytes");
    }

    #[test]
    fn exporters_get_a_png_made_here() {
        let mut e = entry(1);
        // Trailing bytes after IEND survive in the worker's file but not in ours.
        let clean = e.pages[0].clone();
        e.pages[0].extend_from_slice(b"worker's extra bytes");
        let out = e.page_png(0).unwrap();
        assert_eq!(out, clean);
        assert_ne!(out, e.pages[0]);
    }

    #[test]
    fn a_huge_crop_box_does_not_overflow() {
        let e = entry(1);
        assert!(e.crop_png(&CropRef { page: 0, bbox: [u32::MAX, u32::MAX, u32::MAX, u32::MAX], sha256: None }).is_none());
        assert!(e.crop_png(&CropRef { page: 0, bbox: [0, 0, u32::MAX, u32::MAX], sha256: None }).is_some());
    }
}
