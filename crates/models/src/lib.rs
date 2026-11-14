//! Model files as data: a pinned manifest (name, URL pinned to a revision, sha256, size,
//! licence) and a downloader that resumes partial files and checks sha256 before a file
//! is ever used. Models are never committed to git; they live in [`dirs()`].
//!
//! Transport is the system `curl` (Windows 10+ ships `curl.exe` on SChannel; CI runners have
//! it): no TLS stack is linked, so `deny.toml`'s openssl/ISC rules stay intact. The worker
//! never downloads: engines only call [`present`], which hashes the local file.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use sha2::{Digest, Sha256};

/// What a manifest entry is used for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// An ONNX model loaded by an engine.
    Onnx,
    /// The ONNX Runtime shared library, extracted from an archive (`member`).
    Runtime,
    /// A Tesseract `.traineddata` file (tessdata_best LSTM weights, Apache-2.0), read by
    /// `engines/tesseract` in the worker. A documented exception to "models only as ONNX /
    /// safetensors / GGUF" (council-approved for D-053, high accuracy = local multi-reader
    /// ensemble): the format is Tesseract's own container (an offsets table and plain
    /// sections: text unicharset, DAWGs, LSTM weights read by fixed-layout deserialisers). It
    /// is not pickle and runs no code, it is pinned by sha256 like every model, and only the
    /// sandboxed worker parses it. Nothing else may use this kind.
    TrainedData,
}

/// One pinned file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spec {
    /// Stable name; engines ask for files by this name.
    pub name: &'static str,
    /// File name inside a model folder ([`dirs()`]).
    pub file: &'static str,
    /// Download URL, pinned to a tag/revision (never a moving branch).
    pub url: &'static str,
    /// Lower-case hex sha256 of the downloaded bytes (of the archive when `member` is set).
    pub sha256: &'static str,
    /// Size in bytes of the downloaded bytes.
    pub size: u64,
    /// SPDX licence of the weights / binary.
    pub licence: &'static str,
    pub kind: Kind,
    /// For archives (zip/wheel): path of the member to extract as `file`.
    pub member: Option<&'static str>,
    /// sha256 of the extracted member (checked on every [`present`] call).
    pub member_sha256: Option<&'static str>,
    /// `Some("linux")` / `Some("windows")` for platform-specific files.
    pub os: Option<&'static str>,
    /// Shipped in the core pack (`fast` mode) vs. the high-accuracy download.
    pub core: bool,
}

impl Spec {
    /// The sha256 the file in the cache must have.
    pub fn file_sha256(&self) -> &'static str {
        self.member_sha256.unwrap_or(self.sha256)
    }
    pub fn for_this_os(&self) -> bool {
        self.os.is_none_or(|o| o == std::env::consts::OS)
    }
}

/// Names `engines/tesseract` asks for. The tessdata_best entries are in [`MANIFEST`]; the
/// Windows `tesseract` DLL (from our own `models-v*` release) gets one once it is built.
pub const TESSDATA_BEST_ENG: &str = "tessdata-best-eng";
pub const TESSDATA_BEST_ARA: &str = "tessdata-best-ara";
pub const TESSERACT_RUNTIME: &str = "tesseract-runtime";

