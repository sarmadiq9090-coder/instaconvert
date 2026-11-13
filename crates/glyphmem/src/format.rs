//! The file `instaconvert/glyphmem@1`: one compact JSON object, at most
//! [`crate::WORST_CASE_SEALED_BYTES`] (≤ 3 MiB) as written and refused over 4 MiB on read, sealed
//! with a MAC the caller computes (the platform crate holds the DPAPI-protected key; this crate
//! never sees it). The MAC covers the canonical body, i.e. the object without its last field
//! `mac`:
//!
//! ```json
//! {"schema":"instaconvert/glyphmem@1","feat":"cc-s20-geo4@1","gen":17,
//!  "scripts":{"arabic-indic":{"classes":{"3":{"active":"<b64 n×408>","pending":"<b64 m×408>"}}},
//!             "western":{"classes":{}}},
//!  "conflicts":0,"overturns":0,
//!  "shadow":{"would_resolve":0,"would_resolve_overturned":0,"competence_pass":0,"competence_fail":0},
//!  "seen":"<b64 k×8>","mac":"<64 hex>"}
//! ```
//!
//! `western` stays empty while Western learning is off; a file with Western exemplars is refused.
//! The counters are aggregate integers only.
//!
//! Reading is strict and fails closed: anything over the size cap, a bad MAC, an unknown field,
//! another schema or feature version, a row of the wrong length, a limit exceeded, or any text
//! other than exactly what [`Memory::seal`] writes for the same memory is refused. The memory is
//! a re-learnable cache: on any refusal the caller deletes the file and starts empty; there is
//! no migration.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::calib::CALIBRATION;
use crate::memory::{Class, Memory, Shadow};
use crate::row::{ROW_BYTES, Row};
use crate::{FEAT_VERSION, MAX_ACTIVE_PER_CLASS, MAX_EXEMPLARS, MAX_FILE_BYTES, MAX_PENDING_PER_CLASS, MAX_SEEN, NCLASS, SCHEMA, b64};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    schema: String,
    feat: String,
    #[serde(rename = "gen")]
    generation: u64,
    scripts: Scripts,
    conflicts: u32,
    overturns: u64,
    shadow: Shadow,
    seen: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Scripts {
    #[serde(rename = "arabic-indic")]
    arabic_indic: ScriptWire,
    western: ScriptWire,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScriptWire {
    classes: BTreeMap<String, ClassWire>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClassWire {
    active: String,
    pending: String,
}

/// Why a stored memory was refused. Every case means: delete the file, start empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rejected {
    TooLarge,
    /// The text does not end in a `mac` field.
    NoMac,
    BadMac,
    /// Not the expected JSON (includes unknown fields).
    Malformed(String),
    WrongSchema,
    /// Written for another version of IndicB's features.
    WrongFeat,
    /// Well-formed JSON with impossible content (row length, class name, a limit).
    BadData(&'static str),
    /// Valid content, but not the one text this crate writes for it.
    NotCanonical,
}

impl fmt::Display for Rejected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Rejected::TooLarge => write!(f, "glyph memory: over {MAX_FILE_BYTES} bytes"),
            Rejected::NoMac => write!(f, "glyph memory: no mac"),
            Rejected::BadMac => write!(f, "glyph memory: mac does not match"),
            Rejected::Malformed(e) => write!(f, "glyph memory: malformed ({e})"),
            Rejected::WrongSchema => write!(f, "glyph memory: not {SCHEMA}"),
            Rejected::WrongFeat => write!(f, "glyph memory: features are not {FEAT_VERSION}"),
            Rejected::BadData(what) => write!(f, "glyph memory: bad {what}"),
            Rejected::NotCanonical => write!(f, "glyph memory: not in canonical form"),
        }
    }
}

impl std::error::Error for Rejected {}

/// `,"mac":"` + 64 hex + `"}`.
const MAC_PREFIX: &[u8] = b",\"mac\":\"";
const MAC_SUFFIX_LEN: usize = MAC_PREFIX.len() + 64 + 2;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(s: &[u8]) -> Option<[u8; 32]> {
    let nib = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    let mut out = [0u8; 32];
    if s.len() != 64 {
        return None;
    }
    for (i, o) in out.iter_mut().enumerate() {
        *o = (nib(s[2 * i])? << 4) | nib(s[2 * i + 1])?;
    }
    Some(out)
}

