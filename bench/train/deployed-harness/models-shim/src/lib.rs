//! `crates/models` unchanged (compiled from its own file), except [`present`]:
//! `HARNESS_MODEL_OVERRIDE="<manifest name>=<path>[;...]"` makes `present(<name>)` return
//! `<path>` without the pinned-sha256 check. Every other name, and every other function,
//! is the upstream code.

#[path = "../../../../crates/models/src/lib.rs"]
#[allow(dead_code, clippy::all)]
mod upstream;

pub use upstream::*;

use std::path::PathBuf;
use std::sync::OnceLock;

/// (manifest name, file) pairs from `HARNESS_MODEL_OVERRIDE`.
pub fn overrides() -> &'static [(String, PathBuf)] {
    static O: OnceLock<Vec<(String, PathBuf)>> = OnceLock::new();
    O.get_or_init(|| {
        let Some(v) = std::env::var_os("HARNESS_MODEL_OVERRIDE") else { return vec![] };
        v.to_string_lossy()
            .split(';')
            .filter(|s| !s.is_empty())
            .filter_map(|kv| kv.split_once('=').map(|(k, p)| (k.trim().to_string(), PathBuf::from(p.trim()))))
            .collect()
    })
}

/// Upstream `present`, unless the harness overrides this model name.
pub fn present(name: &str) -> Option<PathBuf> {
    if let Some((_, p)) = overrides().iter().find(|(n, _)| n == name) {
        return p.is_file().then(|| p.clone());
    }
    upstream::present(name)
}
