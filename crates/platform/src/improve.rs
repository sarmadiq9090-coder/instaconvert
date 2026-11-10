//! "Help improve InstaConvert" (Level 1 learning): opt-in, off by default, anonymous
//! error statistics. Parent process only: the worker never builds, reads or sends these.
//!
//! - [`derive`] turns a value the user corrected into [`Record`]s (`instaconvert/improve@1`):
//!   a strict allowlist of enums, single-character confusion pairs and the app version.
//!   Never an amount, a whole string, a name, an account number, a file name, a path, a time
//!   or any device or install id.
//! - [`append`] keeps them in `<data>\improve\queue.jsonl`, at most [`MAX_QUEUE`] bytes,
//!   oldest dropped. [`clear`] deletes the folder (the setting switched off, or the user asked).
//! - [`send_due`] posts the queue, gzip-compressed and at most [`MAX_UPLOAD`] bytes, at most
//!   once per [`SEND_EVERY`], with failed attempts no more than once per [`RETRY_EVERY`], and
//!   only to [`ENDPOINT`], which ships empty: nothing is ever sent until a receiver exists.
//!   A failed send keeps the queue.
//!
//! The data folder is not only ours (a packaged worker can reach it), so every line read
//! back is parsed strictly and checked again ([`Record::valid`]); anything else is dropped.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use model::{Document, FixBy, Role, Shape, Target, Value};
use serde::{Deserialize, Serialize};

use crate::http::{Header, Http, Method, Request};

pub const SCHEMA: &str = "instaconvert/improve@1";
/// Where statistics go. Empty: no receiver exists yet, so nothing is ever sent.
pub const ENDPOINT: &str = "";
/// Largest queue file kept (oldest records dropped first).
pub const MAX_QUEUE: u64 = 1024 * 1024;
/// Largest compressed upload.
pub const MAX_UPLOAD: usize = 256 * 1024;
/// Confusion pairs kept per record.
pub const MAX_PAIRS: usize = 8;
/// Readers named per record.
pub const MAX_READERS: usize = 4;
/// Strings longer than this are not aligned (no pairs).
const MAX_ALIGN: usize = 64;
/// Successful sends: at most one per week.
pub const SEND_EVERY: u64 = 7 * 24 * 3600;
/// Attempts (failed or not): at most one per day.
pub const RETRY_EVERY: u64 = 24 * 3600;
/// Readers the pipeline itself names (the OCR and online readers are `model::ENGINES`).
const PIPELINE_READERS: &[&str] = &["text-layer", "text-layer-ink"];

const QUEUE: &str = "queue.jsonl";
const SENDING: &str = "sending.jsonl";
const STATE: &str = "state.json";

