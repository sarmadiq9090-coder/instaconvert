//! "Help improve InstaConvert" (Level 1 learning): opt-in, off by default, anonymous
//! error statistics. Parent process only: the worker never builds, reads or sends these.
//!
//! - [`derive`] turns a value the user corrected into an [`Observation`]: enums, buckets,
//!   known reader ids and at most [`MAX_PAIRS`] single-character confusion pairs, only for a
//!   small misreading (a different value gives no pairs: they would spell it out). Never an
//!   amount, a whole string, a name, an account number, a file name, a path, a time or any
//!   device or install id.
//! - Observations are not kept one by one: [`add`] counts them into one aggregate,
//!   `<data>\improve\pending.json` ([`Payload`]: two count maps, `corrections` and
//!   `confusions`), each count capped at [`MAX_COUNT`] and each map at [`MAX_KEYS`] keys,
//!   sorted by key. No record, no document grouping, no order of decisions.
//!   [`clear`] deletes the folder (the setting switched off, or the user asked).
//! - [`send_due`] seals the aggregate into `sending.json` with a random batch id, then posts
//!   it gzip-compressed (at most [`MAX_UPLOAD`] bytes), at most once per [`SEND_EVERY`],
//!   attempts at most once per [`RETRY_EVERY`], only to [`ENDPOINT`], which ships empty:
//!   nothing is ever sent until a receiver exists. A send that fails on the network or with
//!   a 5xx keeps the sealed batch and posts the very same one (same batch id) next time; new
//!   counts go to a fresh `pending.json` meanwhile and are never merged into it. A 4xx answer
//!   (a permanent refusal) drops the sealed batch, and so does [`MAX_SEALED_AGE`] unsent.
//!
//! The data folder is not only ours (a packaged worker can reach it), so every file read
//! back is parsed strictly and every entry checked again; anything else is dropped, and a
//! file that cannot be read that way is deleted.
//!
//! Follow-up before [`ENDPOINT`] is ever set: sign what is kept here with a DPAPI-held key
//! of the parent process, so that a compromised worker cannot plant counts that would be
//! sent as the user's.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use model::{Document, FixBy, Role, Shape, Target, Value};
use serde::{Deserialize, Serialize};

use crate::http::{Header, Http, Method, Request};

pub const SCHEMA: &str = "instaconvert/improve@1";
/// Where statistics go. Empty: no receiver exists yet, so nothing is ever sent.
pub const ENDPOINT: &str = "";
/// Largest file of this folder read back.
pub const MAX_FILE: u64 = 1024 * 1024;
/// Largest compressed upload.
pub const MAX_UPLOAD: usize = 256 * 1024;
/// Confusion pairs taken from one corrected value.
pub const MAX_PAIRS: usize = 2;
/// Readers named per key.
pub const MAX_READERS: usize = 4;
/// Largest count of one key in one aggregate (an aggregate covers at least a week).
pub const MAX_COUNT: u32 = 20;
/// Keys per map in one aggregate.
pub const MAX_KEYS: usize = 1024;
/// Strings longer than this are not aligned (no pairs).
const MAX_ALIGN: usize = 64;
/// Successful sends: at most one per week.
pub const SEND_EVERY: u64 = 7 * 24 * 3600;
/// Attempts (failed or not): at most one per day.
pub const RETRY_EVERY: u64 = 24 * 3600;
/// A sealed batch still unsent after this long is dropped (only newer counts stay); the
/// receiver keeps batch ids about two weeks, so a resend never outlives its id there.
pub const MAX_SEALED_AGE: u64 = 7 * 24 * 3600;
/// Readers the pipeline itself names (the OCR and online readers are `model::ENGINES`).
const PIPELINE_READERS: &[&str] = &["text-layer", "text-layer-ink"];

const PENDING: &str = "pending.json";
const SENDING: &str = "sending.json";
const STATE: &str = "state.json";

/// Every file operation on the folder, so that a send in flight and new counts or a delete
/// never interleave.
static LOCK: Mutex<()> = Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// The configured receiver, if any.
pub fn endpoint() -> Option<&'static str> {
    Some(ENDPOINT).filter(|e| !e.is_empty())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Script {
    ArabicIndic,
    Western,
    Latin,
    Arabic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Amount,
    Date,
    Serial,
    TextToken,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Layout {
    Statement,
    Ledger,
    Invoice,
    Table,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Cols {
    #[serde(rename = "0")]
    None,
    #[serde(rename = "1-3")]
    Few,
    #[serde(rename = "4-6")]
    Some,
    #[serde(rename = "7-9")]
    Many,
    #[serde(rename = "10+")]
    Lots,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Pages {
    #[serde(rename = "1")]
    One,
    #[serde(rename = "2-5")]
    Few,
    #[serde(rename = "6-20")]
    Some,
    #[serde(rename = "21+")]
    Many,
}

/// How many corrected values had this context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Correction {
    /// `major.minor` of the app that counted them.
    pub app: String,
    pub readers: Vec<String>,
    pub script: Script,
    pub kind: Kind,
    pub layout: Layout,
    pub cols: Cols,
    pub pages: Pages,
    pub n: u32,
}

/// How many times `read` was corrected to `fixed` in this context.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Confusion {
    pub app: String,
    pub readers: Vec<String>,
    pub script: Script,
    pub kind: Kind,
    pub read: char,
    pub fixed: char,
    pub n: u32,
}

/// The aggregate kept on the PC and posted: `{schema, batch?, corrections, confusions}`.
/// `batch` (32 hex characters, random) is set when it is sealed for sending.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Payload {
    pub schema: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub batch: Option<String>,
    pub corrections: Vec<Correction>,
    pub confusions: Vec<Confusion>,
}

/// One corrected value, before it is counted (never stored as such).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observation {
    pub readers: Vec<String>,
    pub script: Script,
    pub kind: Kind,
    pub layout: Layout,
    pub cols: Cols,
    pub pages: Pages,
    pub pairs: Vec<(char, char)>,
}

fn version_of(v: &str) -> Option<(u32, u32)> {
    let mut it = v.split('.');
    let (a, b) = (it.next()?, it.next()?);
    let ok = |s: &str| (1..=3).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_digit());
    (ok(a) && ok(b)).then(|| Some((a.parse().ok()?, b.parse().ok()?))).flatten()
}