impl Memory {
    /// The canonical body: every field but `mac`, compact, in a fixed order. This is what the
    /// MAC covers.
    pub(crate) fn body(&self) -> Vec<u8> {
        let script = |s: usize| ScriptWire {
            classes: self.classes[s]
                .iter()
                .enumerate()
                .filter(|(_, c)| !c.active.is_empty() || !c.pending.is_empty())
                .map(|(l, c)| {
                    let active: Vec<u8> = c.active.iter().flatten().copied().collect();
                    let pending: Vec<u8> = c.pending.iter().flatten().copied().collect();
                    (engine_indic_digits::VOC[l].to_string(), ClassWire { active: b64::encode(&active), pending: b64::encode(&pending) })
                })
                .collect(),
        };
        let seen: Vec<u8> = self.seen.iter().flatten().copied().collect();
        let w = Wire {
            schema: SCHEMA.into(),
            feat: FEAT_VERSION.into(),
            generation: self.generation,
            scripts: Scripts { arabic_indic: script(0), western: script(1) },
            conflicts: self.conflicts,
            overturns: self.overturns,
            shadow: self.shadow,
            seen: b64::encode(&seen),
        };
        serde_json::to_vec(&w).expect("strings, integers and maps always serialize")
    }

    /// The file's bytes. `mac` receives the canonical body and returns its MAC
    /// (HMAC-SHA256 with the DPAPI-held key, in the platform crate).
    pub fn seal(&self, mac: impl FnOnce(&[u8]) -> [u8; 32]) -> Vec<u8> {
        let mut out = self.body();
        let tag = mac(&out);
        out.pop(); // the closing brace
        out.extend_from_slice(MAC_PREFIX);
        out.extend_from_slice(hex(&tag).as_bytes());
        out.extend_from_slice(b"\"}");
        out
    }

    /// Read a file written by [`Memory::seal`]. `verify(body, mac)` checks the MAC (in constant
    /// time, in the platform crate) before anything else is parsed.
    pub fn open(bytes: &[u8], verify: impl FnOnce(&[u8], &[u8; 32]) -> bool) -> Result<Memory, Rejected> {
        if bytes.len() > MAX_FILE_BYTES {
            return Err(Rejected::TooLarge);
        }
        if bytes.len() <= MAC_SUFFIX_LEN {
            return Err(Rejected::NoMac);
        }
        let (head, tail) = bytes.split_at(bytes.len() - MAC_SUFFIX_LEN);
        if !tail.starts_with(MAC_PREFIX) || !tail.ends_with(b"\"}") {
            return Err(Rejected::NoMac);
        }
        let mac = unhex(&tail[MAC_PREFIX.len()..MAC_PREFIX.len() + 64]).ok_or(Rejected::NoMac)?;
        let mut body = head.to_vec();
        body.push(b'}');
        if !verify(&body, &mac) {
            return Err(Rejected::BadMac);
        }
        let w: Wire = serde_json::from_slice(&body).map_err(|e| Rejected::Malformed(e.to_string()))?;
        if w.schema != SCHEMA {
            return Err(Rejected::WrongSchema);
        }
        if w.feat != FEAT_VERSION {
            return Err(Rejected::WrongFeat);
        }
        let mut m = Memory::new();
        m.generation = w.generation;
        m.conflicts = w.conflicts;
        m.overturns = w.overturns;
        m.shadow = w.shadow;
        for (s, sw) in [(0, &w.scripts.arabic_indic), (1, &w.scripts.western)] {
            if !CALIBRATION[s].learning && !sw.classes.is_empty() {
                return Err(Rejected::BadData("script not learned"));
            }
            for (name, cw) in &sw.classes {
                let mut chars = name.chars();
                let (Some(ch), None) = (chars.next(), chars.next()) else { return Err(Rejected::BadData("class")) };
                let Some(l) = engine_indic_digits::VOC.iter().position(|v| *v == ch) else { return Err(Rejected::BadData("class")) };
                debug_assert!(l < NCLASS);
                let active = rows(&cw.active)?;
                let pending = rows(&cw.pending)?;
                if active.len() > MAX_ACTIVE_PER_CLASS || pending.len() > MAX_PENDING_PER_CLASS {
                    return Err(Rejected::BadData("class size"));
                }
                let mut c = Class { active, pending };
                c.active.sort_unstable();
                c.pending.sort_unstable();
                m.classes[s][l] = c;
            }
        }
        if m.len() > MAX_EXEMPLARS {
            return Err(Rejected::BadData("exemplar count"));
        }
        let seen = b64::decode(&w.seen).ok_or(Rejected::BadData("seen"))?;
        if !seen.len().is_multiple_of(8) || seen.len() / 8 > MAX_SEEN {
            return Err(Rejected::BadData("seen"));
        }
        m.seen = seen.chunks_exact(8).map(|c| <[u8; 8]>::try_from(c).unwrap_or_default()).collect();
        // Unsorted rows, duplicate fingerprints, empty classes, spaces, escapes, reordered fields…
        if m.body() != body {
            return Err(Rejected::NotCanonical);
        }
        Ok(m)
    }
}

fn rows(text: &str) -> Result<Vec<Row>, Rejected> {
    let bytes = b64::decode(text).ok_or(Rejected::BadData("base64"))?;
    if !bytes.len().is_multiple_of(ROW_BYTES) {
        return Err(Rejected::BadData("row length"));
    }
    Ok(bytes.chunks_exact(ROW_BYTES).map(|c| <Row>::try_from(c).unwrap_or([0; ROW_BYTES])).collect())
}
