//! The signed release manifest (`instaconvert-manifest.json` + `.minisig`).
//!
//! One manifest per release lists every shipped file (exe, DLLs, fonts…) and
//! every downloadable model with its sha256, size and URL. It is signed with
//! minisign in the release workflow; the trusted comment binds the version
//! (`instaconvert manifest v<version>`), so an older signed manifest cannot be
//! replayed as a newer one.
//!
//! **Fails closed.** With no compiled-in key (`packaging/keys/*.pub`, see
//! `build.rs`) nothing verifies: the updater and the model downloader refuse
//! with [`Error::NoTrustedKey`]. The signature is checked over the exact bytes
//! BEFORE they are parsed as JSON.
//!
//! ```json
//! {"schema":"instaconvert/manifest@1","app":"instaconvert","version":"0.2.0",
//!  "files":[{"path":"instaconvert.exe","sha256":"…","size":123,"url":"https://…"}],
//!  "models":[{"id":"ppocr-v5-ar-rec","path":"ppocr/ar_rec.onnx","sha256":"…","size":9,"url":"https://…","licence":"Apache-2.0"}]}
//! ```

use serde::{Deserialize, Serialize};

include!(concat!(env!("OUT_DIR"), "/keys_gen.rs"));

pub const SCHEMA: &str = "instaconvert/manifest@1";
pub const APP: &str = "instaconvert";
/// Release asset names.
pub const MANIFEST_ASSET: &str = "instaconvert-manifest.json";
pub const SIG_ASSET: &str = "instaconvert-manifest.json.minisig";
pub const MAX_MANIFEST_BYTES: usize = 1024 * 1024;
pub const MAX_SIG_BYTES: usize = 4096;
/// Largest single file the manifest may list (models included).
pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024 * 1024;

#[cfg(all(feature = "test-update-key", not(debug_assertions)))]
compile_error!("`test-update-key` trusts a PUBLIC test key; it is for debug builds (CI's updater test) only");

/// TEST-ONLY public key (its secret key is committed on purpose; protects nothing).
#[cfg(any(test, feature = "test-update-key"))]
pub const TEST_PUBLIC_KEY: &str = include_str!("../tests/fixtures/signing/test-primary.pub");

/// The keys this build trusts. Production: `packaging/keys/*.pub`. A debug
/// build with `test-update-key` trusts ONLY the test key.
pub fn trusted_keys() -> Vec<&'static str> {
    #[cfg(feature = "test-update-key")]
    {
        vec![key_line(TEST_PUBLIC_KEY)]
    }
    #[cfg(not(feature = "test-update-key"))]
    {
        TRUSTED_KEYS.iter().map(|(_, k)| *k).collect()
    }
}

/// The base64 key line of a `minisign.pub` file.
pub fn key_line(pub_file: &str) -> &str {
    pub_file.lines().map(str::trim).find(|l| l.starts_with("RW")).unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    /// Relative to the app folder, `/`-separated (e.g. `instaconvert.exe`, `fonts/x.ttf`).
    pub path: String,
    pub sha256: String,
    pub size: u64,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelEntry {
    pub id: String,
    /// Relative to the models folder.
    pub path: String,
    pub sha256: String,
    pub size: u64,
    pub url: String,
    #[serde(default)]
    pub licence: String,
    /// Which reading mode needs it ("accurate", …); informational.
    #[serde(default)]
    pub mode: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub schema: String,
    pub app: String,
    pub version: String,
    #[serde(default)]
    pub files: Vec<FileEntry>,
    #[serde(default)]
    pub models: Vec<ModelEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// This build has no release key (packaging/keys/*.pub): nothing is trusted.
    NoTrustedKey,
    /// Missing/unreadable signature, another key, or the wrong trusted comment.
    Signature(String),
    /// Signed, but not a manifest this app accepts.
    Invalid(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NoTrustedKey => f.write_str("release signing is not configured in this build (no trusted key); nothing was downloaded or installed"),
            Error::Signature(m) => write!(f, "the release signature could not be checked: {m}"),
            Error::Invalid(m) => write!(f, "the release manifest is not valid: {m}"),
        }
    }
}

impl std::error::Error for Error {}

pub fn trusted_comment(version: &str) -> String {
    format!("{APP} manifest v{version}")
}

