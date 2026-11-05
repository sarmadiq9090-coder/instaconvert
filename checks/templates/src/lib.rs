//! Statement layout templates.
//!
//! Two sources, one shape ([`Template`]):
//! - **bundled**: `templates/banks/*.toml`, embedded at build time (discovered from the
//!   folder; adding a layout is adding a file);
//! - **learned**: saved on this PC when the user accepts or edits fixes on a statement
//!   ([`learned`]). Never uploaded; export/import only as files the user picks.
//!
//! A table is matched to a template by its header anchors (the printed column headers)
//! and the layout fingerprint, never by values. The check then flags where the table as
//! read disagrees with its layout: a column read with another role, the other direction,
//! another currency. Flags only; the pipeline may use [`hints`] as reading hints.
//!
//! A learned layout can only add flags: a table is held against its bundled layout AND its
//! learned one, so what was learned on this PC never hides a bundled layout's complaint.

pub mod learned;

use std::sync::{LazyLock, RwLock};

use check_common::fold;
use linkme::distributed_slice;
use model::{CHECKS, Check, Dir, Document, Flag, Reason, Role, Table};
use serde::{Deserialize, Serialize};

include!(concat!(env!("OUT_DIR"), "/bundled.rs"));

/// Schema id of an exported template file.
pub const TEMPLATE_SCHEMA: &str = "instaconvert/template@1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DateOrder {
    #[default]
    Dmy,
    Mdy,
    Ymd,
}

/// One column of a layout: its role and the header texts that name it (folded).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColumnTemplate {
    pub role: Role,
    #[serde(default)]
    pub headers: Vec<String>,
    /// Characters this column's readers confused before, with counts ("٢>٣" = 4).
    /// Only digit/separator pairs; never a value.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub confusables: std::collections::BTreeMap<String, u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Template {
    pub id: String,
    #[serde(default)]
    pub name_ar: String,
    #[serde(default)]
    pub name_en: String,
    #[serde(default, with = "dir_serde")]
    pub dir: Dir,
    #[serde(default)]
    pub shape: Option<model::Shape>,
    #[serde(default)]
    pub date_order: DateOrder,
    #[serde(default)]
    pub currency: Option<String>,
    /// Page text that marks this layout (titles, header lines). Optional.
    #[serde(default)]
    pub anchors: Vec<String>,
    /// The columns in logical order (first = the reading start: right in RTL).
    pub columns: Vec<ColumnTemplate>,
    /// The reader once had these columns mirrored.
    #[serde(default)]
    pub mirrored: bool,
    /// When this PC last learned from (used) this layout, Unix seconds. Missing (older
    /// files, bundled, imported) = 0 = the oldest. Breaks ties between equal fits.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub last_used: u64,
    /// Came from a file someone gave the user and not used here since: it never wins a
    /// tie against the user's own layouts, however old theirs are.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub imported: bool,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

mod dir_serde {
    use model::Dir;
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(d: &Dir, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(if *d == Dir::Rtl { "rtl" } else { "ltr" })
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Dir, D::Error> {
        match String::deserialize(d)?.as_str() {
            "ltr" => Ok(Dir::Ltr),
            "rtl" => Ok(Dir::Rtl),
            x => Err(serde::de::Error::custom(format!("dir must be rtl or ltr, not {x:?}"))),
        }
    }
}

impl Template {
    pub fn name(&self, l: model::Lang) -> &str {
        match l {
            model::Lang::En if !self.name_en.is_empty() => &self.name_en,
            _ if !self.name_ar.is_empty() => &self.name_ar,
            _ => &self.id,
        }
    }
}

/// Bundled templates, parsed once. A broken file is a build-time test failure, and is
/// skipped at run time (never a crash).
pub fn bundled() -> &'static [Template] {
    static B: LazyLock<Vec<Template>> = LazyLock::new(|| BUNDLED.iter().filter_map(|(_, s)| parse_bundled(s).ok()).collect());
    &B
}

pub fn parse_bundled(s: &str) -> Result<Template, String> {
    let mut t: Template = toml::from_str(s).map_err(|e| e.to_string())?;
    for c in &mut t.columns {
        c.headers = c.headers.iter().map(|h| norm(h)).collect();
    }
    t.anchors = t.anchors.iter().map(|a| norm(a)).collect();
    Ok(t)
}

/// Templates learned on this PC, installed by the app at start and after each save
/// (checks are pure functions of the document, so they read this read-only copy).
static LEARNED: RwLock<Vec<Template>> = RwLock::new(Vec::new());

/// Tests that install learned templates (a process-wide list) take this first.
#[cfg(test)]
pub(crate) static TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn install_learned(ts: Vec<Template>) {
    if let Ok(mut g) = LEARNED.write() {
        *g = ts;
    }
}

