//! Layouts learned on this PC from the user's own corrections (owner decision,
//! 2026-11-04: "learn from the user's corrections, on-device only").
//!
//! - [`learn`] turns a reviewed document into one template per table: column roles,
//!   the printed headers (anchors), direction, mirrored flag, date order, currency and a
//!   per-column history of confused characters (from accepted/edited fixes: "٢>٣").
//!   NO amounts, dates, names or any other value is stored.
//! - [`Store`] keeps them as JSON files in a folder the app gives
//!   (`%LOCALAPPDATA%\InstaConvert\templates`), with export/import of single files the
//!   user picks, and reset. Nothing here touches the network.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use model::{Calendar, Dir, Document, FixBy, RowKind, Table, Value};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{ColumnTemplate, DateOrder, TEMPLATE_SCHEMA, Template, norm};

/// An exported template file is small; anything bigger is not ours.
pub const MAX_FILE_BYTES: usize = 64 * 1024;
const MAX_COLUMNS: usize = 40;
const MAX_HEADERS: usize = 16;
const MAX_TEXT: usize = 80;
/// Confused-character pairs kept per column (the most frequent).
pub const MAX_CONFUSABLES: usize = 32;

/// Shown in a flag's text instead of the hex id: the layout has no other name.
const LEARNED_NAME_AR: &str = "تخطيطك المحفوظ";
const LEARNED_NAME_EN: &str = "your saved layout";

/// The fingerprint of a layout: direction + (role, folded header) per column. Two
/// statements of the same layout share it whatever their values.
pub fn fingerprint(table: &Table) -> String {
    fingerprint_of(table.dir, table.columns.iter().map(|c| (c.role, c.header.as_deref().map(norm).unwrap_or_default())))
}

/// The same fingerprint computed from a template's own content (its first header per
/// column), so an id can never be chosen by a file.
pub fn template_fingerprint(t: &Template) -> String {
    fingerprint_of(t.dir, t.columns.iter().map(|c| (c.role, c.headers.first().cloned().unwrap_or_default())))
}

fn fingerprint_of(dir: Dir, cols: impl Iterator<Item = (model::Role, String)>) -> String {
    let mut h = Sha256::new();
    h.update(if dir == Dir::Rtl { b"rtl" } else { b"ltr" });
    for (role, header) in cols {
        h.update(format!("|{role:?}:{header}").as_bytes());
    }
    let d = h.finalize();
    format!("u-{}", d.iter().take(8).map(|b| format!("{b:02x}")).collect::<String>())
}

/// Keep at most [`MAX_CONFUSABLES`] pairs per column: the most frequent (ties: by pair).
fn cap_confusables(m: &mut BTreeMap<String, u32>) {
    if m.len() <= MAX_CONFUSABLES {
        return;
    }
    let mut v: Vec<(String, u32)> = std::mem::take(m).into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    v.truncate(MAX_CONFUSABLES);
    m.extend(v);
}

/// Character pairs the reader confused, from a fix ("٢٥٠" fixed to "٣٥٠" → "٢>٣").
/// Only when both texts have the same length and differ in at most two digit positions.
fn confused_pairs(original: &str, fixed: &str) -> Vec<String> {
    let a: Vec<char> = original.chars().filter(|c| !c.is_whitespace()).collect();
    let b: Vec<char> = fixed.chars().filter(|c| !c.is_whitespace()).collect();
    if a.len() != b.len() {
        return Vec::new();
    }
    let diffs: Vec<(char, char)> = a.iter().zip(&b).filter(|(x, y)| x != y).map(|(x, y)| (*x, *y)).collect();
    let digitish = |c: char| numparse::digit_value(c).is_some() || matches!(c, '.' | ',' | '٫' | '٬');
    if diffs.is_empty() || diffs.len() > 2 || !diffs.iter().all(|(x, y)| digitish(*x) && digitish(*y)) {
        return Vec::new();
    }
    diffs.iter().map(|(x, y)| format!("{x}>{y}")).collect()
}