/// Verify `bytes` with `sig_text` against `keys`, then parse and validate.
pub fn verify(bytes: &[u8], sig_text: &str, keys: &[&str]) -> Result<Manifest, Error> {
    if keys.is_empty() {
        return Err(Error::NoTrustedKey);
    }
    if bytes.len() > MAX_MANIFEST_BYTES || sig_text.len() > MAX_SIG_BYTES {
        return Err(Error::Invalid("too large".into()));
    }
    let sig =
        minisign_verify::Signature::decode(sig_text.trim_start_matches('\u{feff}')).map_err(|e| Error::Signature(format!("unreadable signature: {e}")))?;
    let mut ok = false;
    for k in keys {
        let Ok(pk) = minisign_verify::PublicKey::from_base64(k.trim()) else { continue };
        // `false`: legacy (non-prehashed) signatures are refused.
        if pk.verify(bytes, &sig, false).is_ok() {
            ok = true;
            break;
        }
    }
    if !ok {
        return Err(Error::Signature("not signed by a trusted key".into()));
    }
    let m: Manifest = serde_json::from_slice(bytes).map_err(|e| Error::Invalid(e.to_string()))?;
    if sig.trusted_comment() != trusted_comment(&m.version) {
        return Err(Error::Signature(format!("signed for {:?}, not {:?}", sig.trusted_comment(), trusted_comment(&m.version))));
    }
    validate(&m)?;
    Ok(m)
}

fn validate(m: &Manifest) -> Result<(), Error> {
    let bad = |s: String| Err(Error::Invalid(s));
    if m.schema != SCHEMA {
        return bad(format!("schema {:?}", m.schema));
    }
    if m.app != APP {
        return bad(format!("app {:?}", m.app));
    }
    if !version_segment_ok(&m.version) {
        return bad(format!("version {:?}", m.version));
    }
    let mut seen = std::collections::BTreeSet::new();
    for f in &m.files {
        check_entry(&f.path, &f.sha256, f.size, &f.url)?;
        if !seen.insert(f.path.to_ascii_lowercase()) {
            return bad(format!("duplicate {}", f.path));
        }
        if !allowed_app_file(&f.path) {
            return bad(format!("{} is not an app file", f.path));
        }
    }
    let mut ids = std::collections::BTreeSet::new();
    for md in &m.models {
        check_entry(&md.path, &md.sha256, md.size, &md.url)?;
        if md.id.is_empty() || md.id.len() > 64 || !md.id.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.@".contains(&b)) || !ids.insert(md.id.clone()) {
            return bad(format!("model id {:?}", md.id));
        }
        let lower = md.path.to_ascii_lowercase();
        if !(lower.ends_with(".onnx") || lower.ends_with(".safetensors") || lower.ends_with(".gguf") || lower.ends_with(".txt") || lower.ends_with(".json")) {
            return bad(format!("model {} must be ONNX/safetensors/GGUF (never pickle)", md.path));
        }
    }
    Ok(())
}

fn check_entry(path: &str, sha: &str, size: u64, url: &str) -> Result<(), Error> {
    if !safe_relative_path(path) {
        return Err(Error::Invalid(format!("unsafe path {path:?}")));
    }
    if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) {
        return Err(Error::Invalid(format!("sha256 of {path}")));
    }
    if size == 0 || size > MAX_FILE_BYTES {
        return Err(Error::Invalid(format!("size of {path}")));
    }
    if !(url.starts_with("https://") || url.starts_with("file:///") || url.starts_with("http://127.0.0.1:") || url.starts_with("http://localhost:")) {
        return Err(Error::Invalid(format!("url of {path} must be https")));
    }
    Ok(())
}

/// `a/b.c`: relative, `/`-separated, no `..`, no drive, no device names, no ADS.
pub fn safe_relative_path(p: &str) -> bool {
    if p.is_empty() || p.len() > 200 || p.starts_with('/') || p.contains('\\') || p.contains(':') {
        return false;
    }
    p.split('/').all(|seg| {
        let stem = seg.split('.').next().unwrap_or("").to_ascii_uppercase();
        !seg.is_empty()
            && seg != "."
            && seg != ".."
            && !seg.ends_with('.')
            && !seg.ends_with(' ')
            && seg.chars().all(|c| !c.is_control() && !"<>\"|?*".contains(c))
            && !is_device_name(&stem)
    })
}

/// A valid version that is also one safe path segment (it names the staging
/// folder `.update\<version>`).
pub fn version_segment_ok(v: &str) -> bool {
    crate::version::Version::parse(v).is_some() && !v.contains('/') && safe_relative_path(v)
}

/// Windows reserved device names (any extension): CON PRN AUX NUL COM0-9 LPT0-9
/// (also the superscript digits Windows treats the same), CONIN$ CONOUT$.
fn is_device_name(stem: &str) -> bool {
    let s = stem.trim_end_matches(' ');
    if matches!(s, "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$") {
        return true;
    }
    let mut c = s.chars();
    let head: String = c.by_ref().take(3).collect();
    let rest: String = c.collect();
    (head == "COM" || head == "LPT") && rest.chars().count() == 1 && rest.chars().all(|d| d.is_ascii_digit() || "¹²³".contains(d))
}