/// Longest header text kept (and compared): a longer one would make the stored layout
/// fail validation and freeze it.
pub const MAX_HEADER_CHARS: usize = 80;

/// Folded, single-spaced text for comparing headers, at most [`MAX_HEADER_CHARS`]. A
/// longer header keeps its start plus "#" and a short hash of the whole text, so two
/// long headers that share their first 80 characters never collide.
pub fn norm(s: &str) -> String {
    use sha2::{Digest, Sha256};
    let full = fold(s).split_whitespace().collect::<Vec<_>>().join(" ");
    if full.chars().count() <= MAX_HEADER_CHARS {
        return full;
    }
    let hash: String = Sha256::digest(full.as_bytes()).iter().take(4).map(|b| format!("{b:02x}")).collect();
    let head: String = full.chars().take(MAX_HEADER_CHARS - 9).collect();
    format!("{}#{hash}", head.trim_end())
}

/// How well `t` fits `table` by its printed headers: (matched columns, all columns).
/// `None` when the table has too few headers to decide.
fn header_score(t: &Template, table: &Table) -> Option<(usize, usize)> {
    let hs: Vec<Option<String>> = table.columns.iter().map(|c| c.header.as_deref().map(norm)).collect();
    let known = hs.iter().flatten().count();
    if known < 2 || table.columns.len() != t.columns.len() {
        return None;
    }
    let hit = hs.iter().filter(|h| h.as_ref().is_some_and(|h| t.columns.iter().any(|c| c.headers.contains(h)))).count();
    Some((hit, known))
}

/// The template a table follows: all known headers match a column of it. Learned
/// templates win over bundled ones, the user's own over imported ones, then the most
/// recently used (missing = oldest), then the smaller id: the same table always gets
/// the same layout.
pub fn match_table(table: &Table) -> Option<Template> {
    let learned = LEARNED.read().map(|g| g.clone()).unwrap_or_default();
    best_match(learned.iter().map(|t| (true, t)).chain(bundled().iter().map(|t| (false, t))), table)
}

fn best_match<'a>(candidates: impl Iterator<Item = (bool, &'a Template)>, table: &Table) -> Option<Template> {
    candidates
        .filter_map(|(mine, t)| {
            header_score(t, table)
                .filter(|(hit, known)| hit == known)
                .map(|(hit, _)| ((hit, mine, !t.imported, t.last_used, std::cmp::Reverse(t.id.clone())), t))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, t)| t.clone())
}

/// The layouts a table is checked against: its bundled one first, then its learned one.
fn layouts_to_check(table: &Table) -> Vec<Template> {
    let learned = LEARNED.read().map(|g| g.clone()).unwrap_or_default();
    let of_bundled = best_match(bundled().iter().map(|t| (false, t)), table);
    let of_learned = best_match(learned.iter().map(|t| (true, t)), table);
    of_bundled.into_iter().chain(of_learned).collect()
}

/// What the pipeline can use when reading a table of this layout.
#[derive(Debug, Clone, PartialEq)]
pub struct Hints {
    pub template: String,
    /// Role per printed header (folded).
    pub roles: Vec<(String, Role)>,
    pub dir: Dir,
    pub date_order: DateOrder,
    pub currency: Option<String>,
    /// Confusable pairs per role, most frequent first.
    pub confusables: Vec<(Role, String, u32)>,
}

pub fn hints(table: &Table) -> Option<Hints> {
    let t = match_table(table)?;
    let mut confusables: Vec<(Role, String, u32)> = t.columns.iter().flat_map(|c| c.confusables.iter().map(move |(k, n)| (c.role, k.clone(), *n))).collect();
    confusables.sort_by_key(|x| std::cmp::Reverse(x.2));
    Some(Hints {
        roles: t.columns.iter().flat_map(|c| c.headers.iter().map(move |h| (h.clone(), c.role))).collect(),
        dir: t.dir,
        date_order: t.date_order,
        currency: t.currency.clone(),
        confusables,
        template: t.id,
    })
}

pub struct Templates;

#[distributed_slice(CHECKS)]
static TEMPLATES: &dyn Check = &Templates;

static REASONS: &[Reason] = &[
    Reason {
        key: "tpl_role_differs",
        ar: "حسب قالب «{template}» عمود «{column}» هو «{expected}»، لكنه قُرئ «{role}»",
        en: "By the “{template}” layout, column “{column}” is “{expected}”, but it was read as “{role}”",
    },
    Reason {
        key: "tpl_dir_differs",
        ar: "ترتيب الأعمدة في الجدول المقروء عكس ترتيبها في قالب «{template}»؛ قد تكون الأعمدة معكوسة",
        en: "The columns as read are in the reverse order of the “{template}” layout; they may be mirrored",
    },
    Reason {
        key: "tpl_currency_differs",
        ar: "عملة قالب «{template}» هي {expected} لكن عمود «{column}» يذكر {currency}",
        en: "The “{template}” layout uses {expected} but column “{column}” says {currency}",
    },
];