fn date_order_of(table: &Table) -> DateOrder {
    let Some(col) = table.column(model::Role::Date) else { return DateOrder::Dmy };
    for r in table.rows.iter().filter(|r| r.kind == RowKind::Data) {
        let Some(c) = r.cell(&col.key) else { continue };
        let raw = model::walk::display_text(c).trim();
        let parts: Vec<&str> = raw.split(['/', '-', '.']).collect();
        if parts.first().is_some_and(|p| p.chars().count() == 4) {
            return DateOrder::Ymd;
        }
        if let Some(Value::Date { iso, cal: Calendar::Gregorian }) = c.effective()
            && parts.len() == 3
        {
            // The printed first number is the day: d/m/y.
            let day = iso.rsplit('-').next().unwrap_or("").trim_start_matches('0').to_string();
            let first: String = parts[0].chars().filter_map(|ch| numparse::digit_value(ch).map(|(d, _)| char::from(b'0' + d))).collect();
            if first.trim_start_matches('0') == day && parts[0] != parts[1] {
                return DateOrder::Dmy;
            }
            return DateOrder::Mdy;
        }
    }
    DateOrder::Dmy
}

/// A printed header with a digit may be a data row read as a header: an amount or a date.
fn may_be_a_value(header: &str) -> bool {
    header.chars().any(|c| numparse::digit_value(c).is_some())
}

/// One template per table that has at least two printed headers. Uses only layout
/// facts and the user's decisions; never a value. Nothing from a document with an open
/// flag (it is not reviewed yet), nor from a table whose headers may hold values.
pub fn learn(doc: &Document) -> Vec<Template> {
    let mut out = Vec::new();
    if doc.flags.iter().any(model::Flag::is_open) {
        return out;
    }
    for t in &doc.tables {
        if t.columns.iter().filter(|c| c.header.is_some()).count() < 2 || t.columns.iter().filter_map(|c| c.header.as_deref()).any(may_be_a_value) {
            continue;
        }
        let mut columns: Vec<ColumnTemplate> = t
            .columns
            .iter()
            .map(|c| ColumnTemplate {
                role: c.role,
                headers: c.header.as_deref().map(norm).into_iter().filter(|h| !h.is_empty()).collect(),
                confusables: BTreeMap::new(),
            })
            .collect();
        for r in &t.rows {
            for (ci, c) in t.columns.iter().enumerate() {
                let Some(fix) = r.cell(&c.key).and_then(|x| x.fix.as_ref()) else { continue };
                if !matches!(fix.by, FixBy::Accepted | FixBy::User) {
                    continue;
                }
                for p in confused_pairs(&fix.original, &fix.raw) {
                    let n = columns[ci].confusables.entry(p).or_insert(0);
                    *n = n.saturating_add(1);
                }
            }
        }
        for c in &mut columns {
            cap_confusables(&mut c.confusables);
        }
        out.push(Template {
            id: fingerprint(t),
            name_ar: LEARNED_NAME_AR.into(),
            name_en: LEARNED_NAME_EN.into(),
            dir: t.dir,
            shape: Some(t.shape),
            date_order: date_order_of(t),
            currency: t.columns.iter().find_map(|c| c.cur.clone()),
            anchors: Vec::new(),
            columns,
            mirrored: t.mirrored,
            last_used: 0,
            imported: false,
        });
    }
    out
}

/// Merge a newer learning of the same layout into a stored one.
fn merge(old: &mut Template, new: Template) {
    for (o, n) in old.columns.iter_mut().zip(new.columns) {
        o.role = n.role;
        for h in n.headers {
            if !o.headers.contains(&h) && o.headers.len() < MAX_HEADERS {
                o.headers.push(h);
            }
        }
        for (k, v) in n.confusables {
            let c = o.confusables.entry(k).or_insert(0);
            *c = c.saturating_add(v);
        }
        // Never grow past the cap (a full column used to make every later save fail).
        cap_confusables(&mut o.confusables);
    }
    old.dir = new.dir;
    old.last_used = old.last_used.max(new.last_used);
    // Learned on this PC: no longer just someone else's file.
    old.imported &= new.imported;
    old.mirrored |= new.mirrored;
    old.date_order = new.date_order;
    if new.currency.is_some() {
        old.currency = new.currency;
    }
}

/// An imported file's counts are someone else's history: at most this much each.
pub const IMPORT_MAX_COUNT: u32 = 3;