/// The manifest. Every entry is pinned to a revision and a sha256; nothing is fetched
/// from a moving branch. (ENGINEERING.md §1, dev/ml.md (f).)
pub static MANIFEST: &[Spec] = &[
    Spec {
        name: "ppocr-v6-small-rec",
        file: "PP-OCRv6_rec_small.onnx",
        url: "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv6/rec/PP-OCRv6_rec_small.onnx",
        sha256: "6f327246b50388f3c176ae304bd95767ea6dc0c9ae92153ef8cbe210b3c14884",
        size: 21_234_383,
        // PaddleOCR is Apache-2.0; the v6 weights' licence is assumed equal (dev/ml.md (f), "A").
        licence: "Apache-2.0",
        kind: Kind::Onnx,
        member: None,
        member_sha256: None,
        os: None,
        core: true,
    },
    Spec {
        name: "ppocr-v5-ar-rec",
        file: "arabic_PP-OCRv5_rec_mobile.onnx",
        url: "https://www.modelscope.cn/models/RapidAI/RapidOCR/resolve/v3.10.0/onnx/PP-OCRv5/rec/arabic_PP-OCRv5_rec_mobile.onnx",
        sha256: "c1192e632d0baa9146ae5b756a0e635e3dc63c1733737ebfd1629e87144e9295",
        size: 8_023_828,
        licence: "Apache-2.0",
        kind: Kind::Onnx,
        member: None,
        member_sha256: None,
        os: None,
        core: true,
    },
    Spec {
        name: "indic-crnn",
        file: "indic_crnn_v1.onnx",
        // Our own model (engines/indic-digits/train/crnn.py), published on the `models-v1`
        // release from the `models-release` branch (download sha256 checked 2026-11-05).
        url: "https://github.com/sarmadiq9090-coder/instaconvert/releases/download/models-v1/indic_crnn_v1.onnx",
        sha256: "f5120093edca3baa3cd81a7cbed1a0acdd45282eae0c3185704aac0c4518e4a7",
        size: 1_449_753,
        licence: "Apache-2.0",
        kind: Kind::Onnx,
        member: None,
        member_sha256: None,
        os: None,
        core: true,
    },
    // Tesseract LSTM weights (tessdata_best 4.1.0, Apache-2.0), the high-accuracy download for
    // engines/tesseract. Kind::TrainedData is the one exception to "models only as ONNX" (see
    // `Kind`). The ara model prints ٠ and ١ only, no ٢-٩: Tesseract is never used for
    // Arabic-Indic numbers. Downloads and sha256 checked 2026-11-10 (raw.githubusercontent.com).
    Spec {
        name: "tessdata-best-eng",
        file: "tessdata_best_eng.traineddata",
        url: "https://raw.githubusercontent.com/tesseract-ocr/tessdata_best/4.1.0/eng.traineddata",
        sha256: "8280aed0782fe27257a68ea10fe7ef324ca0f8d85bd2fd145d1c2b560bcb66ba",
        size: 15_400_601,
        licence: "Apache-2.0",
        kind: Kind::TrainedData,
        member: None,
        member_sha256: None,
        os: None,
        core: false,
    },
    Spec {
        name: "tessdata-best-ara",
        file: "tessdata_best_ara.traineddata",
        url: "https://raw.githubusercontent.com/tesseract-ocr/tessdata_best/4.1.0/ara.traineddata",
        sha256: "ab9d157d8e38ca00e7e39c7d5363a5239e053f5b0dbdb3167dde9d8124335896",
        size: 12_603_724,
        licence: "Apache-2.0",
        kind: Kind::TrainedData,
        member: None,
        member_sha256: None,
        os: None,
        core: false,
    },
    Spec {
        name: "onnxruntime",
        file: "libonnxruntime.so.1.23.2",
        url: "https://files.pythonhosted.org/packages/ef/88/9cc25d2bafe6bc0d4d3c1db3ade98196d5b355c0b273e6a5dc09c5d5d0d5/onnxruntime-1.23.2-cp312-cp312-manylinux_2_27_x86_64.manylinux_2_28_x86_64.whl",
        sha256: "0f9b4ae77f8e3c9bee50c27bc1beede83f786fe1d52e99ac85aa8d65a01e9b77",
        size: 17_382_649,
        licence: "MIT",
        kind: Kind::Runtime,
        member: Some("onnxruntime/capi/libonnxruntime.so.1.23.2"),
        member_sha256: Some("718c3fb0785d5ea06061b92c32ce4ad35be1bd4c71ae6192efe06f1ab21f0f8a"),
        os: Some("linux"),
        core: true,
    },
    Spec {
        name: "onnxruntime",
        file: "onnxruntime.dll",
        url: "https://files.pythonhosted.org/packages/c0/b4/569d298f9fc4d286c11c45e85d9ffa9e877af12ace98af8cab52396e8f46/onnxruntime-1.23.2-cp312-cp312-win_amd64.whl",
        sha256: "25de5214923ce941a3523739d34a520aac30f21e631de53bba9174dc9c004435",
        size: 13_470_528,
        licence: "MIT",
        kind: Kind::Runtime,
        member: Some("onnxruntime/capi/onnxruntime.dll"),
        member_sha256: Some("462ea8e85b881b26388c595f96b1b9b39e57565aa4725fe29136695c1ead179f"),
        os: Some("windows"),
        core: true,
    },
];