/// The files a portable update may replace: the exe, DLLs next to it, and
/// whole folders of data the app ships (fonts, licences).
pub fn allowed_app_file(p: &str) -> bool {
    let l = p.to_ascii_lowercase();
    l == model::ids::EXE || l == model::ids::WORKER_EXE || (!l.contains('/') && l.ends_with(".dll")) || l.starts_with("fonts/") || l.starts_with("licenses/")
}

pub fn sha256_hex(b: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIX: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/signing/");
    fn fx(name: &str) -> Vec<u8> {
        std::fs::read(format!("{FIX}{name}")).unwrap()
    }
    fn s(name: &str) -> String {
        String::from_utf8(fx(name)).unwrap()
    }
    fn test_key() -> &'static str {
        key_line(TEST_PUBLIC_KEY)
    }

    #[test]
    fn good_manifest_verifies() {
        let m = verify(&fx("manifest.json"), &s("manifest.json.minisig"), &[test_key()]).unwrap();
        assert_eq!(m.version, "9.9.9");
        assert_eq!(m.files[0].path, "instaconvert.exe");
        assert_eq!(m.models.len(), 1);
    }

    #[test]
    fn fails_closed_without_keys() {
        assert_eq!(verify(&fx("manifest.json"), &s("manifest.json.minisig"), &[]), Err(Error::NoTrustedKey));
        // The production key list must never contain a test key.
        for (_, k) in TRUSTED_KEYS {
            for f in ["test-primary.pub", "test-other.pub"] {
                assert_ne!(*k, key_line(&s(f)), "{f} is a public TEST key");
            }
            assert!(minisign_verify::PublicKey::from_base64(k).is_ok(), "{k}");
        }
    }

    #[test]
    fn refuses_tampering_other_keys_and_replays() {
        let mut bytes = fx("manifest.json");
        let i = bytes.iter().position(|b| *b == b'9').unwrap();
        bytes[i] = b'8';
        assert!(matches!(verify(&bytes, &s("manifest.json.minisig"), &[test_key()]), Err(Error::Signature(_))));
        assert!(matches!(verify(&fx("manifest.json"), &s("manifest.json.other-key.minisig"), &[test_key()]), Err(Error::Signature(_))));
        // Signed by the right key, but for another version: a replay.
        assert!(matches!(verify(&fx("manifest.json"), &s("manifest.json.wrong-version.minisig"), &[test_key()]), Err(Error::Signature(_))));
        // Legacy (non-prehashed) signatures are refused.
        assert!(matches!(verify(&fx("manifest.json"), &s("manifest.json.legacy.minisig"), &[test_key()]), Err(Error::Signature(_))));
        assert!(matches!(verify(&fx("manifest.json"), "garbage", &[test_key()]), Err(Error::Signature(_))));
        // A key that is not ours is ignored, the test key still works.
        let other = key_line(&s("test-other.pub")).to_string();
        assert!(verify(&fx("manifest.json"), &s("manifest.json.minisig"), &[&other, test_key()]).is_ok());
    }

    #[test]
    fn signed_but_unsafe_content_is_refused() {
        // bad-paths.json is validly signed, but lists ../ and a pickle model.
        assert!(matches!(verify(&fx("bad-paths.json"), &s("bad-paths.json.minisig"), &[test_key()]), Err(Error::Invalid(_))));
    }

    #[test]
    fn paths() {
        for ok in ["instaconvert.exe", "pdfium.dll", "fonts/IBMPlexSansArabic-Regular.ttf", "ppocr/v5/ar_rec.onnx", "COM10.txt", "console.txt", "lpt.txt"] {
            assert!(safe_relative_path(ok), "{ok}");
        }
        for bad in [
            "",
            "/x",
            "..",
            "a/../b",
            "a\\b",
            "C:x",
            "a//b",
            "x.exe:ads",
            "con",
            "NUL.txt",
            "a/./b",
            "dir/",
            "x. ",
            "a\u{1}",
            "COM5",
            "com9.dll",
            "LPT4.txt",
            "lpt9",
            "CONIN$",
            "conout$.x",
            "COM¹",
            "a/aux",
        ] {
            assert!(!safe_relative_path(bad), "{bad:?}");
        }
        assert!(allowed_app_file("instaconvert.exe"));
        assert!(allowed_app_file("instaconvert-worker.exe"));
        assert!(allowed_app_file("pdfium.dll"));
        assert!(allowed_app_file("fonts/a.ttf"));
        assert!(!allowed_app_file("evil.exe"));
        assert!(!allowed_app_file("sub/x.dll"));
        assert!(!allowed_app_file("settings.json"));
    }
}
