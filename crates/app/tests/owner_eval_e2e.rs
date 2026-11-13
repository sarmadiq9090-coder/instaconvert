//! End to end: `instaconvert --cli owner-eval` on SYNTHETIC text-layer statement PDFs.
//!
//! The PDFs are written here by a minimal PDF writer (Helvetica, WinAnsi, a real text layer), with a
//! reconciling running balance and a totals row. Every fixture string (amounts, dates, names, file
//! names) is then searched for in the metrics file, stdout and stderr: none may appear.

use std::path::{Path, PathBuf};
use std::process::Command;

const EXE: &str = env!("CARGO_BIN_EXE_instaconvert");
const HOLDER: &str = "Synthetic Trading Co";
const ACCOUNT: &str = "Account 4417-0098-2231";
const ROWS_PER_PAGE: usize = 24;
const PAGES: usize = 2;

/// A temp data dir, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> TempDir {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let p = std::env::temp_dir().join(format!("ic-oe-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&p).unwrap();
        TempDir(p)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Deterministic pseudo-random numbers (no dependency, no real data).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
}

/// Minor units to "12,345.67" (always ≥ 1,000.00 here, so the comma makes a fixture unmistakable).
fn money(minor: i64) -> String {
    let (int, frac) = (minor / 100, minor % 100);
    let digits = int.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    format!("{out}.{frac:02}")
}

/// Helvetica advance widths (1/1000 em) for the characters right-aligned numbers use.
fn text_width(s: &str, size: f64) -> f64 {
    s.chars().map(|c| if c.is_ascii_digit() { 556.0 } else { 278.0 }).sum::<f64>() * size / 1000.0
}

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('(', "\\(").replace(')', "\\)")
}

fn text_at(ops: &mut String, x: f64, y: f64, size: f64, s: &str) {
    ops.push_str(&format!("BT /F1 {size} Tf {x:.2} {y:.2} Td ({}) Tj ET\n", esc(s)));
}

/// Build one synthetic statement: returns the PDF bytes and every string it shows.
fn statement(seed: u64, rows_per_page: usize, pages: usize) -> (Vec<u8>, Vec<String>) {
    let mut rng = Lcg(seed);
    let mut shown = vec![HOLDER.to_string(), ACCOUNT.to_string()];
    let mut balance: i64 = 50_000_000 + (rng.next() % 100_000) as i64 * 100;
    let opening = balance;
    let (mut total_dr, mut total_cr) = (0i64, 0i64);
    let size = 9.0;
    let (x_date, x_desc, r_debit, r_credit, r_bal) = (40.0, 110.0, 380.0, 460.0, 555.0);
    let mut contents = Vec::new();
    let mut day = 1u64;
    for page in 0..pages {
        let mut ops = String::from("0.6 w\n");
        let mut y = 790.0;
        let mut baselines: Vec<f64> = Vec::new();
        if page == 0 {
            text_at(&mut ops, x_date, y, 11.0, HOLDER);
            text_at(&mut ops, x_date, y - 14.0, size, ACCOUNT);
            y -= 34.0;
        }
        for (h, x, right) in
            [("Date", x_date, false), ("Description", x_desc, false), ("Debit", r_debit, true), ("Credit", r_credit, true), ("Balance", r_bal, true)]
        {
            text_at(&mut ops, if right { x - text_width(h, size) - 4.0 * size / 9.0 } else { x }, y, size, h);
        }
        baselines.push(y);
        y -= 16.0;
        if page == 0 {
            let b = money(balance);
            text_at(&mut ops, x_desc, y, size, "Opening balance");
            text_at(&mut ops, r_bal - text_width(&b, size), y, size, &b);
            shown.push(b);
            baselines.push(y);
            y -= 14.0;
        }
        for _ in 0..rows_per_page {
            let date = format!("{:02}/{:02}/2026", 1 + day % 28, 1 + (day / 28) % 12);
            day += 1;
            let amount = 100_000 + (rng.next() % 900_000) as i64;
            let debit = rng.next().is_multiple_of(2);
            let desc =
                if debit { format!("Payment ref SYN{}", 70_000 + rng.next() % 9_000) } else { format!("Deposit ref SYN{}", 80_000 + rng.next() % 9_000) };
            if debit {
                balance -= amount;
                total_dr += amount;
            } else {
                balance += amount;
                total_cr += amount;
            }
            let (a, b) = (money(amount), money(balance));
            text_at(&mut ops, x_date, y, size, &date);
            text_at(&mut ops, x_desc, y, size, &desc);
            let r = if debit { r_debit } else { r_credit };
            text_at(&mut ops, r - text_width(&a, size), y, size, &a);
            text_at(&mut ops, r_bal - text_width(&b, size), y, size, &b);
            shown.extend([date, desc, a, b]);
            baselines.push(y);
            y -= 14.0;
        }
        if page + 1 == pages {
            let (d, c, b) = (money(total_dr), money(total_cr), money(balance));
            text_at(&mut ops, x_desc, y, size, "Total");
            text_at(&mut ops, r_debit - text_width(&d, size), y, size, &d);
            text_at(&mut ops, r_credit - text_width(&c, size), y, size, &c);
            text_at(&mut ops, r_bal - text_width(&b, size), y, size, &b);
            shown.extend([d, c, b]);
            baselines.push(y);
        }
        // A full ruled grid (the pipeline reads ruled statements as tables): a line above the header,
        // one under every row, and the column borders.
        let top = baselines[0] + 11.0;
        let bottom = baselines[baselines.len() - 1] - 4.0;
        let (left, right) = (x_date - 4.0, r_bal + 5.0);
        ops.push_str(&format!("{left} {top:.2} m {right} {top:.2} l S\n"));
        for b in &baselines {
            ops.push_str(&format!("{left} {:.2} m {right} {:.2} l S\n", b - 4.0, b - 4.0));
        }
        for x in [left, x_desc - 4.0, r_debit - 78.0, r_debit + 4.0, r_credit + 4.0, right] {
            ops.push_str(&format!("{x:.2} {top:.2} m {x:.2} {bottom:.2} l S\n"));
        }
        contents.push(ops);
    }
    assert_eq!(opening - total_dr + total_cr, balance, "the fixture reconciles");
    (pdf(&contents), shown)
}

