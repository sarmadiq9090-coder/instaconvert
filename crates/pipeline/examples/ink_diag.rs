//! What the ink a text layer does not cover gives, per file, in totals only.
//!
//! ```sh
//! cargo run --release -p pipeline --example ink_diag -- <folder of PDFs> [fast|accurate]
//! ```
//! Needs `PDFIUM_DIR` and `INSTACONVERT_MODELS_DIR`. It prints counts, a mean confidence and a
//! time, never text, a value or a name: files, in subfolders too, are numbered in sorted order, and
//! an error or panic is only counted. Each PDF is parsed in this process, with no sandbox: a
//! developer's tool, not part of the app.

extern crate engine_indic_digits;
extern crate engine_ppocr;

use std::path::PathBuf;
use std::process::ExitCode;

use model::Mode;
use pipeline::{InkStats, ink_stats};

/// One file's totals: (pages, pages with a text layer, ink, ms).
fn one_file(path: &std::path::Path, lib: &std::path::Path, mode: Mode) -> Option<(usize, usize, InkStats, u128)> {
    let bytes = std::fs::read(path).ok()?;
    let doc = pdf::decode(&bytes, None, lib).ok()?;
    let t = std::time::Instant::now();
    let mut ink = InkStats::default();
    let mut layered = 0;
    for p in doc.pages.iter().filter(|p| !p.chars.is_empty()) {
        layered += 1;
        ink.add(&ink_stats(p, mode));
    }
    Some((doc.pages.len(), layered, ink, t.elapsed().as_millis()))
}

fn line(label: &str, pages: usize, layered: usize, s: &InkStats, ms: u128) {
    let mean = if s.reads == 0 { 0.0 } else { s.p_sum / s.reads as f32 };
    println!(
        "{label}: pages={pages} text_pages={layered} uncovered_lines={} read_with_digit={} read_letters_only={} of_those_unclear={} no_usable_read={} mean_confidence={mean:.3} ms={ms}",
        s.uncovered, s.with_digit, s.letters, s.unclear, s.unusable
    );
}

fn pdfs_under(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
    for p in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
        if p.is_dir() {
            pdfs_under(&p, out);
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("pdf")) {
            out.push(p);
        }
    }
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(dir) = args.next().map(PathBuf::from) else {
        eprintln!("usage: ink_diag <folder of PDFs> [fast|accurate]");
        return ExitCode::from(2);
    };
    let mode = if args.next().as_deref() == Some("accurate") { Mode::Accurate } else { Mode::Fast };
    let Some(lib) = std::env::var_os("PDFIUM_DIR").map(PathBuf::from) else {
        eprintln!("set PDFIUM_DIR");
        return ExitCode::from(2);
    };
    if [model::Slot::Text, model::Slot::NumA, model::Slot::NumB, model::Slot::IndicA, model::Slot::IndicB].iter().any(|s| model::engine(*s).is_none()) {
        eprintln!("readers unavailable: set INSTACONVERT_MODELS_DIR");
        return ExitCode::from(3);
    }
    let mut files = Vec::new();
    pdfs_under(&dir, &mut files);
    files.sort();
    // A panic's message can quote what it was reading.
    std::panic::set_hook(Box::new(|_| {}));
    let (mut pages, mut layered, mut ms, mut failed) = (0, 0, 0, 0);
    let mut all = InkStats::default();
    for (i, f) in files.iter().enumerate() {
        match std::panic::catch_unwind(|| one_file(f, &lib, mode)) {
            Ok(Some((p, l, s, t))) => {
                line(&format!("file {}", i + 1), p, l, &s, t);
                (pages, layered, ms) = (pages + p, layered + l, ms + t);
                all.add(&s);
            }
            _ => {
                println!("file {}: not read", i + 1);
                failed += 1;
            }
        }
    }
    line(&format!("TOTAL files={} not_read={failed}", files.len()), pages, layered, &all, ms);
    ExitCode::SUCCESS
}