/// The entry for `name` on this OS.
pub fn spec(name: &str) -> Option<&'static Spec> {
    MANIFEST.iter().find(|s| s.name == name && s.for_this_os())
}

/// Folders that may hold models, in search order:
/// 1. `<exe dir>/models` when it exists (the portable zip ships the core pack there);
/// 2. `INSTACONVERT_MODELS_DIR`;
/// 3. `<data dir>/models`, where the data dir is `INSTACONVERT_DATA_DIR` or
///    `%LOCALAPPDATA%\InstaConvert` (`$XDG_DATA_HOME` or `~/.local/share/InstaConvert` elsewhere).
pub fn dirs() -> Vec<PathBuf> {
    let exe = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf));
    dirs_from(exe.as_deref(), std::env::var_os("INSTACONVERT_MODELS_DIR"), data_models_dir())
}

fn dirs_from(exe_dir: Option<&Path>, env: Option<std::ffi::OsString>, data: PathBuf) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    if let Some(d) = exe_dir.map(|d| d.join("models")).filter(|d| d.is_dir()) {
        v.push(d);
    }
    v.extend(env.map(PathBuf::from));
    v.push(data);
    v.dedup();
    v
}

fn data_models_dir() -> PathBuf {
    let data = std::env::var_os("INSTACONVERT_DATA_DIR").map(PathBuf::from).unwrap_or_else(|| {
        let base = std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("XDG_DATA_HOME"))
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .unwrap_or_else(std::env::temp_dir);
        base.join("InstaConvert")
    });
    data.join("models")
}

/// The first model folder ([`dirs`]): `<exe dir>/models` if it exists, else
/// `INSTACONVERT_MODELS_DIR`, else the data folder.
pub fn dir() -> PathBuf {
    dirs().into_iter().next().unwrap_or_else(data_models_dir)
}

/// Where downloads go: `INSTACONVERT_MODELS_DIR`, else the data folder. Never the exe
/// folder, which may be read-only (Program Files, MSIX).
pub fn download_dir() -> PathBuf {
    std::env::var_os("INSTACONVERT_MODELS_DIR").map(PathBuf::from).unwrap_or_else(data_models_dir)
}

pub fn sha256_file(p: &Path) -> std::io::Result<String> {
    let mut f = std::fs::File::open(p)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Files already hashed in this process (path → ok), so engines can ask often.
static CHECKED: Mutex<Vec<(PathBuf, bool)>> = Mutex::new(Vec::new());

/// Path of the cached file if it exists and its sha256 matches. Never downloads.
/// Searches every folder of [`dirs`] in order; the first file with the right hash wins.
pub fn present(name: &str) -> Option<PathBuf> {
    let s = spec(name)?;
    dirs().into_iter().find_map(|d| checked(&d.join(s.file), s.file_sha256()))
}

fn checked(p: &Path, sha: &str) -> Option<PathBuf> {
    if let Ok(v) = CHECKED.lock()
        && let Some((_, ok)) = v.iter().find(|(q, _)| q == p)
    {
        return ok.then(|| p.to_path_buf());
    }
    if !p.is_file() {
        return None;
    }
    let ok = sha256_file(p).is_ok_and(|h| h == sha);
    if let Ok(mut v) = CHECKED.lock() {
        v.push((p.to_path_buf(), ok));
    }
    ok.then(|| p.to_path_buf())
}

#[derive(Debug)]
pub enum FetchError {
    Io(String),
    /// curl failed (exit code, stderr).
    Transport(String),
    /// Wrong size or hash: the partial file was deleted.
    Integrity {
        expected: String,
        got: String,
    },
    NoSuchModel(String),
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FetchError::Io(e) => write!(f, "io: {e}"),
            FetchError::Transport(e) => write!(f, "download: {e}"),
            FetchError::Integrity { expected, got } => write!(f, "sha256 mismatch: expected {expected}, got {got}"),
            FetchError::NoSuchModel(n) => write!(f, "no model named {n:?} for this OS"),
        }
    }
}