/// Merge an imported layout into the user's own: only what the user's lacks.
fn merge_import(mine: &mut Template, theirs: Template) {
    for (o, n) in mine.columns.iter_mut().zip(theirs.columns) {
        for h in n.headers {
            if !o.headers.contains(&h) && o.headers.len() < MAX_HEADERS {
                o.headers.push(h);
            }
        }
        for (k, v) in n.confusables {
            o.confusables.entry(k).or_insert(v.min(IMPORT_MAX_COUNT));
        }
        cap_confusables(&mut o.confusables);
    }
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The exported file: the template plus the schema id.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileV1 {
    schema: String,
    template: Template,
}

#[derive(Debug, PartialEq, Eq)]
pub enum StoreError {
    Io(String),
    /// Not a template file (wrong schema, unknown fields, too big, bad text).
    NotATemplate(String),
    NotFound,
}

/// Learned templates in one folder, one JSON file each (`<id>.json`).
pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn open(dir: impl Into<PathBuf>) -> Result<Self, StoreError> {
        let dir = dir.into();
        std::fs::create_dir_all(&dir).map_err(|e| StoreError::Io(e.to_string()))?;
        Ok(Self { dir })
    }

    fn path(&self, id: &str) -> Option<PathBuf> {
        // Ids are ours ("u-" + hex) or a bundled-style slug: never a path.
        (!id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')).then(|| self.dir.join(format!("{id}.json")))
    }

    pub fn list(&self) -> Vec<Template> {
        let mut v: Vec<Template> = std::fs::read_dir(&self.dir)
            .map(|rd| {
                rd.flatten()
                    .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
                    .filter_map(|e| std::fs::read(e.path()).ok())
                    .filter_map(|b| decode(&b).ok())
                    .collect()
            })
            .unwrap_or_default();
        v.sort_by(|a, b| a.id.cmp(&b.id));
        v
    }

    /// Save (or merge into) the stored template of the same layout. Atomic write. This is
    /// a use of the layout on this PC: `last_used` is set to now.
    pub fn save(&self, mut t: Template) -> Result<Template, StoreError> {
        t.last_used = now();
        self.write(t, merge)
    }

    fn write(&self, t: Template, merge_into: fn(&mut Template, Template)) -> Result<Template, StoreError> {
        let p = self.path(&t.id).ok_or_else(|| StoreError::NotATemplate("id".into()))?;
        let merged = match std::fs::read(&p).ok().and_then(|b| decode(&b).ok()) {
            Some(mut old) => {
                merge_into(&mut old, t);
                old
            }
            None => t,
        };
        let bytes = encode(&merged)?;
        let tmp = p.with_extension("json.tmp");
        std::fs::write(&tmp, bytes).map_err(|e| StoreError::Io(e.to_string()))?;
        std::fs::rename(&tmp, &p).map_err(|e| StoreError::Io(e.to_string()))?;
        Ok(merged)
    }

    /// Learn from a reviewed document and save every layout; returns what was saved.
    pub fn learn_from(&self, doc: &Document) -> Result<Vec<Template>, StoreError> {
        learn(doc).into_iter().map(|t| self.save(t)).collect()
    }

    /// The bytes of a template file for the user to share deliberately.
    pub fn export(&self, id: &str) -> Result<Vec<u8>, StoreError> {
        let p = self.path(id).ok_or(StoreError::NotFound)?;
        let b = std::fs::read(p).map_err(|_| StoreError::NotFound)?;
        encode(&decode(&b)?)
    }

    /// Import a file the user picked: validated, then saved like a learned one.
    /// The id is recomputed from the content: a file cannot name (and so overwrite) one of
    /// the user's own layouts; one with the same layout merges into it like a learning.
    ///
    /// An import never overwrites the user's own values: a matching layout keeps its
    /// roles, direction, date order, currency and counts; the file may only add headers
    /// and confused pairs it lacks, each count capped at [`IMPORT_MAX_COUNT`].
    pub fn import(&self, bytes: &[u8]) -> Result<Template, StoreError> {
        let mut t = decode(bytes)?;
        t.id = template_fingerprint(&t);
        t.last_used = 0;
        t.imported = true;
        for c in &mut t.columns {
            for n in c.confusables.values_mut() {
                *n = (*n).min(IMPORT_MAX_COUNT);
            }
        }
        self.write(t, merge_import)
    }

    pub fn delete(&self, id: &str) -> Result<(), StoreError> {
        let p = self.path(id).ok_or(StoreError::NotFound)?;
        std::fs::remove_file(p).map_err(|_| StoreError::NotFound)
    }

    /// Forget every learned layout (the "reset" button).
    pub fn reset(&self) -> Result<usize, StoreError> {
        let ids: Vec<String> = self.list().into_iter().map(|t| t.id).collect();
        for id in &ids {
            self.delete(id)?;
        }
        Ok(ids.len())
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

pub fn encode(t: &Template) -> Result<Vec<u8>, StoreError> {
    validate(t)?;
    serde_json::to_vec_pretty(&FileV1 { schema: TEMPLATE_SCHEMA.into(), template: t.clone() }).map_err(|e| StoreError::Io(e.to_string()))
}

/// Parse and validate a template file: right schema, no unknown fields, sane sizes, and
/// nothing that looks like a value (headers and anchors are short text; confusables are
/// single-character pairs).
pub fn decode(bytes: &[u8]) -> Result<Template, StoreError> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(StoreError::NotATemplate("too big".into()));
    }
    let f: FileV1 = serde_json::from_slice(bytes).map_err(|e| StoreError::NotATemplate(e.to_string()))?;
    if f.schema != TEMPLATE_SCHEMA {
        return Err(StoreError::NotATemplate(format!("schema {:?}", f.schema)));
    }
    let mut t = f.template;
    for c in &mut t.columns {
        c.headers = c.headers.iter().map(|h| norm(h)).collect();
    }
    validate(&t)?;
    Ok(t)
}

fn validate(t: &Template) -> Result<(), StoreError> {
    let bad = |m: &str| Err(StoreError::NotATemplate(m.into()));
    if t.id.is_empty() || t.id.len() > 64 || !t.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return bad("id");
    }
    if t.columns.is_empty() || t.columns.len() > MAX_COLUMNS || t.anchors.len() > MAX_HEADERS {
        return bad("columns");
    }
    let short = |s: &str| s.chars().count() <= MAX_TEXT && !s.chars().any(char::is_control);
    if ![&t.name_ar, &t.name_en].iter().all(|s| short(s)) || !t.anchors.iter().all(|a| short(a)) {
        return bad("text");
    }
    for c in &t.columns {
        if c.headers.len() > MAX_HEADERS || !c.headers.iter().all(|h| short(h)) {
            return bad("headers");
        }
        // "x>y": one character each side.
        if c.confusables.len() > MAX_CONFUSABLES || !c.confusables.keys().all(|k| k.chars().count() == 3 && k.chars().nth(1) == Some('>')) {
            return bad("confusables");
        }
    }
    if t.currency.as_ref().is_some_and(|c| c.len() > 8 || !c.chars().all(|x| x.is_ascii_alphabetic())) {
        return bad("currency");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::build::{doc, table};
    use model::{Fix, Role, Shape};

    fn reviewed() -> Document {
        let mut t = table(
            "t0",
            Shape::TotalsOnly,
            &[("serial", Role::Serial), ("date", Role::Date), ("details", Role::Details), ("amount", Role::Amount)],
            &[&["1", "03/01/2026", "شركة النور للتجارة", "250,000"], &["2", "15/01/2026", "مستشفى العاصمة", "1,500"]],
        );
        for (c, h) in t.columns.iter_mut().zip(["ت", "التاريخ", "التفاصيل", "المبلغ"]) {
            c.header = Some(h.into());
        }
        t.columns[3].cur = Some("IQD".into());
        t.rows[0].cells[1].value = Some(Value::Date { iso: "2026-01-03".into(), cal: Calendar::Gregorian });
        // The user accepted "350,000" for a misread "250,000" (٢↔٣ style confusion).
        t.rows[0].cells[3].fix = Some(Fix {
            original: "250,000".into(),
            value: Value::Money { minor: "350000".into(), scale: 0 },
            raw: "350,000".into(),
            reason: "tot_suggest".into(),
            by: FixBy::Accepted,
        });
        doc(vec![t])
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ic-tpl-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn learns_layout_not_values() {
        let ts = learn(&reviewed());
        assert_eq!(ts.len(), 1);
        let t = &ts[0];
        assert_eq!(t.columns.iter().map(|c| c.role).collect::<Vec<_>>(), vec![Role::Serial, Role::Date, Role::Details, Role::Amount]);
        assert_eq!(t.columns[3].confusables.get("2>3"), Some(&1));
        assert_eq!((t.date_order, t.currency.as_deref()), (DateOrder::Dmy, Some("IQD")));
        // The id is a hex fingerprint (it could contain "250" by chance): leave it out.
        let json = String::from_utf8(encode(&Template { id: "x".into(), ..t.clone() }).unwrap()).unwrap();
        for value in ["250", "350", "1,500", "2026", "النور", "العاصمة", "03/01"] {
            assert!(!json.contains(value), "a value leaked into the template: {value}\n{json}");
        }
        // Same layout, other values → same fingerprint.
        let mut other = reviewed();
        other.tables[0].rows[1].cells[2].raw = "شركة أخرى".into();
        assert_eq!(learn(&other)[0].id, t.id);
    }

    #[test]
    fn nothing_is_learned_from_an_unreviewed_document() {
        let mut d = reviewed();
        d.flags.push(model::Flag::new("numbers", "num_x").on_table("t0"));
        assert!(learn(&d).is_empty(), "an open flag: not reviewed yet");
        d.flags[0].status = model::FlagStatus::Kept;
        assert_eq!(learn(&d).len(), 1, "decided: reviewed");
    }

    #[test]
    fn a_data_row_read_as_headers_is_not_stored() {
        for header in ["250,000", "٢٥٠", "03/01/2026"] {
            let mut d = reviewed();
            d.tables[0].columns[3].header = Some(header.into());
            assert!(learn(&d).is_empty(), "{header}");
        }
    }

    #[test]
    fn store_save_merge_export_import_reset() {
        let _g = crate::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tmp("store");
        let s = Store::open(&dir).unwrap();
        let saved = s.learn_from(&reviewed()).unwrap();
        let again = s.learn_from(&reviewed()).unwrap();
        assert_eq!(again[0].columns[3].confusables.get("2>3"), Some(&2), "history adds up");
        assert_eq!(s.list().len(), 1);
        // Export → import on another PC (another folder) gives the same template.
        let bytes = s.export(&saved[0].id).unwrap();
        let other = Store::open(tmp("other")).unwrap();
        let imported = other.import(&bytes).unwrap();
        assert_eq!(imported, Template { last_used: 0, imported: true, ..again[0].clone() }, "same layout; an import is not a use");
        // The check sees installed templates: the learned one matches its own layout.
        crate::install_learned(other.list());
        assert_eq!(crate::match_table(&reviewed().tables[0]).map(|t| t.id), Some(imported.id.clone()));
        crate::install_learned(Vec::new());
        assert_eq!(s.reset().unwrap(), 1);
        assert!(s.list().is_empty());
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(other.dir());
    }

    #[test]
    fn hostile_files_are_refused() {
        let s = Store::open(tmp("hostile")).unwrap();
        assert!(matches!(s.import(b"{}"), Err(StoreError::NotATemplate(_))));
        assert!(matches!(s.import(&vec![b' '; MAX_FILE_BYTES + 1]), Err(StoreError::NotATemplate(_))));
        let mut t = learn(&reviewed()).remove(0);
        t.id = "../../evil".into();
        let raw = serde_json::to_vec(&FileV1 { schema: TEMPLATE_SCHEMA.into(), template: t }).unwrap();
        assert!(matches!(s.import(&raw), Err(StoreError::NotATemplate(_))), "no path in an id");
        let extra = String::from_utf8(encode(&learn(&reviewed()).remove(0)).unwrap()).unwrap().replacen("\"schema\"", "\"amounts\": [1,2], \"schema\"", 1);
        assert!(matches!(s.import(extra.as_bytes()), Err(StoreError::NotATemplate(_))), "unknown fields refused");
        let mut t = learn(&reviewed()).remove(0);
        t.columns[3].confusables.insert("250,000>350,000".into(), 1);
        assert!(encode(&t).is_err(), "a value cannot hide in the confusables");
        assert_eq!(s.delete("../x"), Err(StoreError::NotFound));
        let _ = std::fs::remove_dir_all(s.dir());
    }

    #[test]
    fn many_confusables_and_huge_counts_never_freeze_the_layout() {
        let s = Store::open(tmp("cap")).unwrap();
        let mut t = learn(&reviewed()).remove(0);
        let digits = ['0', '1', '2', '3', '4', '5', '6', '7', '8', '9'];
        for (i, a) in digits.iter().enumerate() {
            for b in &digits[..5] {
                t.columns[3].confusables.insert(format!("{a}>{b}"), i as u32 + 1);
            }
        }
        t.columns[3].confusables.insert("2>3".into(), u32::MAX);
        cap_confusables(&mut t.columns[3].confusables);
        s.save(t.clone()).unwrap();
        // Saved again and again: still saves, counts saturate, the most frequent stay.
        for _ in 0..3 {
            let saved = s.save(t.clone()).unwrap();
            let c = &saved.columns[3].confusables;
            assert_eq!(c.len(), MAX_CONFUSABLES);
            assert_eq!(c.get("2>3"), Some(&u32::MAX));
            assert!(c.contains_key("9>0"), "a frequent pair is kept");
            assert!(!c.contains_key("0>4"), "the rarest pairs are dropped");
        }
        let _ = std::fs::remove_dir_all(s.dir());
    }

    #[test]
    fn import_cannot_choose_an_id() {
        let s = Store::open(tmp("import-id")).unwrap();
        let mine = s.learn_from(&reviewed()).unwrap().remove(0);
        // A file claiming my layout's id but with other roles.
        let mut evil = mine.clone();
        evil.columns[3].role = model::Role::Balance;
        evil.columns[3].confusables.clear();
        let got = s.import(&encode(&evil).unwrap()).unwrap();
        assert_ne!(got.id, mine.id);
        let stored: Vec<_> = s.list();
        assert_eq!(stored.iter().find(|t| t.id == mine.id), Some(&mine), "my layout is untouched");
        assert_eq!(template_fingerprint(&mine), mine.id, "content id = learned id");
        let _ = std::fs::remove_dir_all(s.dir());
    }

    #[test]
    fn import_never_overwrites_my_values() {
        let s = Store::open(tmp("import-keep")).unwrap();
        let mine = s.learn_from(&reviewed()).unwrap().remove(0);
        let mut file = mine.clone();
        file.currency = Some("USD".into());
        file.date_order = DateOrder::Mdy;
        file.dir = Dir::Ltr;
        file.columns[3].confusables.insert("2>3".into(), 1_000_000);
        file.columns[3].confusables.insert("5>6".into(), 999);
        // Same id: same roles and first headers, so it matches my layout.
        file.dir = mine.dir;
        let got = s.import(&encode(&file).unwrap()).unwrap();
        assert_eq!(got.id, mine.id);
        assert_eq!((got.currency.as_deref(), got.date_order, got.dir), (Some("IQD"), DateOrder::Dmy, mine.dir), "mine kept");
        assert_eq!(got.columns[3].confusables.get("2>3"), Some(&1), "my count kept");
        assert_eq!(got.columns[3].confusables.get("5>6"), Some(&IMPORT_MAX_COUNT), "theirs capped");
        assert_eq!(got.last_used, mine.last_used);
        let _ = std::fs::remove_dir_all(s.dir());
    }

    #[test]
    fn long_headers_do_not_freeze_the_layout() {
        let _g = crate::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut d = reviewed();
        let long = "تفاصيل العملية ".repeat(10);
        d.tables[0].columns[2].header = Some(long.clone());
        let s = Store::open(tmp("long")).unwrap();
        let a = s.learn_from(&d).unwrap().remove(0);
        let b = s.learn_from(&d).unwrap().remove(0);
        assert!(a.columns[2].headers[0].chars().count() <= crate::MAX_HEADER_CHARS);
        assert_eq!(a.id, b.id);
        assert_eq!(template_fingerprint(&a), a.id);
        crate::install_learned(s.list());
        assert_eq!(crate::match_table(&d.tables[0]).map(|t| t.id), Some(a.id));
        crate::install_learned(Vec::new());
        let _ = std::fs::remove_dir_all(s.dir());
    }
}