/// `major.minor` of this build.
pub fn app() -> String {
    let (a, b) = version_of(env!("CARGO_PKG_VERSION")).unwrap_or((0, 0));
    format!("{a}.{b}")
}

/// A well-formed `major.minor` no newer than this build (counts survive an update).
fn app_ok(v: &str) -> bool {
    v.split('.').count() == 2 && version_of(v).is_some_and(|x| Some(x) <= version_of(env!("CARGO_PKG_VERSION")))
}

fn readers_ok(r: &[String]) -> bool {
    r.len() <= MAX_READERS && r.iter().all(|x| known_reader(x)) && r.windows(2).all(|w| w[0] < w[1])
}

type CKey<'a> = (&'a str, &'a [String], Script, Kind, Layout, Cols, Pages);
type PKey<'a> = (&'a str, &'a [String], Script, Kind, char, char);

impl Correction {
    fn key(&self) -> CKey<'_> {
        (&self.app, &self.readers, self.script, self.kind, self.layout, self.cols, self.pages)
    }
    fn valid(&self) -> bool {
        app_ok(&self.app) && readers_ok(&self.readers) && (1..=MAX_COUNT).contains(&self.n)
    }
}

impl Confusion {
    fn key(&self) -> PKey<'_> {
        (&self.app, &self.readers, self.script, self.kind, self.read, self.fixed)
    }
    fn valid(&self) -> bool {
        app_ok(&self.app)
            && readers_ok(&self.readers)
            && (1..=MAX_COUNT).contains(&self.n)
            && self.read != self.fixed
            && pair_char(self.read)
            && pair_char(self.fixed)
    }
}

fn batch_ok(b: &str) -> bool {
    b.len() == 32 && b.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

impl Payload {
    pub fn empty() -> Self {
        Self { schema: SCHEMA.into(), batch: None, corrections: Vec::new(), confusions: Vec::new() }
    }
    pub fn is_empty(&self) -> bool {
        self.corrections.is_empty() && self.confusions.is_empty()
    }
    /// Only valid entries, duplicates merged (capped), sorted by key, at most [`MAX_KEYS`]
    /// per map. `None` when the schema or the batch id is wrong.
    fn checked(mut self) -> Option<Self> {
        if self.schema != SCHEMA || self.batch.as_deref().is_some_and(|b| !batch_ok(b)) {
            return None;
        }
        let corrections = std::mem::take(&mut self.corrections);
        let confusions = std::mem::take(&mut self.confusions);
        for c in corrections.into_iter().filter(Correction::valid) {
            self.count_correction(c);
        }
        for c in confusions.into_iter().filter(Confusion::valid) {
            self.count_confusion(c);
        }
        Some(self)
    }
    fn count_correction(&mut self, c: Correction) {
        match self.corrections.binary_search_by(|x| x.key().cmp(&c.key())) {
            Ok(i) => self.corrections[i].n = (self.corrections[i].n + c.n).min(MAX_COUNT),
            Err(i) if self.corrections.len() < MAX_KEYS => self.corrections.insert(i, Correction { n: c.n.min(MAX_COUNT), ..c }),
            Err(_) => {}
        }
    }
    fn count_confusion(&mut self, c: Confusion) {
        match self.confusions.binary_search_by(|x| x.key().cmp(&c.key())) {
            Ok(i) => self.confusions[i].n = (self.confusions[i].n + c.n).min(MAX_COUNT),
            Err(i) if self.confusions.len() < MAX_KEYS => self.confusions.insert(i, Confusion { n: c.n.min(MAX_COUNT), ..c }),
            Err(_) => {}
        }
    }
    /// Count observations in.
    pub fn count(&mut self, obs: &[Observation]) {
        let app = app();
        for o in obs {
            if !readers_ok(&o.readers) {
                continue;
            }
            self.count_correction(Correction {
                app: app.clone(),
                readers: o.readers.clone(),
                script: o.script,
                kind: o.kind,
                layout: o.layout,
                cols: o.cols,
                pages: o.pages,
                n: 1,
            });
            for &(read, fixed) in o.pairs.iter().take(MAX_PAIRS) {
                if read != fixed && pair_char(read) && pair_char(fixed) {
                    self.count_confusion(Confusion { app: app.clone(), readers: o.readers.clone(), script: o.script, kind: o.kind, read, fixed, n: 1 });
                }
            }
        }
    }
}

/// Digits (western, Arabic-Indic, Persian), Arabic and Latin letters, separators and signs.
pub fn pair_char(c: char) -> bool {
    c.is_ascii_digit()
        || ('\u{0660}'..='\u{0669}').contains(&c)
        || ('\u{06F0}'..='\u{06F9}').contains(&c)
        || ('\u{0621}'..='\u{064A}').contains(&c)
        || c.is_ascii_alphabetic()
        || matches!(c, ',' | '.' | '/' | ':' | '-' | '+' | '(' | ')' | '%' | '\u{066B}' | '\u{066C}' | '\u{060C}' | '\u{2212}')
}

fn reader_id_ok(id: &str) -> bool {
    let b = id.as_bytes();
    (1..=32).contains(&b.len())
        && b[0].is_ascii_lowercase()
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
        // Never a number of any length in an id (it would be a digit sequence).
        && !b.windows(2).any(|w| w[0].is_ascii_digit() && w[1].is_ascii_digit())
}

/// A reader this build knows: registered engines, their online form, the pipeline's own.
fn known_reader(id: &str) -> bool {
    if !reader_id_ok(id) {
        return false;
    }
    let base = id.strip_prefix("online-").unwrap_or(id);
    PIPELINE_READERS.contains(&id) || model::ENGINES.iter().any(|e| e.id() == base)
}

/// The script of what was read.
fn script(s: &str) -> Option<Script> {
    let has = |f: &dyn Fn(char) -> bool| s.chars().any(f);
    if has(&|c| ('\u{0660}'..='\u{0669}').contains(&c) || ('\u{06F0}'..='\u{06F9}').contains(&c)) {
        Some(Script::ArabicIndic)
    } else if has(&|c| c.is_ascii_digit()) {
        Some(Script::Western)
    } else if has(&|c| ('\u{0621}'..='\u{064A}').contains(&c)) {
        Some(Script::Arabic)
    } else if has(&|c| c.is_ascii_alphabetic()) {
        Some(Script::Latin)
    } else {
        None
    }
}

fn kind_of(role: Option<Role>, v: &Value) -> Kind {
    match role {
        Some(Role::Serial) => Kind::Serial,
        Some(Role::Date) => Kind::Date,
        Some(r) if r.is_money() || r == Role::Quantity => Kind::Amount,
        Some(_) => Kind::TextToken,
        None => match v {
            Value::Money { .. } => Kind::Amount,
            Value::Date { .. } => Kind::Date,
            Value::Int { .. } => Kind::Serial,
            Value::Text { .. } => Kind::TextToken,
        },
    }
}

fn layout_of(t: &model::Table) -> Layout {
    let has = |r: Role| t.columns.iter().any(|c| c.role == r);
    if has(Role::Quantity) || has(Role::UnitPrice) || has(Role::Tax) {
        Layout::Invoice
    } else if t.shape == Shape::Balance || has(Role::Balance) {
        Layout::Statement
    } else if has(Role::Debit) && has(Role::Credit) {
        Layout::Ledger
    } else {
        Layout::Table
    }
}

fn cols_bucket(n: usize) -> Cols {
    match n {
        0 => Cols::None,
        1..=3 => Cols::Few,
        4..=6 => Cols::Some,
        7..=9 => Cols::Many,
        _ => Cols::Lots,
    }
}

fn pages_bucket(n: usize) -> Pages {
    match n {
        0 | 1 => Pages::One,
        2..=5 => Pages::Few,
        6..=20 => Pages::Some,
        _ => Pages::Many,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Same,
    Sub(char, char),
    Gap,
}

/// Isolated single-character substitutions of a small edit, or `None` when the edit is not
/// small: its distance must be at most a quarter of the shorter length (at least 1).
fn align(a: &[char], b: &[char]) -> Option<Vec<(char, char)>> {
    if a.is_empty() || b.is_empty() || a.len() > MAX_ALIGN || b.len() > MAX_ALIGN {
        return None;
    }
    let (n, m) = (a.len(), b.len());
    let mut d = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for j in 0..=m {
        d[0][j] = j;
    }
    for i in 1..=n {
        for j in 1..=m {
            let sub = d[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]);
            d[i][j] = sub.min(d[i - 1][j] + 1).min(d[i][j - 1] + 1);
        }
    }
    if d[n][m] > (n.min(m) / 4).max(1) {
        return None;
    }
    let (mut i, mut j) = (n, m);
    let mut steps = Vec::new();
    while i > 0 || j > 0 {
        if i > 0 && j > 0 && d[i][j] == d[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]) {
            steps.push(if a[i - 1] == b[j - 1] { Step::Same } else { Step::Sub(a[i - 1], b[j - 1]) });
            i -= 1;
            j -= 1;
        } else if i > 0 && d[i][j] == d[i - 1][j] + 1 {
            steps.push(Step::Gap);
            i -= 1;
        } else {
            steps.push(Step::Gap);
            j -= 1;
        }
    }
    // A run of two or more substitutions side by side is dropped whole.
    let is_sub = |k: usize| steps.get(k).is_some_and(|s| matches!(s, Step::Sub(..)));
    Some(
        (0..steps.len())
            .filter_map(|k| match steps[k] {
                Step::Sub(x, y) if !is_sub(k + 1) && (k == 0 || !is_sub(k - 1)) => Some((x, y)),
                _ => None,
            })
            .collect(),
    )
}