/// A minimal multi-page PDF: catalog, pages, one Helvetica font, one content stream per page.
fn pdf(contents: &[String]) -> Vec<u8> {
    let n = contents.len();
    // Objects: 1 catalog, 2 pages, 3 font, then (page, content) pairs.
    let kids: String = (0..n).map(|i| format!("{} 0 R ", 4 + 2 * i)).collect();
    let mut objs = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        format!("<< /Type /Pages /Kids [{kids}] /Count {n} >>"),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_string(),
    ];
    for (i, c) in contents.iter().enumerate() {
        objs.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>", 5 + 2 * i));
        objs.push(format!("<< /Length {} >>\nstream\n{c}\nendstream", c.len()));
    }
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offs = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offs.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offs {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes());
    out
}

/// Fill `<data>/owner-eval/in/` with `count` statements; returns every fixture string.
fn fixtures(data: &Path, count: usize) -> Vec<String> {
    let dir = data.join("owner-eval").join("in");
    std::fs::create_dir_all(&dir).unwrap();
    let mut strings = Vec::new();
    for i in 0..count {
        let name = format!("synthetic-statement-{i:02}.pdf");
        let (bytes, shown) = statement(0x5EED + i as u64, ROWS_PER_PAGE, PAGES);
        std::fs::write(dir.join(&name), bytes).unwrap();
        strings.push(name.clone());
        strings.push(name.trim_end_matches(".pdf").to_string());
        strings.extend(shown);
    }
    strings
}

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn run(data: &Path, args: &[&str]) -> Run {
    let out = Command::new(EXE).arg("--cli").args(args).env("INSTACONVERT_DATA_DIR", data).env_remove("RUST_BACKTRACE").output().expect("run instaconvert");
    Run { code: out.status.code(), stdout: String::from_utf8_lossy(&out.stdout).into_owned(), stderr: String::from_utf8_lossy(&out.stderr).into_owned() }
}

fn metrics_path(data: &Path) -> PathBuf {
    data.join("owner-eval").join("out").join("owner-eval-metrics.json")
}

fn assert_no_fixture_strings(fixture: &[String], texts: &[(&str, &str)]) {
    for (what, text) in texts {
        for s in fixture {
            assert!(!text.contains(s.as_str()), "a fixture string leaked into {what}");
        }
        // The data dir path itself is a path: it must not be printed either.
        assert!(!text.contains("ic-oe-"), "a path leaked into {what}");
    }
}

fn assert_work_empty(data: &Path) {
    let work = data.join("owner-eval").join("work");
    if work.exists() {
        assert_eq!(std::fs::read_dir(&work).unwrap().count(), 0, "owner-eval/work is empty afterwards");
    }
}