impl std::error::Error for FetchError {}

fn io(e: impl std::fmt::Display) -> FetchError {
    FetchError::Io(e.to_string())
}

#[cfg(feature = "fetch")]
/// Moves bytes from `url` to `dest`, appending when `dest` already holds a prefix.
pub trait Transport {
    fn fetch(&self, url: &str, dest: &Path, resume_from: u64) -> Result<(), FetchError>;
}

#[cfg(feature = "fetch")]
/// The system `curl`: follows redirects, honours `HTTPS_PROXY`, resumes with `-C`.
pub struct Curl;

#[cfg(feature = "fetch")]
impl Transport for Curl {
    fn fetch(&self, url: &str, dest: &Path, resume_from: u64) -> Result<(), FetchError> {
        let exe = if cfg!(windows) { "curl.exe" } else { "curl" };
        let mut c = std::process::Command::new(exe);
        c.args(["--fail", "--location", "--silent", "--show-error", "--retry", "3", "--proto", "=https", "--proto-redir", "=https"]);
        if resume_from > 0 {
            c.args(["--continue-at", &resume_from.to_string()]);
        }
        if let Ok(ca) = std::env::var("CURL_CA_BUNDLE").or_else(|_| std::env::var("SSL_CERT_FILE")) {
            c.args(["--cacert", &ca]);
        }
        c.arg("--output").arg(dest).arg(url);
        let out = c.output().map_err(|e| FetchError::Transport(format!("{exe}: {e}")))?;
        if out.status.success() { Ok(()) } else { Err(FetchError::Transport(format!("{} {}", out.status, String::from_utf8_lossy(&out.stderr).trim()))) }
    }
}

#[cfg(feature = "fetch")]
fn part_path(dest: &Path) -> PathBuf {
    let mut s = dest.as_os_str().to_owned();
    s.push(".part");
    PathBuf::from(s)
}

#[cfg(feature = "fetch")]
/// Download `url` into `dest` with resume, then check size and sha256.
/// A partial file survives an interrupted call and is resumed by the next one;
/// a file that fails the check is deleted, never kept.
pub fn download(t: &dyn Transport, url: &str, dest: &Path, size: u64, sha256: &str) -> Result<(), FetchError> {
    if let Some(d) = dest.parent() {
        std::fs::create_dir_all(d).map_err(io)?;
    }
    let part = part_path(dest);
    let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if have > size {
        std::fs::remove_file(&part).map_err(io)?;
    }
    let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if have < size {
        let r = t.fetch(url, &part, have);
        if r.is_err() && have > 0 {
            // The server may refuse ranges: start over once.
            let _ = std::fs::remove_file(&part);
            t.fetch(url, &part, 0)?;
        } else {
            r?;
        }
    }
    let got_size = std::fs::metadata(&part).map(|m| m.len()).map_err(io)?;
    let got = sha256_file(&part).map_err(io)?;
    if got_size != size || got != sha256 {
        let _ = std::fs::remove_file(&part);
        return Err(FetchError::Integrity { expected: format!("{sha256} ({size} B)"), got: format!("{got} ({got_size} B)") });
    }
    std::fs::rename(&part, dest).map_err(io)?;
    Ok(())
}