fn role_name(r: Role) -> String {
    model::walk::t(model::role_key(r), model::Lang::Ar)
}

impl Check for Templates {
    fn id(&self) -> &'static str {
        "templates"
    }
    fn reasons(&self) -> &'static [Reason] {
        REASONS
    }
    fn run(&self, doc: &Document) -> Vec<Flag> {
        let mut out = Vec::new();
        for table in &doc.tables {
            for t in layouts_to_check(table) {
                flags_against(table, &t, &mut out);
            }
        }
        out
    }
}

fn flags_against(table: &Table, t: &Template, out: &mut Vec<Flag>) {
    let name = t.name(model::Lang::Ar).to_string();
    for c in &table.columns {
        let Some(h) = c.header.as_deref() else { continue };
        let Some(tc) = t.columns.iter().find(|x| x.headers.contains(&norm(h))) else { continue };
        if tc.role != c.role {
            out.push(
                Flag::new("templates", "tpl_role_differs")
                    .on_table(&table.id)
                    .arg("template", &name)
                    .arg("column", h)
                    .arg("expected", role_name(tc.role))
                    .arg("role", role_name(c.role))
                    .arg("col", &c.key),
            );
        }
        if let (Some(exp), Some(cur)) = (&t.currency, &c.cur)
            && !exp.eq_ignore_ascii_case(cur)
        {
            out.push(
                Flag::new("templates", "tpl_currency_differs")
                    .on_table(&table.id)
                    .arg("template", &name)
                    .arg("expected", exp)
                    .arg("currency", cur)
                    .arg("column", h)
                    .arg("col", &c.key)
                    .warn(),
            );
        }
    }
    // Same headers in the reverse position: the reader took the other direction.
    let pos = |h: &str| t.columns.iter().position(|x| x.headers.contains(&norm(h)));
    let placed: Vec<(usize, usize)> = table.columns.iter().enumerate().filter_map(|(i, c)| c.header.as_deref().and_then(pos).map(|p| (i, p))).collect();
    let n = t.columns.len();
    if placed.len() >= 2 && placed.iter().all(|(i, p)| *p == n - 1 - i) && placed.iter().any(|(i, p)| i != p) {
        out.push(Flag::new("templates", "tpl_dir_differs").on_table(&table.id).arg("template", &name));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::Shape;
    use model::build::{doc, table};

    #[test]
    fn every_bundled_template_parses() {
        assert!(BUNDLED.len() >= 4, "templates/banks/*.toml discovered");
        for (f, s) in BUNDLED {
            let t = parse_bundled(s).unwrap_or_else(|e| panic!("{f}: {e}"));
            assert!(!t.columns.is_empty() && !t.name_ar.is_empty() && !t.name_en.is_empty(), "{f}");
            assert_eq!(format!("{}.toml", t.id), *f, "id = file name");
        }
        assert_eq!(bundled().len(), BUNDLED.len());
    }

    fn statement(headers: &[&str], roles: &[Role]) -> Table {
        let cols: Vec<(&str, Role)> = ["a", "b", "c", "d", "e"].iter().copied().zip(roles.iter().copied()).collect();
        let mut t = table("t0", Shape::Balance, &cols, &[]);
        for (c, h) in t.columns.iter_mut().zip(headers) {
            c.header = Some((*h).into());
        }
        t
    }

    const HEADERS: [&str; 5] = ["التاريخ", "التفاصيل", "مدين", "دائن", "الرصيد"];
    const ROLES: [Role; 5] = [Role::Date, Role::Details, Role::Debit, Role::Credit, Role::Balance];

    #[test]
    fn matched_by_headers_with_spelling_variants() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let t = statement(&["المرجع", "التفاصيل", "مدين", "دائن", "الرصيد"], &ROLES);
        assert!(match_table(&t).is_none(), "an unknown header: no match");
        let t = statement(&["التأريخ", "التفاصيل", "مدين", "دائن", "الرصيد"], &ROLES);
        assert!(match_table(&t).is_some(), "hamza spelling folds to the same header");
        let t = statement(&["التاريخ", "البيان", "مدين", "إيداع", "الرصيد"], &ROLES);
        assert_eq!(match_table(&t).map(|x| x.id).as_deref(), Some("ar-balance-debit-credit"));
        assert!(Templates.run(&doc(vec![t])).is_empty());
    }

    #[test]
    fn a_role_read_wrong_is_flagged() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut roles = ROLES;
        roles.swap(2, 3);
        let f = Templates.run(&doc(vec![statement(&HEADERS, &roles)]));
        assert_eq!(f.iter().filter(|f| f.reason == "tpl_role_differs").count(), 2);
    }

    #[test]
    fn mirrored_reading_is_flagged() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let rev: Vec<&str> = HEADERS.iter().rev().copied().collect();
        let roles: Vec<Role> = ROLES.iter().rev().copied().collect();
        let f = Templates.run(&doc(vec![statement(&rev, &roles)]));
        assert!(f.iter().any(|f| f.reason == "tpl_dir_differs"), "{f:?}");
    }

    /// Equal fits: the learned layout, then the most recently used, then the smaller id,
    /// whatever order they were installed in.
    #[test]
    fn ties_are_deterministic() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let t = statement(&HEADERS, &ROLES);
        let mut a = parse_bundled(BUNDLED.iter().find(|(f, _)| f.starts_with("ar-balance")).unwrap().1).unwrap();
        a.id = "u-a".into();
        let mut b = a.clone();
        b.id = "u-b".into();
        b.columns[4].role = Role::Amount;
        for (la, lb, want) in [(10, 20, "u-b"), (20, 10, "u-a"), (5, 5, "u-a")] {
            a.last_used = la;
            b.last_used = lb;
            for order in [vec![a.clone(), b.clone()], vec![b.clone(), a.clone()]] {
                install_learned(order);
                assert_eq!(match_table(&t).map(|x| x.id).as_deref(), Some(want));
            }
        }
        install_learned(Vec::new());
        assert_eq!(match_table(&t).map(|x| x.id).as_deref(), Some("ar-balance-debit-credit"));
    }

    #[test]
    fn long_headers_keep_their_difference() {
        let base = "تفاصيل العملية ".repeat(8);
        let (a, b) = (norm(&format!("{base} الأولى")), norm(&format!("{base} الثانية")));
        assert_ne!(a, b, "same first 80 characters, different headers");
        assert!(a.chars().count() <= MAX_HEADER_CHARS && b.chars().count() <= MAX_HEADER_CHARS);
        assert_eq!(norm(&format!("{base} الأولى")), a, "stable");
        assert_eq!(norm("  التاريخ  "), "التاريخ", "short headers unchanged");
    }

    /// An imported layout never beats the user's own, even one saved before last_used
    /// existed (missing = oldest).
    #[test]
    fn imports_do_not_win_ties() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let t = statement(&HEADERS, &ROLES);
        let mut mine = parse_bundled(BUNDLED.iter().find(|(f, _)| f.starts_with("ar-balance")).unwrap().1).unwrap();
        mine.id = "u-z-mine".into();
        mine.last_used = 0;
        let mut theirs = mine.clone();
        theirs.id = "u-a-theirs".into();
        theirs.imported = true;
        for order in [vec![mine.clone(), theirs.clone()], vec![theirs.clone(), mine.clone()]] {
            install_learned(order);
            assert_eq!(match_table(&t).map(|x| x.id).as_deref(), Some("u-z-mine"));
        }
        install_learned(Vec::new());
    }

    /// A learned layout that agrees with a misreading must not hide the bundled layout's
    /// flag: with learning on, the table gets at least the flags it gets with learning off.
    #[test]
    fn a_learned_layout_only_adds_flags() {
        let _g = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut roles = ROLES;
        roles.swap(2, 3);
        let misread = doc(vec![statement(&HEADERS, &roles)]);
        install_learned(Vec::new());
        let reasons = |d: &Document| {
            let mut v: Vec<(String, Option<String>)> = Templates.run(d).into_iter().map(|f| (f.reason, f.args.get("col").cloned())).collect();
            v.sort();
            v
        };
        let off = reasons(&misread);
        assert_eq!(off.iter().filter(|(r, _)| r == "tpl_role_differs").count(), 2);
        // The misreading itself, saved as a layout: it wins match_table, and hides nothing.
        let mut mine = parse_bundled(BUNDLED.iter().find(|(f, _)| f.starts_with("ar-balance")).unwrap().1).unwrap();
        mine.id = "u-misread".into();
        mine.columns[2].role = Role::Credit;
        mine.columns[3].role = Role::Debit;
        mine.currency = Some("USD".into());
        install_learned(vec![mine]);
        assert_eq!(match_table(&misread.tables[0]).map(|t| t.id).as_deref(), Some("u-misread"));
        let on = reasons(&misread);
        assert!(off.iter().all(|f| on.contains(f)), "off {off:?} on {on:?}");
        // And a table the learned layout disagrees with gets a new flag.
        let mut iqd = statement(&HEADERS, &ROLES);
        iqd.columns[2].cur = Some("IQD".into());
        assert!(Templates.run(&doc(vec![iqd])).iter().any(|f| f.reason == "tpl_currency_differs"));
        install_learned(Vec::new());
    }
}