#[test]
#[ignore = "needs owner-eval A+B integration and pdfium"]
fn owner_eval_end_to_end() {
    let tmp = TempDir::new("ok");
    let fixture = fixtures(&tmp.0, 6);

    let r = run(&tmp.0, &["owner-eval"]);
    assert_eq!(r.code, Some(0), "owner-eval exit code");
    let path = metrics_path(&tmp.0);
    let metrics = std::fs::read_to_string(&path).expect("metrics file written");
    assert!(metrics.len() <= model::owner_eval::METRICS_MAX_BYTES);
    assert_eq!(model::owner_eval::verify(&metrics), Ok(()));
    let m: model::owner_eval::OwnerEvalMetrics = serde_json::from_str(&metrics).unwrap();
    assert_eq!(m.status, "ok", "6 documents of ~250 cells are enough");

    let v = run(&tmp.0, &["verify-metrics", path.to_str().unwrap()]);
    assert_eq!(v.code, Some(0), "verify-metrics accepts the file");

    assert_no_fixture_strings(
        &fixture,
        &[("the metrics file", &metrics), ("stdout", &r.stdout), ("stderr", &r.stderr), ("verify stdout", &v.stdout), ("verify stderr", &v.stderr)],
    );
    let out_files: Vec<_> = std::fs::read_dir(path.parent().unwrap()).unwrap().collect();
    assert_eq!(out_files.len(), 1, "nothing but the metrics file is written to out/");
    assert_work_empty(&tmp.0);
    assert!(tmp.0.join("owner-eval").join("LOCK").exists(), "owner-eval/LOCK exists");
    // Input is read-only: the PDFs are still there, unchanged in number.
    assert_eq!(std::fs::read_dir(tmp.0.join("owner-eval").join("in")).unwrap().count(), 6);

    // A tampered file is refused with a fixed code.
    let bad = tmp.0.join("bad-metrics.json");
    std::fs::write(&bad, metrics.replacen('{', "{\"note\":\"x\",", 1)).unwrap();
    let v = run(&tmp.0, &["verify-metrics", bad.to_str().unwrap()]);
    assert_ne!(v.code, Some(0), "verify-metrics refuses a free string");

    // Below the thresholds: too_small, still a valid file.
    let small = TempDir::new("small");
    let fixture = fixtures(&small.0, 2);
    let r = run(&small.0, &["owner-eval"]);
    assert_eq!(r.code, Some(0), "owner-eval exit code (too_small)");
    let metrics = std::fs::read_to_string(metrics_path(&small.0)).expect("metrics file written");
    assert_eq!(model::owner_eval::verify(&metrics), Ok(()));
    let m: model::owner_eval::OwnerEvalMetrics = serde_json::from_str(&metrics).unwrap();
    assert_eq!(m.status, "too_small");
    assert!(m.pages_used_rate.is_none() && m.by_engine.is_empty() && m.digit_confusion.is_empty());
    assert_no_fixture_strings(&fixture, &[("the metrics file", &metrics), ("stdout", &r.stdout), ("stderr", &r.stderr)]);
    assert_work_empty(&small.0);
}

/// The fixture generator itself (runs without pdfium): valid structure, reconciling, enough cells.
#[test]
fn synthetic_statement_fixture_is_well_formed() {
    let (bytes, shown) = statement(0x5EED, ROWS_PER_PAGE, PAGES);
    assert!(bytes.starts_with(b"%PDF-1.4") && bytes.ends_with(b"%%EOF\n"));
    assert_eq!(String::from_utf8_lossy(&bytes).matches("/Type /Page ").count(), PAGES);
    // 5 columns x 48 rows = 240 cells per statement, so 5 statements pass MIN_CELLS.
    assert!(5 * 5 * ROWS_PER_PAGE * PAGES >= model::owner_eval::MIN_CELLS as usize);
    assert!(shown.iter().any(|s| s.contains(',') && s.contains('.')));
    assert_eq!(money(12_345_678), "123,456.78");
    assert_eq!(money(100_000), "1,000.00");
    // Keep a copy for a manual look (pdftotext) when asked to.
    if let Some(dir) = std::env::var_os("OWNER_EVAL_FIXTURE_OUT") {
        std::fs::write(Path::new(&dir).join("synthetic-statement.pdf"), &bytes).unwrap();
    }
}