/// Confusion pairs between what was read and what the user kept: isolated single-character
/// substitutions of a small edit, of the whole value, or of each word for text (the same
/// number of words, each with a small edit). At most [`MAX_PAIRS`], sorted.
pub fn confusions(read: &str, fixed: &str, text: bool) -> Vec<(char, char)> {
    let mut pairs = Vec::new();
    if text {
        let (ra, fa): (Vec<&str>, Vec<&str>) = (read.split_whitespace().collect(), fixed.split_whitespace().collect());
        if ra.len() != fa.len() {
            return Vec::new();
        }
        for (x, y) in ra.iter().zip(&fa).filter(|(x, y)| x != y) {
            match align(&x.chars().collect::<Vec<_>>(), &y.chars().collect::<Vec<_>>()) {
                Some(p) => pairs.extend(p),
                None => return Vec::new(),
            }
        }
    } else {
        let Some(p) = align(&read.chars().collect::<Vec<_>>(), &fixed.chars().collect::<Vec<_>>()) else { return Vec::new() };
        pairs = p;
    }
    pairs.retain(|(x, y)| pair_char(*x) && pair_char(*y));
    pairs.sort_unstable();
    pairs.truncate(MAX_PAIRS);
    pairs
}

/// Observations for the given flags' fixes (a suggestion accepted, a value edited). A flag
/// whose target has no fix, or whose fix keeps the text that was read, gives none.
pub fn derive(doc: &Document, flag_ids: &[String]) -> Vec<Observation> {
    let pages = pages_bucket(doc.pages.len().max(doc.source.pages as usize));
    let doc_readers: Vec<&str> = doc.readers.iter().map(|r| r.id.as_str()).collect();
    let mut out = Vec::new();
    for id in flag_ids {
        let Some(flag) = doc.flags.iter().find(|f| &f.id == id) else { continue };
        let Some(target) = flag.target() else { continue };
        let (fix, role, reads, table) = match &target {
            Target::Cell(r) => {
                let Some(t) = doc.tables.iter().find(|t| t.id == r.table) else { continue };
                let Some(c) = doc.cell(r) else { continue };
                let role = t.columns.iter().find(|k| k.key == r.col).map(|k| k.role);
                (c.fix.as_ref(), role, c.reads.iter().map(|x| x.reader.as_str()).collect::<Vec<_>>(), Some(t))
            }
            Target::Field(k) => (doc.fields.iter().find(|f| &f.key == k).and_then(|f| f.fix.as_ref()), None, Vec::new(), None),
            Target::Word(p, i) => (doc.pages.iter().find(|pg| pg.i == *p).and_then(|pg| pg.words.get(*i)).and_then(|w| w.fix.as_ref()), None, Vec::new(), None),
        };
        let Some(fix) = fix else { continue };
        if !matches!(fix.by, FixBy::Accepted | FixBy::User) || fix.original.trim() == fix.raw.trim() {
            continue;
        }
        let Some(script) = script(&fix.original) else { continue };
        let mut readers: Vec<String> =
            if reads.is_empty() { doc_readers.clone() } else { reads }.into_iter().filter(|r| known_reader(r)).map(String::from).collect();
        readers.sort();
        readers.dedup();
        readers.truncate(MAX_READERS);
        let (layout, cols) = match table {
            Some(t) => (layout_of(t), cols_bucket(t.columns.len())),
            None => (Layout::Other, Cols::None),
        };
        let kind = kind_of(role, &fix.value);
        out.push(Observation { readers, script, kind, layout, cols, pages, pairs: confusions(&fix.original, &fix.raw, kind == Kind::TextToken) });
    }
    out
}