/// Every file operation on the queue folder, so that a send in flight and a new record or a
/// delete never interleave.
static LOCK: Mutex<()> = Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// The configured receiver, if any.
pub fn endpoint() -> Option<&'static str> {
    Some(ENDPOINT).filter(|e| !e.is_empty())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Script {
    ArabicIndic,
    Western,
    Latin,
    Arabic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Amount,
    Date,
    Serial,
    TextToken,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Layout {
    Statement,
    Ledger,
    Invoice,
    Table,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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

/// One corrected value, anonymously. Every field is an enum, a bucket, a known reader id,
/// the app version or a single character.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub schema: String,
    pub app: String,
    pub readers: Vec<String>,
    pub script: Script,
    pub kind: Kind,
    /// (read, corrected), one character each, sorted (their order in the value is not kept).
    pub pairs: Vec<(char, char)>,
    pub layout: Layout,
    pub cols: Cols,
    pub pages: Pages,
}

/// What is posted: `{schema, records}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Payload {
    pub schema: String,
    pub records: Vec<Record>,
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

impl Record {
    /// The checks a record read back from disk must pass before it is shown or sent.
    pub fn valid(&self) -> bool {
        self.schema == SCHEMA
            && self.app == env!("CARGO_PKG_VERSION")
            && self.readers.len() <= MAX_READERS
            && self.readers.iter().all(|r| known_reader(r))
            && self.readers.windows(2).all(|w| w[0] < w[1])
            && self.pairs.len() <= MAX_PAIRS
            && self.pairs.iter().all(|(a, b)| a != b && pair_char(*a) && pair_char(*b))
            && self.pairs.windows(2).all(|w| w[0] <= w[1])
    }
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

/// Single-character substitutions between what was read and what the user kept, from a
/// minimal edit alignment. None when the strings are long, or when so much changed that
/// this is a different value rather than a misreading (its pairs would spell it out).
pub fn confusions(read: &str, fixed: &str) -> Vec<(char, char)> {
    let a: Vec<char> = read.chars().collect();
    let b: Vec<char> = fixed.chars().collect();
    if a.is_empty() || b.is_empty() || a.len() > MAX_ALIGN || b.len() > MAX_ALIGN {
        return Vec::new();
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
    let (mut i, mut j) = (n, m);
    let mut subs = Vec::new();
    while i > 0 && j > 0 {
        if d[i][j] == d[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]) {
            if a[i - 1] != b[j - 1] {
                subs.push((a[i - 1], b[j - 1]));
            }
            i -= 1;
            j -= 1;
        } else if d[i][j] == d[i - 1][j] + 1 {
            i -= 1;
        } else {
            j -= 1;
        }
    }
    if subs.len() > (n.min(m) / 2).max(1) {
        return Vec::new();
    }
    let mut pairs: Vec<(char, char)> = subs.into_iter().filter(|(x, y)| pair_char(*x) && pair_char(*y)).collect();
    pairs.sort_unstable();
    pairs.truncate(MAX_PAIRS);
    pairs
}

/// Records for the given flags' fixes (a suggestion accepted, a value edited). A flag whose
/// target has no fix, or whose fix keeps the text that was read, gives none.
pub fn derive(doc: &Document, flag_ids: &[String]) -> Vec<Record> {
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
        out.push(Record {
            schema: SCHEMA.into(),
            app: env!("CARGO_PKG_VERSION").into(),
            readers,
            script,
            kind: kind_of(role, &fix.value),
            pairs: confusions(&fix.original, &fix.raw),
            layout,
            cols,
            pages,
        });
    }
    out
}

fn line(r: &Record) -> Option<String> {
    serde_json::to_string(r).ok()
}

/// The valid records of a queue file (anything else on a line is dropped).
fn read_lines(p: &Path) -> Vec<Record> {
    let Some(b) = crate::data::read_capped(p, MAX_QUEUE) else { return Vec::new() };
    String::from_utf8_lossy(&b).lines().filter_map(|l| serde_json::from_str::<Record>(l).ok()).filter(Record::valid).collect()
}

/// Write `records` as the queue, keeping the newest that fit in [`MAX_QUEUE`].
fn write_queue(dir: &Path, records: &[Record]) -> std::io::Result<()> {
    let lines: Vec<String> = records.iter().filter_map(line).collect();
    let mut total = 0u64;
    let mut start = lines.len();
    // Each line with its newline.
    let size = |l: &String| l.len() as u64 + 1;
    while start > 0 && total + size(&lines[start - 1]) <= MAX_QUEUE {
        start -= 1;
        total += size(&lines[start]);
    }
    let p = dir.join(QUEUE);
    if start == lines.len() {
        return match std::fs::remove_file(&p) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let tmp = dir.join("queue.jsonl.tmp");
    let mut f = std::fs::File::create(&tmp)?;
    for l in &lines[start..] {
        f.write_all(l.as_bytes())?;
        f.write_all(b"\n")?;
    }
    f.sync_all()?;
    drop(f);
    std::fs::rename(tmp, p)
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
struct SendState {
    /// Unix seconds of the last successful send (or of the first record, so the first send
    /// waits a week too).
    last_sent: u64,
    /// Unix seconds of the last attempt.
    last_attempt: u64,
}

fn load_state(dir: &Path) -> Option<SendState> {
    crate::data::read_capped(&dir.join(STATE), 4096).and_then(|b| serde_json::from_slice(&b).ok())
}

fn save_state(dir: &Path, s: SendState) -> std::io::Result<()> {
    let tmp = dir.join("state.json.tmp");
    std::fs::write(&tmp, serde_json::to_vec(&s).unwrap_or_default())?;
    std::fs::rename(tmp, dir.join(STATE))
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Add records to the queue in `dir` (created when needed). The caller has checked that the
/// setting is on, and holds it so that a switch to off cannot come in between.
pub fn append(dir: &Path, records: &[Record], now: u64) -> std::io::Result<()> {
    let records: Vec<&Record> = records.iter().filter(|r| r.valid()).collect();
    if records.is_empty() {
        return Ok(());
    }
    let _g = lock();
    std::fs::create_dir_all(dir)?;
    if load_state(dir).is_none() {
        save_state(dir, SendState { last_sent: now, last_attempt: 0 })?;
    }
    let p = dir.join(QUEUE);
    let add: String = records.iter().filter_map(|r| line(r)).map(|l| l + "\n").collect();
    let size = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
    if size + add.len() as u64 <= MAX_QUEUE {
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&p)?;
        return f.write_all(add.as_bytes());
    }
    let mut all = read_lines(&p);
    all.extend(records.into_iter().cloned());
    write_queue(dir, &all)
}

/// Delete everything kept for statistics (queue, a send in progress, the schedule).
pub fn clear(dir: &Path) -> std::io::Result<()> {
    let _g = lock();
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Every queued record, oldest first (a send in progress included).
pub fn queued(dir: &Path) -> Vec<Record> {
    let _g = lock();
    let mut v = read_lines(&dir.join(SENDING));
    v.extend(read_lines(&dir.join(QUEUE)));
    v
}

fn gzip(b: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    let _ = e.write_all(b);
    e.finish().unwrap_or_default()
}

fn payload_json(records: &[Record]) -> Vec<u8> {
    serde_json::to_vec(&Payload { schema: SCHEMA.into(), records: records.to_vec() }).unwrap_or_default()
}

/// The next upload: the oldest records whose compressed payload fits [`MAX_UPLOAD`].
/// Returns (payload, gzip bytes, how many records).
pub fn batch(records: &[Record]) -> (Payload, Vec<u8>, usize) {
    let fits = |k: usize| gzip(&payload_json(&records[..k])).len() <= MAX_UPLOAD;
    // The largest prefix that fits (the compressed size grows with the prefix).
    let (mut lo, mut hi) = (0usize, records.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fits(mid) { lo = mid } else { hi = mid - 1 }
    }
    let best = gzip(&payload_json(&records[..lo]));
    (Payload { schema: SCHEMA.into(), records: records[..lo].to_vec() }, best, lo)
}

/// Exactly what the next send would post.
pub fn preview(dir: &Path) -> (Payload, usize) {
    let (p, z, _) = batch(&queued(dir));
    (p, z.len())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sent {
    /// No receiver configured.
    NoEndpoint,
    /// Not yet: the last send was less than a week ago, or the last attempt less than a day.
    NotDue,
    Empty,
    /// Posted and cleared this many records.
    Sent(usize),
    /// The receiver did not take it; the queue is kept.
    Failed,
}

/// Send the queue if it is due. The caller has checked the setting; `endpoint` is
/// [`endpoint`] in the app and a local mock server in tests.
pub fn send_due(dir: &Path, endpoint: Option<&str>, http: &dyn Http, now: u64) -> Sent {
    let Some(url) = endpoint else { return Sent::NoEndpoint };
    let records = {
        let _g = lock();
        let Some(mut st) = load_state(dir) else { return Sent::Empty };
        if now < st.last_sent.saturating_add(SEND_EVERY) || now < st.last_attempt.saturating_add(RETRY_EVERY) {
            return Sent::NotDue;
        }
        // What was queued moves aside: new records go to a fresh queue meanwhile.
        let mut all = read_lines(&dir.join(SENDING));
        all.extend(read_lines(&dir.join(QUEUE)));
        if all.is_empty() {
            return Sent::Empty;
        }
        let lines: String = all.iter().filter_map(line).map(|l| l + "\n").collect();
        if std::fs::write(dir.join(SENDING), lines).is_err() {
            return Sent::Failed;
        }
        if let Err(e) = std::fs::remove_file(dir.join(QUEUE))
            && e.kind() != std::io::ErrorKind::NotFound
        {
            let _ = std::fs::remove_file(dir.join(SENDING));
            return Sent::Failed;
        }
        st.last_attempt = now;
        if save_state(dir, st).is_err() {
            return Sent::Failed;
        }
        all
    };
    let (_, body, n) = batch(&records);
    let no = || false;
    let ok = n > 0
        && http
            .send(&Request {
                method: Method::Post,
                url: url.to_string(),
                headers: vec![("Content-Type", Header::Plain("application/json")), ("Content-Encoding", Header::Plain("gzip"))],
                body: &body,
                max_response: 4096,
                cancelled: &no,
            })
            .is_ok_and(|r| (200..300).contains(&r.status));
    let _g = lock();
    // Switched off (or deleted) while sending: nothing is put back.
    if !dir.join(SENDING).exists() {
        return if ok { Sent::Sent(n) } else { Sent::Failed };
    }
    let mut keep: Vec<Record> = if ok { records[n..].to_vec() } else { records };
    keep.extend(read_lines(&dir.join(QUEUE)));
    let _ = write_queue(dir, &keep);
    let _ = std::fs::remove_file(dir.join(SENDING));
    if ok {
        let st = load_state(dir).unwrap_or_default();
        let _ = save_state(dir, SendState { last_sent: now, ..st });
        Sent::Sent(n)
    } else {
        Sent::Failed
    }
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

    /// The values left once keys and allowlisted enum values are taken out.
    fn free_text(v: &serde_json::Value) -> String {
        const KEYS: [&str; 9] = ["schema", "app", "readers", "script", "kind", "pairs", "layout", "cols", "pages"];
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
        for k in o.keys() {
            assert!(KEYS.contains(&k.as_str()), "key not allowlisted: {k}");
        }
        assert_eq!(o.len(), KEYS.len());
        assert_eq!(o["schema"], SCHEMA);
        assert_eq!(o["app"], env!("CARGO_PKG_VERSION"));
        for k in ["script", "kind", "layout", "cols", "pages"] {
            assert!(ENUMS.contains(&o[k].as_str().unwrap()), "{k}: {}", o[k]);
        }
        let mut rest = String::new();
        for r in o["readers"].as_array().unwrap() {
            assert!(known_reader(r.as_str().unwrap()));
        }
        for p in o["pairs"].as_array().unwrap() {
            let p = p.as_array().unwrap();
            assert_eq!(p.len(), 2);
            for c in p {
                assert_eq!(c.as_str().unwrap().chars().count(), 1, "a pair is one character each");
                // Each character on its own, so no two of them ever form a sequence.
                rest.push_str(c.as_str().unwrap());
                rest.push(' ');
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
    fn a_statement_fix_gives_an_anonymous_record() {
        let mut d = statement();
        // ٨,٤٥٠.٠٠ read where the statement says ٣,٤٥٠.٠٠; 1,250.00 corrected to 1,750.00.
        fix(&mut d, 0, 3, "٣,٤٥٠.٠٠", Value::Money { minor: "345000".into(), scale: 2 }, FixBy::Accepted, "f1");
        fix(&mut d, 1, 4, "1,750.00", Value::Money { minor: "175000".into(), scale: 2 }, FixBy::User, "f2");
        // A name and an account number edited: text tokens, pairs only.
        fix(&mut d, 1, 2, "Transfer ACME TRADING LLC acct 9921004418", Value::Text { s: "x".into() }, FixBy::User, "f3");
        let recs = derive(&d, &["f1".into(), "f2".into(), "f3".into(), "missing".into()]);
        assert_eq!(recs.len(), 3);
        let r = &recs[0];
        assert_eq!((r.script, r.kind, r.layout, r.cols, r.pages), (Script::ArabicIndic, Kind::Amount, Layout::Statement, Cols::Some, Pages::Few));
        assert_eq!(r.pairs, vec![('٨', '٣')]);
        assert_eq!(r.readers, vec!["text-layer".to_string()], "a reader id that is not a known reader is dropped");
        assert_eq!((recs[1].script, recs[1].pairs.clone()), (Script::Western, vec![('2', '7')]));
        assert_eq!((recs[2].kind, recs[2].pairs.clone()), (Kind::TextToken, vec![('7', '8')]));
        let all = serde_json::to_string(&recs).unwrap();
        for leak in ["8,450", "٨,٤٥٠", "٤٥٠", "123", "١٢٣", "9921", "4417", "ACME", "النخيل", "statement-jan", "Users", "2026", "٢٠٢٦", "345000"]
        {
            assert!(!all.contains(leak), "leaked {leak}: {all}");
        }
        for r in &recs {
            let v = serde_json::to_value(r).unwrap();
            let rest = free_text(&v);
            assert!(runs(&rest, |c| c.is_numeric()) <= 1, "{rest}");
            assert!(runs(&rest, |c| c.is_alphabetic()) <= 1, "{rest}");
            assert!(r.valid());
        }
    }

    #[test]
    fn a_rewrite_is_not_a_misreading() {
        // A whole different value: its pairs would spell it out, so there are none.
        assert!(confusions("1,250.00", "9,876.54").is_empty());
        assert!(confusions(&"1".repeat(65), &"7".repeat(65)).is_empty());
        assert_eq!(confusions("٨", "٣"), vec![('٨', '٣')]);
        // Insertions and deletions are not pairs; neither are characters outside the set.
        assert!(confusions("1250", "12500").is_empty());
        assert!(confusions("a€b", "a$b").is_empty());
        // At most eight pairs, sorted.
        let p = confusions("12345678901234567890", "92345678101234567891");
        assert!(p.len() <= MAX_PAIRS && p.windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn nothing_for_a_kept_or_unchanged_value() {
        let mut d = statement();
        fix(&mut d, 0, 3, "٨,٤٥٠.٠٠", Value::Money { minor: "845000".into(), scale: 2 }, FixBy::User, "f1");
        let mut f = Flag::new("numbers", "x").at(&model::CellRef::new("t0", "r1", "cr"));
        f.id = "f2".into();
        d.flags.push(f);
        assert!(derive(&d, &["f1".into(), "f2".into()]).is_empty());
    }

    #[test]
    fn the_queue_is_capped_and_read_back_strictly() {
        let dir = tmp("cap");
        let mut d = statement();
        fix(&mut d, 0, 3, "٣,٤٥٠.٠٠", Value::Money { minor: "345000".into(), scale: 2 }, FixBy::Accepted, "f1");
        let rec = derive(&d, &["f1".into()]).remove(0);
        append(&dir, std::slice::from_ref(&rec), 1000).unwrap();
        // Planted lines (unknown key, bad pair, long pair, other version) are never read back.
        let mut planted = std::fs::OpenOptions::new().append(true).open(dir.join(QUEUE)).unwrap();
        let mut bad = serde_json::to_value(&rec).unwrap();
        bad["amount"] = "8450".into();
        writeln!(planted, "{bad}").unwrap();
        let mut bad = serde_json::to_value(&rec).unwrap();
        bad["pairs"] = serde_json::json!([["84", "34"]]);
        writeln!(planted, "{bad}").unwrap();
        let mut bad = serde_json::to_value(&rec).unwrap();
        bad["app"] = "9.9.9".into();
        writeln!(planted, "{bad}\nnot json").unwrap();
        drop(planted);
        assert_eq!(queued(&dir), vec![rec.clone()]);
        // Past the cap the oldest go first.
        let one = line(&rec).unwrap().len() as u64 + 1;
        let many = vec![rec.clone(); (MAX_QUEUE / one) as usize + 50];
        append(&dir, &many, 1000).unwrap();
        let size = std::fs::metadata(dir.join(QUEUE)).unwrap().len();
        assert!(size <= MAX_QUEUE, "{size}");
        assert_eq!(queued(&dir).len() as u64, MAX_QUEUE / one);
        clear(&dir).unwrap();
        assert!(!dir.exists());
        assert!(queued(&dir).is_empty());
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

    #[test]
    fn the_sender_posts_weekly_keeps_the_queue_on_failure_and_never_without_an_endpoint() {
        assert_eq!(endpoint(), None, "the app ships with no receiver");
        let dir = tmp("send");
        let mut d = statement();
        fix(&mut d, 0, 3, "٣,٤٥٠.٠٠", Value::Money { minor: "345000".into(), scale: 2 }, FixBy::Accepted, "f1");
        let rec = derive(&d, &["f1".into()]).remove(0);
        let http = crate::http::Client::loopback_for_tests();
        let t0 = 1_000_000;
        append(&dir, &[rec.clone(), rec.clone()], t0).unwrap();
        assert_eq!(send_due(&dir, None, &http, t0 + SEND_EVERY), Sent::NoEndpoint);
        // The first send waits a week after the first record.
        assert_eq!(send_due(&dir, Some("http://127.0.0.1:1/x"), &http, t0 + 10), Sent::NotDue);

        // A failed send keeps everything and waits a day.
        let (url, t) = mock(503, 1);
        assert_eq!(send_due(&dir, Some(&url), &http, t0 + SEND_EVERY), Sent::Failed);
        t.join().unwrap();
        assert_eq!(queued(&dir).len(), 2);
        assert!(!dir.join(SENDING).exists());
        assert_eq!(send_due(&dir, Some(&url), &http, t0 + SEND_EVERY + 3600), Sent::NotDue, "no retry within a day");
        // An unreachable receiver is a failure too.
        assert_eq!(send_due(&dir, Some("http://127.0.0.1:1/x"), &http, t0 + SEND_EVERY + RETRY_EVERY), Sent::Failed);
        assert_eq!(queued(&dir).len(), 2);

        // Accepted: gzip JSON of exactly the preview, then the queue is empty.
        let (preview_payload, preview_bytes) = preview(&dir);
        let (url, t) = mock(204, 1);
        let at = t0 + SEND_EVERY + 2 * RETRY_EVERY;
        assert_eq!(send_due(&dir, Some(&url), &http, at), Sent::Sent(2));
        let got = t.join().unwrap();
        let (head, body) = &got[0];
        assert!(head.starts_with("POST /v1/improve "), "{head}");
        assert!(head.contains("Content-Encoding: gzip") && head.contains("Content-Type: application/json"), "{head}");
        assert_eq!(body.len(), preview_bytes);
        let mut json = Vec::new();
        flate2::read::GzDecoder::new(&body[..]).read_to_end(&mut json).unwrap();
        let sent: Payload = serde_json::from_slice(&json).unwrap();
        assert_eq!(sent, preview_payload);
        assert_eq!(sent.records, vec![rec.clone(), rec.clone()]);
        assert!(queued(&dir).is_empty());
        // Not again within the week.
        append(&dir, std::slice::from_ref(&rec), at).unwrap();
        assert_eq!(send_due(&dir, Some(&url), &http, at + 2 * RETRY_EVERY), Sent::NotDue);
        clear(&dir).unwrap();
        assert_eq!(send_due(&dir, Some(&url), &http, at + 2 * SEND_EVERY), Sent::Empty);
        assert!(!dir.exists(), "nothing recreated after a delete");
    }

    #[test]
    fn an_upload_is_at_most_256_kib() {
        // Records that compress poorly: every reader and pair mix.
        let chars: Vec<char> = "0123456789٠١٢٣٤٥٦٧٨٩abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ".chars().collect();
        let mut s = 12345u32;
        let mut next = || {
            s = s.wrapping_mul(1103515245).wrapping_add(12345);
            chars[(s >> 8) as usize % chars.len()]
        };
        let recs: Vec<Record> = (0..20000)
            .map(|_| {
                let mut pairs: Vec<(char, char)> = (0..MAX_PAIRS).map(|_| (next(), next())).filter(|(a, b)| a != b).collect();
                pairs.sort_unstable();
                Record {
                    schema: SCHEMA.into(),
                    app: env!("CARGO_PKG_VERSION").into(),
                    readers: vec!["text-layer".into()],
                    script: Script::Western,
                    kind: Kind::Amount,
                    pairs,
                    layout: Layout::Ledger,
                    cols: Cols::Few,
                    pages: Pages::One,
                }
            })
            .collect();
        let (p, z, n) = batch(&recs);
        assert!(z.len() <= MAX_UPLOAD && n > 0 && n < recs.len(), "{} bytes for {n}", z.len());
        assert_eq!(p.records.len(), n);
        let (_, z2, n2) = batch(&recs[..n]);
        assert_eq!((z2.len(), n2), (z.len(), n));
    }
}