#[cfg(feature = "fetch")]
/// Make `name` present (in [`download_dir()`] unless already found): download (resuming), check the hash, and extract archive members.
pub fn ensure(name: &str, t: &dyn Transport) -> Result<PathBuf, FetchError> {
    let s = spec(name).ok_or_else(|| FetchError::NoSuchModel(name.into()))?;
    if let Some(p) = present(name) {
        return Ok(p);
    }
    let d = download_dir();
    let dest = d.join(s.file);
    match s.member {
        None => download(t, s.url, &dest, s.size, s.sha256)?,
        Some(member) => {
            let arch = d.join(format!("{}.download", s.file));
            if !(arch.is_file() && sha256_file(&arch).is_ok_and(|h| h == s.sha256)) {
                download(t, s.url, &arch, s.size, s.sha256)?;
            }
            extract(&arch, member, &dest)?;
            let got = sha256_file(&dest).map_err(io)?;
            if got != s.file_sha256() {
                let _ = std::fs::remove_file(&dest);
                return Err(FetchError::Integrity { expected: s.file_sha256().into(), got });
            }
            let _ = std::fs::remove_file(&arch);
        }
    }
    if let Ok(mut v) = CHECKED.lock() {
        v.retain(|(p, _)| *p != dest);
    }
    present(name).ok_or_else(|| FetchError::Io(format!("{} not usable after download", dest.display())))
}

#[cfg(feature = "fetch")]
fn extract(archive: &Path, member: &str, dest: &Path) -> Result<(), FetchError> {
    let f = std::fs::File::open(archive).map_err(io)?;
    let mut z = zip::ZipArchive::new(f).map_err(io)?;
    let mut m = z.by_name(member).map_err(|e| FetchError::Io(format!("{member}: {e}")))?;
    let tmp = part_path(dest);
    let mut out = std::fs::File::create(&tmp).map_err(io)?;
    std::io::copy(&mut m, &mut out).map_err(io)?;
    drop(out);
    std::fs::rename(&tmp, dest).map_err(io)
}

/// Install a file obtained some other way (e.g. a CI build artefact) after checking it
/// against the manifest. Used to seed caches; refuses anything that does not match.
pub fn install_checked(name: &str, src: &Path) -> Result<PathBuf, FetchError> {
    let s = spec(name).ok_or_else(|| FetchError::NoSuchModel(name.into()))?;
    let got = sha256_file(src).map_err(io)?;
    let want = s.file_sha256();
    if got != want {
        return Err(FetchError::Integrity { expected: want.into(), got });
    }
    let dest = download_dir().join(s.file);
    std::fs::create_dir_all(download_dir()).map_err(io)?;
    std::fs::copy(src, &dest).map_err(io)?;
    if let Ok(mut v) = CHECKED.lock() {
        v.retain(|(p, _)| *p != dest);
    }
    Ok(dest)
}

/// Names of the core pack for this OS (unique, manifest order).
pub fn core_names() -> Vec<&'static str> {
    let mut v: Vec<&'static str> = Vec::new();
    for s in MANIFEST.iter().filter(|s| s.core && s.for_this_os()) {
        if !v.contains(&s.name) {
            v.push(s.name);
        }
    }
    v
}

