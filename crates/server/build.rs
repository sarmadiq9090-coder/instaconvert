//! Generates `mod` lines for every file in src/routes/ (no central list to edit)
//! and the list of UI features (every ui/features/*/feature.json).
use std::fmt::Write;

fn main() {
    let dir = std::path::Path::new("src/routes");
    println!("cargo:rerun-if-changed=src/routes");
    let mut names: Vec<String> =
        std::fs::read_dir(dir).unwrap().flatten().filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".rs")).map(String::from)).collect();
    names.sort();
    let mut s = String::new();
    for n in &names {
        // Not canonicalize(): on Windows that yields \\?\ verbatim paths.
        let path = format!("{}/src/routes/{n}.rs", std::env::var("CARGO_MANIFEST_DIR").unwrap());
        writeln!(s, "#[path = {path:?}]\npub mod {n};").unwrap();
    }
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    std::fs::write(out.join("routes_gen.rs"), s).unwrap();

    let ui = std::path::Path::new("../../ui/features");
    println!("cargo:rerun-if-changed=../../ui/features");
    let mut feats: Vec<String> = std::fs::read_dir(ui)
        .map(|r| r.flatten().filter(|e| e.path().join("feature.json").is_file()).filter_map(|e| e.file_name().to_str().map(String::from)).collect())
        .unwrap_or_default();
    feats.sort();
    std::fs::write(out.join("features_gen.rs"), format!("pub const FEATURES: &[&str] = &{feats:?};\n")).unwrap();
}