/// A payload file of this folder, checked. A file that is there but cannot be read that
/// way (too big, not ours, wrong schema) is deleted, never silently kept.
fn read_payload(p: &Path) -> Option<Payload> {
    if !p.exists() {
        return None;
    }
    let got = crate::data::read_capped(p, MAX_FILE).and_then(|b| serde_json::from_slice::<Payload>(&b).ok()).and_then(Payload::checked);
    if got.is_none() {
        let _ = std::fs::remove_file(p);
    }
    got
}

fn write_json(dir: &Path, name: &str, v: &impl Serialize) -> std::io::Result<()> {
    let tmp = dir.join(format!("{name}.tmp"));
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(&serde_json::to_vec(v).map_err(std::io::Error::other)?)?;
    f.sync_all()?;
    drop(f);
    std::fs::rename(tmp, dir.join(name))
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
struct SendState {
    /// Unix seconds of the last successful send (or of the first count, so the first send
    /// waits a week too).
    last_sent: u64,
    /// Unix seconds of the last attempt.
    last_attempt: u64,
}

fn load_state(dir: &Path) -> Option<SendState> {
    crate::data::read_capped(&dir.join(STATE), 4096).and_then(|b| serde_json::from_slice(&b).ok())
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Count observations into the aggregate in `dir` (created when needed). The caller has
/// checked that the setting is on, and holds it so that a switch to off cannot come between.
pub fn add(dir: &Path, obs: &[Observation], now: u64) -> std::io::Result<()> {
    if obs.is_empty() {
        return Ok(());
    }
    let _g = lock();
    std::fs::create_dir_all(dir)?;
    if load_state(dir).is_none() {
        write_json(dir, STATE, &SendState { last_sent: now, last_attempt: 0 })?;
    }
    let mut p = read_payload(&dir.join(PENDING)).unwrap_or_else(Payload::empty);
    p.batch = None;
    p.count(obs);
    if p.is_empty() { Ok(()) } else { write_json(dir, PENDING, &p) }
}

/// Delete everything kept for statistics (the counts, a sealed batch, the schedule).
pub fn clear(dir: &Path) -> std::io::Result<()> {
    let _g = lock();
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn gzip(b: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    let _ = e.write_all(b);
    e.finish().unwrap_or_default()
}

/// The upload body of a payload.
pub fn body(p: &Payload) -> Vec<u8> {
    gzip(&serde_json::to_vec(p).unwrap_or_default())
}

/// Split `p` into what fits one upload and the rest (the least counted keys go to the rest).
fn fit(mut p: Payload) -> (Payload, Payload) {
    let mut rest = Payload::empty();
    while body(&p).len() > MAX_UPLOAD && !p.is_empty() {
        // Move out a tenth of the keys with the smallest counts.
        let take = |n: usize| (n / 10).max(1);
        let mut idx: Vec<usize> = (0..p.confusions.len()).collect();
        idx.sort_by_key(|&i| p.confusions[i].n);
        let k = take(p.confusions.len()).min(p.confusions.len());
        let mut out: Vec<usize> = idx[..k].to_vec();
        out.sort_unstable_by(|a, b| b.cmp(a));
        for i in out {
            rest.count_confusion(p.confusions.remove(i));
        }
        if p.confusions.is_empty() {
            let mut idx: Vec<usize> = (0..p.corrections.len()).collect();
            idx.sort_by_key(|&i| p.corrections[i].n);
            let k = take(p.corrections.len()).min(p.corrections.len());
            let mut out: Vec<usize> = idx[..k].to_vec();
            out.sort_unstable_by(|a, b| b.cmp(a));
            for i in out {
                rest.count_correction(p.corrections.remove(i));
            }
        }
    }
    (p, rest)
}

/// A random batch id: the receiver drops a batch it already stored (a retried send).
fn batch_id() -> Option<String> {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).ok()?;
    Some(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// `sending.json`: the batch as it will be posted, and when it was sealed (never posted).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sealed {
    sealed_at: u64,
    payload: Payload,
}

/// The sealed batch, checked; a file that fails is deleted.
fn read_sealed(dir: &Path) -> Option<Sealed> {
    let p = dir.join(SENDING);
    if !p.exists() {
        return None;
    }
    let got = crate::data::read_capped(&p, MAX_FILE).and_then(|b| serde_json::from_slice::<Sealed>(&b).ok()).and_then(|s| {
        let payload = s.payload.checked().filter(|x| x.batch.is_some() && !x.is_empty())?;
        Some(Sealed { sealed_at: s.sealed_at, payload })
    });
    if got.is_none() {
        let _ = std::fs::remove_file(&p);
    }
    got
}

/// The sealed batch while it may still be sent; one sealed too long ago (or with a clock far
/// off) is dropped.
fn live_sealed(dir: &Path, now: u64) -> Option<Payload> {
    let s = read_sealed(dir)?;
    if now.abs_diff(s.sealed_at) >= MAX_SEALED_AGE {
        let _ = std::fs::remove_file(dir.join(SENDING));
        return None;
    }
    Some(s.payload)
}

/// What the next send would post (`batch` is set when it is sealed), its size, and the
/// counts that wait for the send after it.
pub fn preview(dir: &Path, now: u64) -> (Payload, usize, Payload) {
    let _g = lock();
    let sealed = live_sealed(dir, now);
    let pending = read_payload(&dir.join(PENDING)).unwrap_or_else(Payload::empty);
    match sealed {
        Some(s) => {
            let n = body(&s).len();
            (s, n, pending)
        }
        None => {
            let (next, rest) = fit(pending);
            let n = if next.is_empty() { 0 } else { body(&next).len() };
            (next, n, rest)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sent {
    /// No receiver configured.
    NoEndpoint,
    /// Not yet: the last send was less than a week ago, or the last attempt less than a day.
    NotDue,
    Empty,
    /// Posted and cleared this many keys.
    Sent(usize),
    /// No answer, or a 5xx: the sealed batch is kept and sent again as it is.
    Failed,
    /// A 4xx answer: refused for good, the sealed batch is dropped.
    Rejected,
}

/// Seal the pending counts as the batch to send, unless one is already sealed. Keys that
/// do not fit one upload stay pending.
fn seal(dir: &Path, now: u64) -> Option<Payload> {
    if let Some(s) = live_sealed(dir, now) {
        return Some(s);
    }
    let pending = read_payload(&dir.join(PENDING))?;
    let (mut next, rest) = fit(pending);
    if next.is_empty() {
        return None;
    }
    next.batch = Some(batch_id()?);
    write_json(dir, SENDING, &Sealed { sealed_at: now, payload: next.clone() }).ok()?;
    let done = if rest.is_empty() { std::fs::remove_file(dir.join(PENDING)) } else { write_json(dir, PENDING, &rest) };
    if done.is_err() {
        // Never counted twice: without the pending file updated, nothing is sealed.
        let _ = std::fs::remove_file(dir.join(SENDING));
        return None;
    }
    Some(next)
}

/// Send the sealed batch (sealing the pending counts first) if it is due. The caller has
/// checked the setting; `endpoint` is [`endpoint`] in the app and a local mock in tests.
pub fn send_due(dir: &Path, endpoint: Option<&str>, http: &dyn Http, now: u64) -> Sent {
    let Some(url) = endpoint else { return Sent::NoEndpoint };
    let batch = {
        let _g = lock();
        let Some(mut st) = load_state(dir) else { return Sent::Empty };
        if now < st.last_sent.saturating_add(SEND_EVERY) || now < st.last_attempt.saturating_add(RETRY_EVERY) {
            return Sent::NotDue;
        }
        let Some(b) = seal(dir, now) else { return Sent::Empty };
        st.last_attempt = now;
        if write_json(dir, STATE, &st).is_err() {
            return Sent::Failed;
        }
        b
    };
    let body = body(&batch);
    let no = || false;
    let status = http
        .send(&Request {
            method: Method::Post,
            url: url.to_string(),
            headers: vec![("Content-Type", Header::Plain("application/json")), ("Content-Encoding", Header::Plain("gzip"))],
            body: &body,
            max_response: 4096,
            cancelled: &no,
        })
        .map(|r| r.status);
    let sent = match status {
        Ok(200..=299) => true,
        Ok(400..=499) => false,
        _ => return Sent::Failed,
    };
    let _g = lock();
    // The same batch only: switched off (deleted) meanwhile, nothing is recreated.
    if read_sealed(dir).is_some_and(|s| s.payload.batch == batch.batch) {
        let _ = std::fs::remove_file(dir.join(SENDING));
        if sent {
            let st = load_state(dir).unwrap_or_default();
            let _ = write_json(dir, STATE, &SendState { last_sent: now, ..st });
        }
    }
    if sent { Sent::Sent(batch.corrections.len() + batch.confusions.len()) } else { Sent::Rejected }
}

/// `<data>\improve`.
pub fn dir(root: &Path) -> PathBuf {
    root.join("improve")
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::{Fix, Flag, ReaderInfo};
    use std::io::{Read as _, Write};

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ic-improve-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    /// A synthetic Arabic bank statement: a name, an account number, amounts and a balance.
    fn statement() -> Document {
        let cols = [("s", Role::Serial), ("d", Role::Date), ("x", Role::Details), ("dr", Role::Debit), ("cr", Role::Credit), ("b", Role::Balance)];
        let rows: [&[&str]; 2] = [
            &["١", "٢٠٢٦/٠١/٠٥", "حوالة شركة النخيل للتجارة حساب ٤٤٠٢٧١٩٣٨٨", "٨,٤٥٠.٠٠", "", "١٢٣,٤٥٠.٧٥"],
            &["٢", "٢٠٢٦/٠١/٠٨", "Transfer ACME TRADING LLC acct 9921004417", "", "1,250.00", "124,700.75"],
        ];
        let t = model::build::table("t0", Shape::Balance, &cols, &rows);
        let mut d = model::build::doc(vec![t]);
        d.source.pages = 3;
        d.source.name = Some("statement-jan.pdf".into());
        d.readers = vec![ReaderInfo { id: "text-layer".into(), sha256: None }, ReaderInfo { id: "C:\\Users\\someone".into(), sha256: None }];
        d
    }

    fn fix(d: &mut Document, row: usize, col: usize, raw: &str, value: Value, by: FixBy, flag: &str) {
        let r = model::CellRef::new("t0", &format!("r{row}"), &d.tables[0].columns[col].key.clone());
        let c = d.cell_mut(&r).unwrap();
        c.fix = Some(Fix { original: c.raw.clone(), value, raw: raw.into(), reason: "x".into(), by });
        let mut f = Flag::new("numbers", "x").at(&r);
        f.id = flag.into();
        d.flags.push(f);
    }

    fn money(m: &str) -> Value {
        Value::Money { minor: m.into(), scale: 2 }
    }

    /// The values left once keys, allowlisted enum values, the version and counts are taken
    /// out; every key is checked against the allowlist on the way.
    fn free_text(v: &serde_json::Value) -> String {
        const TOP: [&str; 3] = ["schema", "corrections", "confusions"];
        const CORR: [&str; 8] = ["app", "readers", "script", "kind", "layout", "cols", "pages", "n"];
        const CONF: [&str; 7] = ["app", "readers", "script", "kind", "read", "fixed", "n"];
        const ENUMS: [&str; 22] = [
            "arabic-indic",
            "western",
            "latin",
            "arabic",
            "amount",
            "date",
            "serial",
            "text-token",
            "statement",
            "ledger",
            "invoice",
            "table",
            "other",
            "0",
            "1-3",
            "4-6",
            "7-9",
            "10+",
            "1",
            "2-5",
            "6-20",
            "21+",
        ];
        let o = v.as_object().unwrap();
        assert_eq!(o.len(), TOP.len());
        for k in o.keys() {
            assert!(TOP.contains(&k.as_str()), "key not allowlisted: {k}");
        }
        assert_eq!(o["schema"], SCHEMA);
        let mut rest = String::new();
        for (list, keys) in [(&o["corrections"], &CORR[..]), (&o["confusions"], &CONF[..])] {
            for e in list.as_array().unwrap() {
                let e = e.as_object().unwrap();
                assert_eq!(e.len(), keys.len());
                for k in e.keys() {
                    assert!(keys.contains(&k.as_str()), "key not allowlisted: {k}");
                }
                assert_eq!(e["app"], app().as_str());
                assert!((1..=MAX_COUNT as u64).contains(&e["n"].as_u64().unwrap()));
                for r in e["readers"].as_array().unwrap() {
                    assert!(known_reader(r.as_str().unwrap()));
                }
                for k in ["script", "kind", "layout", "cols", "pages"] {
                    if let Some(x) = e.get(k) {
                        assert!(ENUMS.contains(&x.as_str().unwrap()), "{k}: {x}");
                    }
                }
                for k in ["read", "fixed"] {
                    if let Some(c) = e.get(k) {
                        assert_eq!(c.as_str().unwrap().chars().count(), 1, "one character each");
                        rest.push_str(c.as_str().unwrap());
                        rest.push(' ');
                    }
                }
            }
        }
        rest
    }

    fn runs(s: &str, f: impl Fn(char) -> bool) -> usize {
        let (mut best, mut cur) = (0, 0);
        for c in s.chars() {
            cur = if f(c) { cur + 1 } else { 0 };
            best = best.max(cur);
        }
        best
    }

    #[test]
    fn a_statement_fix_gives_anonymous_counts() {
        let mut d = statement();
        // ٨,٤٥٠.٠٠ read where the statement says ٣,٤٥٠.٠٠; 1,250.00 corrected to 1,750.00.
        fix(&mut d, 0, 3, "٣,٤٥٠.٠٠", money("345000"), FixBy::Accepted, "f1");
        fix(&mut d, 1, 4, "1,750.00", money("175000"), FixBy::User, "f2");
        // An account number with one digit misread: a text token, one pair.
        fix(&mut d, 1, 2, "Transfer ACME TRADING LLC acct 9921004418", Value::Text { s: "x".into() }, FixBy::User, "f3");
        let obs = derive(&d, &["f1".into(), "f2".into(), "f3".into(), "missing".into()]);
        assert_eq!(obs.len(), 3);
        let o = &obs[0];
        assert_eq!((o.script, o.kind, o.layout, o.cols, o.pages), (Script::ArabicIndic, Kind::Amount, Layout::Statement, Cols::Some, Pages::Few));
        assert_eq!(o.pairs, vec![('٨', '٣')]);
        assert_eq!(o.readers, vec!["text-layer".to_string()], "a reader id that is not a known reader is dropped");
        assert_eq!((obs[1].script, obs[1].pairs.clone()), (Script::Western, vec![('2', '7')]));
        assert_eq!((obs[2].kind, obs[2].pairs.clone()), (Kind::TextToken, vec![('7', '8')]));
        let mut p = Payload::empty();
        p.count(&obs);
        p.count(&obs);
        assert_eq!(p.corrections.len(), 3);
        assert!(p.corrections.iter().all(|c| c.n == 2));
        let all = serde_json::to_string(&p).unwrap();
        for leak in ["8,450", "٨,٤٥٠", "٤٥٠", "123", "١٢٣", "9921", "4417", "ACME", "النخيل", "statement-jan", "Users", "2026", "٢٠٢٦", "345000"]
        {
            assert!(!all.contains(leak), "leaked {leak}: {all}");
        }
        let rest = free_text(&serde_json::to_value(&p).unwrap());
        assert!(runs(&rest, |c| c.is_numeric()) <= 1, "{rest}");
        assert!(runs(&rest, |c| c.is_alphabetic()) <= 1, "{rest}");
    }

    #[test]
    fn a_different_value_gives_no_pairs() {
        // Both account numbers, and an amount changed in four places (privacy review).
        assert!(confusions("Transfer ACME TRADING LLC acct 9921004417", "Transfer ACME TRADING LLC acct 4400271938", true).is_empty());
        assert!(confusions("٨,٤٥٠.٠٠", "٣,٤٩٠.٧٥", false).is_empty());
        assert!(confusions("1,250.00", "9,876.54", false).is_empty());
        assert!(confusions(&"1".repeat(65), &"7".repeat(65), false).is_empty());
        // Two substitutions side by side are dropped whole, even in a small edit.
        assert!(confusions("1,250.00", "1,370.00", false).is_empty());
        // A different number of words is not a misreading.
        assert!(confusions("acct 9921004417", "acct 99210 04417", true).is_empty());
        // One small edit per word.
        assert_eq!(confusions("acct 9921004417 ref 77", "acct 9921004418 ref 77", true), vec![('7', '8')]);
        assert_eq!(confusions("٨", "٣", false), vec![('٨', '٣')]);
        // Insertions and deletions are not pairs; neither are characters outside the set.
        assert!(confusions("1250", "12500", false).is_empty());
        assert!(confusions("a€b", "a$b", false).is_empty());
        // At most two pairs, sorted.
        let p = confusions("1234567890123456", "9234567810123457", false);
        assert_eq!(p, vec![('1', '9'), ('6', '7')]);
        assert!(p.len() == MAX_PAIRS && p.windows(2).all(|w| w[0] <= w[1]), "{p:?}");
    }

    #[test]
    fn nothing_for_a_kept_or_unchanged_value() {
        let mut d = statement();
        fix(&mut d, 0, 3, "٨,٤٥٠.٠٠", money("845000"), FixBy::User, "f1");
        let mut f = Flag::new("numbers", "x").at(&model::CellRef::new("t0", "r1", "cr"));
        f.id = "f2".into();
        d.flags.push(f);
        assert!(derive(&d, &["f1".into(), "f2".into()]).is_empty());
    }

    fn one_obs() -> Vec<Observation> {
        let mut d = statement();
        fix(&mut d, 0, 3, "٣,٤٥٠.٠٠", money("345000"), FixBy::Accepted, "f1");
        derive(&d, &["f1".into()])
    }

    #[test]
    fn counts_are_capped_checked_and_survive_an_update() {
        let dir = tmp("cap");
        let obs = one_obs();
        for _ in 0..30 {
            add(&dir, &obs, 1000).unwrap();
        }
        let (p, _, _) = preview(&dir, 0);
        assert_eq!((p.corrections.len(), p.corrections[0].n, p.confusions[0].n), (1, MAX_COUNT, MAX_COUNT), "{p:?}");
        // Counts from an older version are kept; a newer, a malformed version or a planted
        // key is not; a planted pair longer than one character fails the whole file.
        let mut v = serde_json::to_value(&p).unwrap();
        let mut old = v["corrections"][0].clone();
        old["app"] = "0.0".into();
        old["n"] = 3.into();
        let mut newer = old.clone();
        newer["app"] = "999.0".into();
        let mut odd = old.clone();
        odd["app"] = "0.1.0".into();
        v["corrections"].as_array_mut().unwrap().extend([old, newer, odd]);
        std::fs::write(dir.join(PENDING), v.to_string()).unwrap();
        let (p2, _, _) = preview(&dir, 0);
        assert_eq!(p2.corrections.iter().map(|c| c.app.as_str()).collect::<Vec<_>>(), vec!["0.0", app().as_str()]);
        v["corrections"][0]["amount"] = "8450".into();
        std::fs::write(dir.join(PENDING), v.to_string()).unwrap();
        assert!(preview(&dir, 0).0.is_empty());
        assert!(!dir.join(PENDING).exists(), "a file that is not ours is deleted");
        // Too many keys: the map stops growing.
        let mut many = Payload::empty();
        for i in 0..(MAX_KEYS + 10) {
            let c = char::from_u32('a' as u32 + (i % 26) as u32).unwrap();
            let f = char::from_u32('A' as u32 + ((i / 26) % 26) as u32).unwrap();
            let readers = if i / 676 == 0 { vec![] } else { vec!["text-layer".to_string()] };
            many.count_confusion(Confusion { app: app(), readers, script: Script::Latin, kind: Kind::TextToken, read: c, fixed: f, n: 1 });
        }
        assert_eq!(many.confusions.len(), MAX_KEYS);
        clear(&dir).unwrap();
        assert!(!dir.exists());
    }

    /// A loopback receiver answering `status` to every request, returning the bodies.
    fn mock(status: u16, n: usize) -> (String, std::thread::JoinHandle<Vec<(String, Vec<u8>)>>) {
        let l = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = format!("http://127.0.0.1:{}/v1/improve", l.local_addr().unwrap().port());
        let t = std::thread::spawn(move || {
            let mut got = Vec::new();
            for _ in 0..n {
                let (mut s, _) = l.accept().unwrap();
                let mut all = Vec::new();
                let mut b = [0u8; 65536];
                loop {
                    let k = s.read(&mut b).unwrap_or(0);
                    all.extend_from_slice(&b[..k]);
                    if let Some(e) = all.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&all[..e]).to_string();
                        let len: usize = head.lines().find_map(|l| l.strip_prefix("Content-Length: ")).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
                        if all.len() >= e + 4 + len || k == 0 {
                            got.push((head, all[e + 4..].to_vec()));
                            break;
                        }
                    }
                    if k == 0 {
                        break;
                    }
                }
                let _ = s.write_all(format!("HTTP/1.1 {status} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes());
            }
            got
        });
        (url, t)
    }

    fn unpack(body: &[u8]) -> Payload {
        let mut json = Vec::new();
        flate2::read::GzDecoder::new(body).read_to_end(&mut json).unwrap();
        serde_json::from_slice(&json).unwrap()
    }

    #[test]
    fn the_sender_posts_weekly_and_resends_the_same_batch() {
        assert_eq!(endpoint(), None, "the app ships with no receiver");
        let dir = tmp("send");
        let obs = one_obs();
        let http = crate::http::Client::loopback_for_tests();
        let t0 = 1_000_000;
        add(&dir, &obs, t0).unwrap();
        add(&dir, &obs, t0).unwrap();
        assert_eq!(send_due(&dir, None, &http, t0 + SEND_EVERY), Sent::NoEndpoint);
        // The first send waits a week after the first count.
        assert_eq!(send_due(&dir, Some("http://127.0.0.1:1/x"), &http, t0 + 10), Sent::NotDue);

        // A failed send keeps the sealed batch; new counts wait apart from it.
        let (url, t) = mock(503, 1);
        assert_eq!(send_due(&dir, Some(&url), &http, t0 + SEND_EVERY), Sent::Failed);
        let first = t.join().unwrap().remove(0).1;
        let sealed = unpack(&first);
        assert!(sealed.batch.as_deref().is_some_and(batch_ok));
        assert_eq!(sealed.corrections[0].n, 2);
        add(&dir, &obs, t0 + SEND_EVERY + 60).unwrap();
        let (next, bytes, waiting) = preview(&dir, t0 + SEND_EVERY + 60);
        assert_eq!((next.clone(), bytes), (sealed.clone(), first.len()), "the preview is the batch to be sent");
        assert_eq!(waiting.corrections[0].n, 1);
        assert_eq!(send_due(&dir, Some(&url), &http, t0 + SEND_EVERY + 3600), Sent::NotDue, "no retry within a day");

        // Interrupted or failed: the very same batch, same id, nothing merged into it.
        assert_eq!(send_due(&dir, Some("http://127.0.0.1:1/x"), &http, t0 + SEND_EVERY + RETRY_EVERY), Sent::Failed);
        let (url, t) = mock(204, 1);
        let at = t0 + SEND_EVERY + 2 * RETRY_EVERY;
        assert_eq!(send_due(&dir, Some(&url), &http, at), Sent::Sent(2));
        let (head, body) = t.join().unwrap().remove(0);
        assert!(head.starts_with("POST /v1/improve "), "{head}");
        assert!(head.contains("Content-Encoding: gzip") && head.contains("Content-Type: application/json"), "{head}");
        assert_eq!(body, first, "resent byte for byte");
        assert!(!dir.join(SENDING).exists());
        // The waiting counts go next week, under a new batch id.
        assert_eq!(send_due(&dir, Some(&url), &http, at + 2 * RETRY_EVERY), Sent::NotDue);
        let (url, t) = mock(200, 1);
        assert_eq!(send_due(&dir, Some(&url), &http, at + SEND_EVERY), Sent::Sent(2));
        let later = unpack(&t.join().unwrap().remove(0).1);
        assert_ne!(later.batch, sealed.batch);
        assert_eq!(later.corrections[0].n, 1);
        assert!(preview(&dir, at + SEND_EVERY).0.is_empty());
        clear(&dir).unwrap();
        assert_eq!(send_due(&dir, Some(&url), &http, at + 3 * SEND_EVERY), Sent::Empty);
        assert!(!dir.exists(), "nothing recreated after a delete");
    }

    /// One failed send, then a new count waiting: (sealed batch, t of the failure).
    fn failed_once(dir: &Path, http: &dyn Http) -> (Payload, u64) {
        let t0 = 1_000_000;
        add(dir, &one_obs(), t0).unwrap();
        let (url, t) = mock(503, 1);
        assert_eq!(send_due(dir, Some(&url), http, t0 + SEND_EVERY), Sent::Failed);
        let sealed = unpack(&t.join().unwrap().remove(0).1);
        add(dir, &one_obs(), t0 + SEND_EVERY + 60).unwrap();
        add(dir, &one_obs(), t0 + SEND_EVERY + 60).unwrap();
        (sealed, t0 + SEND_EVERY)
    }

    #[test]
    fn a_refused_batch_is_dropped_and_newer_counts_go_next() {
        let dir = tmp("refused");
        let http = crate::http::Client::loopback_for_tests();
        let (sealed, at) = failed_once(&dir, &http);
        let (url, t) = mock(400, 1);
        assert_eq!(send_due(&dir, Some(&url), &http, at + RETRY_EVERY), Sent::Rejected);
        assert_eq!(unpack(&t.join().unwrap().remove(0).1), sealed);
        assert!(!dir.join(SENDING).exists(), "a 4xx is permanent: the batch is dropped");
        // The new counts are untouched and sealed next time, under a new id.
        let (next, _, _) = preview(&dir, at + RETRY_EVERY);
        assert_eq!((next.batch.as_deref(), next.corrections[0].n), (None, 2));
        let (url, t) = mock(204, 1);
        assert_eq!(send_due(&dir, Some(&url), &http, at + 2 * RETRY_EVERY), Sent::Sent(2));
        let later = unpack(&t.join().unwrap().remove(0).1);
        assert_ne!(later.batch, sealed.batch);
        assert_eq!(later.corrections[0].n, 2);
        // A 5xx is not permanent: tested with the weekly sender above.
        clear(&dir).unwrap();
    }

    #[test]
    fn a_batch_unsent_for_a_week_is_dropped() {
        let dir = tmp("stale");
        let http = crate::http::Client::loopback_for_tests();
        let (sealed, at) = failed_once(&dir, &http);
        // Still within the week: the preview shows the sealed batch.
        assert_eq!(preview(&dir, at + MAX_SEALED_AGE - 1).0, sealed);
        let sealed_file: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join(SENDING)).unwrap()).unwrap();
        assert_eq!(sealed_file["sealed_at"], at, "kept on the PC, never posted");
        // A week on: dropped; only the newer counts are sealed and sent.
        let (url, t) = mock(204, 1);
        assert_eq!(send_due(&dir, Some(&url), &http, at + MAX_SEALED_AGE), Sent::Sent(2));
        let got = unpack(&t.join().unwrap().remove(0).1);
        assert_ne!(got.batch, sealed.batch);
        assert_eq!(got.corrections[0].n, 2);
        assert!(!dir.join(SENDING).exists() && !dir.join(PENDING).exists());
        clear(&dir).unwrap();
    }

    #[test]
    fn a_crash_after_sealing_resends_that_batch() {
        let dir = tmp("crash");
        add(&dir, &one_obs(), 0).unwrap();
        let sealed = {
            let _g = lock();
            seal(&dir, SEND_EVERY).unwrap()
        };
        assert!(!dir.join(PENDING).exists());
        let http = crate::http::Client::loopback_for_tests();
        let (url, t) = mock(204, 1);
        assert_eq!(send_due(&dir, Some(&url), &http, SEND_EVERY), Sent::Sent(2));
        assert_eq!(unpack(&t.join().unwrap().remove(0).1), sealed);
        clear(&dir).unwrap();
    }

    #[test]
    fn an_upload_is_at_most_256_kib() {
        // Keys that compress poorly; what does not fit stays pending.
        let chars: Vec<char> = "0123456789٠١٢٣٤٥٦٧٨٩abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ".chars().collect();
        let mut p = Payload::empty();
        let mut s = 12345u32;
        let mut next = || {
            s = s.wrapping_mul(1103515245).wrapping_add(12345);
            chars[(s >> 8) as usize % chars.len()]
        };
        while p.confusions.len() < MAX_KEYS {
            let (a, b) = (next(), next());
            if a != b {
                p.count_confusion(Confusion {
                    app: app(),
                    readers: vec!["text-layer".into()],
                    script: Script::Western,
                    kind: Kind::Amount,
                    read: a,
                    fixed: b,
                    n: 1,
                });
            }
        }
        let (fits, rest) = fit(p.clone());
        assert!(body(&fits).len() <= MAX_UPLOAD);
        assert_eq!(fits.confusions.len() + rest.confusions.len(), p.confusions.len());
    }
}