/// Total bytes to download for `names` that are not yet present.
pub fn pending_bytes(names: &[&str]) -> u64 {
    names.iter().filter(|n| present(n).is_none()).filter_map(|n| spec(n)).map(|s| s.size).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "fetch")]
    use std::cell::Cell;

    #[cfg(feature = "fetch")]
    /// Serves `data` from memory, optionally cutting the first transfer short.
    struct Fake {
        data: Vec<u8>,
        cut_at: Cell<Option<usize>>,
        calls: Cell<u32>,
    }

    #[cfg(feature = "fetch")]
    impl Transport for Fake {
        fn fetch(&self, _url: &str, dest: &Path, from: u64) -> Result<(), FetchError> {
            use std::io::Write;
            self.calls.set(self.calls.get() + 1);
            let mut f = std::fs::OpenOptions::new().create(true).append(true).open(dest).unwrap();
            assert_eq!(f.metadata().unwrap().len(), from, "resume offset matches the partial file");
            let end = self.cut_at.take().unwrap_or(self.data.len());
            f.write_all(&self.data[from as usize..end]).unwrap();
            if end < self.data.len() { Err(FetchError::Transport("connection reset".into())) } else { Ok(()) }
        }
    }

    #[cfg(feature = "fetch")]
    fn sha(b: &[u8]) -> String {
        hex(&Sha256::digest(b))
    }

    #[cfg(feature = "fetch")]
    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ic-models-test-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[cfg(feature = "fetch")]
    #[test]
    fn resumes_after_a_cut_and_checks_hash() {
        let data: Vec<u8> = (0..100_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let d = tmp("resume");
        let dest = d.join("m.onnx");
        let t = Fake { data: data.clone(), cut_at: Cell::new(Some(30_000)), calls: Cell::new(0) };
        // First call is cut: the partial file stays for the next call.
        assert!(download(&t, "u", &dest, data.len() as u64, &sha(&data)).is_err());
        assert_eq!(std::fs::metadata(part_path(&dest)).unwrap().len(), 30_000);
        download(&t, "u", &dest, data.len() as u64, &sha(&data)).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), data);
        assert!(!part_path(&dest).exists());
    }

    #[cfg(feature = "fetch")]
    #[test]
    fn wrong_hash_is_deleted_not_kept() {
        let data = b"not the model".to_vec();
        let d = tmp("hash");
        let dest = d.join("m.onnx");
        let t = Fake { data: data.clone(), cut_at: Cell::new(None), calls: Cell::new(0) };
        let e = download(&t, "u", &dest, data.len() as u64, &"0".repeat(64)).unwrap_err();
        assert!(matches!(e, FetchError::Integrity { .. }));
        assert!(!dest.exists() && !part_path(&dest).exists());
    }

    #[test]
    fn exe_models_folder_comes_first_when_it_exists() {
        let root = std::env::temp_dir().join(format!("ic-models-dirs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (exe, data) = (root.join("app"), root.join("data/models"));
        std::fs::create_dir_all(&exe).unwrap();
        let env = Some(std::ffi::OsString::from(root.join("env")));
        // No <exe>/models: the env override, then the data folder.
        assert_eq!(dirs_from(Some(&exe), env.clone(), data.clone()), vec![root.join("env"), data.clone()]);
        assert_eq!(dirs_from(Some(&exe), None, data.clone()), vec![data.clone()]);
        // The portable zip ships <exe>/models: it is searched first, with no env var set.
        std::fs::create_dir_all(exe.join("models")).unwrap();
        assert_eq!(dirs_from(Some(&exe), env, data.clone()), vec![exe.join("models"), root.join("env"), data.clone()]);
        assert_eq!(dirs_from(Some(&exe), None, data.clone())[0], exe.join("models"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn manifest_is_pinned() {
        for s in MANIFEST {
            assert_eq!(s.sha256.len(), 64, "{}", s.name);
            assert!(s.sha256.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()), "{}", s.name);
            assert!(s.url.starts_with("https://"), "{}", s.name);
            assert!(!s.url.contains("/main/") && !s.url.contains("/master/"), "{} must pin a revision", s.name);
            assert!(["Apache-2.0", "MIT", "BSD-3-Clause"].contains(&s.licence), "{}", s.name);
            assert!(s.size > 0);
            assert_eq!(s.member.is_some(), s.member_sha256.is_some(), "{}: an extracted member needs its own pin", s.name);
            // Models only as ONNX; the one exception is Tesseract's own container (Kind::TrainedData).
            match s.kind {
                Kind::Onnx => assert!(s.file.ends_with(".onnx"), "models only as ONNX: {}", s.name),
                Kind::TrainedData => assert!(s.file.ends_with(".traineddata") && !s.core, "{}: tessdata is a high-accuracy download", s.name),
                Kind::Runtime => {}
            }
        }
        assert!(core_names().contains(&"onnxruntime"));
        for n in [TESSDATA_BEST_ENG, TESSDATA_BEST_ARA] {
            assert_eq!(spec(n).map(|s| s.kind), Some(Kind::TrainedData), "{n}");
        }
    }
}
