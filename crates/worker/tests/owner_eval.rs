//! Owner-eval on SYNTHETIC text-layer statements: the text layer is the truth, fake OCR readers
//! read the same cells back (an oracle over the truth's cell boxes, with planted mistakes).
//! Needs pdfium (`PDFIUM_DIR`); skipped without it.

// Link the checks so their registrations are present.
extern crate check_agreement;
extern crate check_balance;
extern crate check_dates;
extern crate check_numbers;
extern crate check_totals;

use std::path::PathBuf;
use std::sync::Mutex;

use linkme::distributed_slice;
use model::owner_eval::{ErrorCategory, FieldType, OwnerEvalCounters};
use model::{ENGINES, Engine, Hints, Mode, PageInput, Placement, Read, ReadSink, Slot};
use worker::Request;

/// (page, cell box, text) of every truth cell; the fake readers answer from it.
static ORACLE: Mutex<Vec<(u32, [u32; 4], String)>> = Mutex::new(Vec::new());
/// Planted mistakes: (truth text, what both number readers say).
static MISTAKES: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
/// The cases share the fake readers: one at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

struct Fake {
    id: &'static str,
    tag: &'static str,
    slot: Slot,
}

impl Engine for Fake {
    fn id(&self) -> &'static str {
        self.id
    }
    fn placement(&self) -> Placement {
        Placement::Worker
    }
    fn slot(&self) -> Slot {
        self.slot
    }
    fn read(&self, page: &PageInput<'_>, _: &Hints, out: &mut dyn ReadSink) -> Result<(), String> {
        if matches!(self.slot, Slot::IndicA | Slot::IndicB) {
            return Ok(());
        }
        let oracle = ORACLE.lock().unwrap_or_else(|e| e.into_inner());
        let mistakes = MISTAKES.lock().unwrap_or_else(|e| e.into_inner());
        for j in page.cells {
            let [x, y, w, h] = j.bbox;
            let inside = |b: &[u32; 4]| {
                let (cx, cy) = (b[0] + b[2] / 2, b[1] + b[3] / 2);
                cx >= x && cx <= x + w && cy >= y && cy <= y + h
            };
            let Some((_, _, t)) = oracle.iter().find(|(p, b, _)| *p == page.page && inside(b)) else { continue };
            let is_number = self.slot != Slot::Text;
            let raw = mistakes.iter().find(|(from, _)| is_number && from == t).map_or(t.clone(), |(_, to)| to.clone());
            out.push(j.idx, Read { reader: self.tag.into(), raw, p_min: 0.99, alts: vec![] });
        }
        Ok(())
    }
}

#[distributed_slice(ENGINES)]
static T: &dyn Engine = &Fake { id: "fake-text", tag: "ppocr-v5ar@test", slot: Slot::Text };
#[distributed_slice(ENGINES)]
static NA: &dyn Engine = &Fake { id: "fake-num-a", tag: "ppocr-v6s@test", slot: Slot::NumA };
#[distributed_slice(ENGINES)]
static NB: &dyn Engine = &Fake { id: "fake-num-b", tag: "ppocr-v5ar@test", slot: Slot::NumB };
#[distributed_slice(ENGINES)]
static IA: &dyn Engine = &Fake { id: "fake-indic-a", tag: "indic-test", slot: Slot::IndicA };
#[distributed_slice(ENGINES)]
static IB: &dyn Engine = &Fake { id: "fake-indic-b", tag: "indic-test", slot: Slot::IndicB };

fn pdfium_dir() -> Option<PathBuf> {
    let name = if cfg!(windows) { "pdfium.dll" } else { "libpdfium.so" };
    std::env::var_os("PDFIUM_DIR").map(PathBuf::from).filter(|d| d.join(name).is_file())
}

const HEADERS: [&str; 5] = ["Date", "Details", "Debit", "Credit", "Balance"];
/// Synthetic statement rows: date, details, debit, credit (balance follows from them).
const ROWS: [(&str, &str, &str, &str); 6] = [
    ("02/01/2026", "Salary Kiwi", "", "1,500.00"),
    ("05/01/2026", "Grocery Mango", "250.00", ""),
    ("09/01/2026", "Rent Papaya", "600.00", ""),
    ("12/01/2026", "Refund Lychee", "", "75.25"),
    ("18/01/2026", "Fuel Guava", "40.10", ""),
    ("25/01/2026", "Bonus Quince", "", "310.00"),
];

fn cents(s: &str) -> i64 {
    if s.is_empty() { 0 } else { s.replace([',', '.'], "").parse().unwrap() }
}

fn money(c: i64) -> String {
    let (u, f) = (c / 100, c % 100);
    let mut s = u.to_string();
    let mut i = s.len() as i64 - 3;
    while i > 0 {
        s.insert(i as usize, ',');
        i -= 3;
    }
    format!("{s}.{f:02}")
}

/// The statement's rows with their running balances after an opening balance row; `break_at`
/// adds 1.00 to that row's balance.
fn statement(break_at: Option<usize>) -> Vec<[String; 5]> {
    let mut bal = 100_000i64;
    let opening = [String::new(), "Opening balance".to_string(), String::new(), String::new(), money(bal)];
    std::iter::once(opening)
        .chain(ROWS.iter().enumerate().map(|(i, (d, t, dr, cr))| {
            bal += cents(cr) - cents(dr);
            let shown = if break_at == Some(i) { bal + 100 } else { bal };
            [d.to_string(), t.to_string(), dr.to_string(), cr.to_string(), money(shown)]
        }))
        .collect()
}

/// A one-table, ruled PDF per page with a text layer (Helvetica).
fn statement_pdf(pages: &[Vec<[String; 5]>]) -> Vec<u8> {
    let n = pages.len();
    let mut objs = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        format!("<< /Type /Pages /Kids [{}] /Count {n} >>", (0..n).map(|i| format!("{} 0 R", 4 + 2 * i)).collect::<Vec<_>>().join(" ")),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let xs = [30, 110, 230, 310, 390, 480];
    for (i, rows) in pages.iter().enumerate() {
        let lines = rows.len() + 1;
        let mut c = String::from("0.8 w\n");
        for r in 0..=lines {
            let y = 700 - 24 * r as i32;
            c += &format!("{} {y} m {} {y} l S\n", xs[0], xs[5]);
        }
        for x in xs {
            c += &format!("{x} 700 m {x} {} l S\n", 700 - 24 * lines as i32);
        }
        let mut text = |x: i32, y: i32, t: &str| {
            if !t.is_empty() {
                c += &format!("BT /F1 9 Tf {x} {y} Td ({t}) Tj ET\n");
            }
        };
        for (k, h) in HEADERS.iter().enumerate() {
            text(xs[k] + 5, 682, h);
        }
        for (r, row) in rows.iter().enumerate() {
            for (k, v) in row.iter().enumerate() {
                text(xs[k] + 5, 682 - 24 * (r as i32 + 1), v);
            }
        }
        objs.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 520 800] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>", 5 + 2 * i));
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

fn request() -> Request {
    Request { name: None, mode: Mode::Fast, password: None, probe: None, keep_unread: false, owner_eval: true }
}

/// Fill the oracle from the text-layer reading, plant `mistakes`, run owner-eval.
fn eval(bytes: &[u8], mistakes: &[(&str, &str)]) -> Option<(OwnerEvalCounters, model::Document)> {
    let dir = pdfium_dir()?;
    let truth = worker::convert_bytes(bytes, &Request { owner_eval: false, ..request() }, &dir).unwrap().doc;
    let cells: Vec<(u32, [u32; 4], String)> = truth
        .tables
        .iter()
        .flat_map(|t| &t.rows)
        .flat_map(|r| r.cells.iter().filter_map(move |c| c.crop_ref.as_ref().map(|k| (r.page, k.bbox, c.raw.clone()))))
        .filter(|(_, _, t)| !t.is_empty())
        .collect();
    let mut headers = Vec::new();
    for p in &truth.pages {
        for w in p.words.iter().filter(|w| HEADERS.contains(&w.text.as_str())) {
            headers.push((p.i, w.bbox, w.text.clone()));
        }
    }
    assert!(!cells.is_empty(), "the truth has cells with boxes");
    *ORACLE.lock().unwrap() = cells.into_iter().chain(headers).collect();
    *MISTAKES.lock().unwrap() = mistakes.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
    let c = worker::owner_eval::run(bytes, &request(), &dir, &mut |_| {}).unwrap();
    Some((c, truth))
}

fn total(c: &OwnerEvalCounters, f: impl Fn(&model::owner_eval::SliceCounters) -> u64) -> u64 {
    c.slices.iter().map(|s| f(&s.3)).sum()
}

#[test]
fn a_reconciling_statement_is_counted_and_carries_nothing_from_it() {
    let _g = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let bytes = statement_pdf(&[statement(None)]);
    let Some((c, truth)) = eval(&bytes, &[("250.00", "280.00")]) else {
        eprintln!("skip: pdfium not found (set PDFIUM_DIR)");
        return;
    };
    assert_eq!(truth.summary.state, model::State::Consistent, "the fixture reconciles: {:#?}", truth.flags);
    assert_eq!((c.pages_seen, c.pages_used, c.pages_gt_unusable), (1, 1, 0), "{c:?}");
    let cells = total(&c, |s| s.cells);
    // 6 rows x 5 columns, minus the 6 empty debit/credit cells, and the opening row's 2 cells.
    assert_eq!(cells, 26, "{c:?}");
    assert!(c.slices.iter().any(|s| s.1 == FieldType::Amount) && c.slices.iter().any(|s| s.1 == FieldType::Date));
    assert!(c.slices.iter().any(|s| s.1 == FieldType::Text));
    // The planted mistake is the only wrong cell: one digit substituted, 5 read as 8.
    assert_eq!(total(&c, |s| s.wrong), 1, "{c:?}");
    assert_eq!(total(&c, |s| s.errors[ErrorCategory::DigitSubstitution as usize]), 1);
    assert_eq!(total(&c, |s| s.silent), 0, "the running balance flags it");
    assert_eq!(total(&c, |s| s.char_errors), 1);
    assert_eq!(c.digit_confusion[5][8], 1);
    assert!(c.digit_confusion[0][0] > 10, "aligned matching digits count too");
    assert!(worker::owner_eval::plausible(&c, 1));
    // Nothing from the document in the answer: no amount, date, name or header.
    let json = serde_json::to_string(&c).unwrap();
    for row in statement(None) {
        for v in row.iter().filter(|v| !v.is_empty()) {
            assert!(!json.contains(v.as_str()), "{v} leaked: {json}");
            for part in v.split([' ', '/', ',']).filter(|p| p.len() >= 4) {
                assert!(!json.contains(part), "{part} leaked");
            }
        }
    }
    // (Fixed category names such as `date` are lower case: the printed headers are not.)
    for h in HEADERS {
        assert!(!json.contains(h), "{h} leaked");
    }
    let resp = serde_json::to_string(&worker::Response::OwnerEval { counters: Box::new(c) }).unwrap();
    assert!(!resp.contains("Kiwi") && !resp.contains("2026"));
}

#[test]
fn a_statement_that_does_not_reconcile_is_not_truth() {
    let _g = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let bytes = statement_pdf(&[statement(None), statement(Some(3))]);
    let Some((c, _)) = eval(&bytes, &[]) else { return };
    assert_eq!(c.pages_seen, 2);
    assert!(c.pages_gt_unusable > 0, "{c:?}");
    assert_eq!(c.pages_used + c.pages_gt_unusable, 2);
    assert_eq!(total(&c, |s| s.wrong), 0, "{c:?}");
}

#[test]
fn not_a_pdf_is_a_fixed_code() {
    let Some(dir) = pdfium_dir() else { return };
    assert_eq!(worker::owner_eval::run(b"\x89PNG\r\n\x1a\nxx", &request(), &dir, &mut |_| {}).unwrap_err(), "unsupported");
    assert_eq!(worker::owner_eval::run(b"%PDF-1.4 broken", &request(), &dir, &mut |_| {}).unwrap_err(), "corrupt");
}

#[cfg(unix)]
fn fake_worker(name: &str, answer: &[u8]) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("ic-oe-fake-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bin = dir.join("out.bin");
    let mut framed = (answer.len() as u32).to_le_bytes().to_vec();
    framed.extend_from_slice(answer);
    std::fs::write(&bin, framed).unwrap();
    let exe = dir.join("worker");
    std::fs::write(&exe, format!("#!/bin/sh\nexec /bin/cat {}\n", bin.display())).unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    exe
}

/// The parent keeps only counters that add up, and only fixed codes from errors.
#[cfg(unix)]
#[test]
fn the_parent_refuses_what_does_not_add_up() {
    let good = OwnerEvalCounters { pages_seen: 1, pages_used: 1, ..Default::default() };
    let ok = serde_json::to_vec(&worker::Response::OwnerEval { counters: Box::new(good.clone()) }).unwrap();
    let pdf = statement_pdf(&[statement(None)]);
    assert_eq!(worker::owner_eval_in_child(&fake_worker("ok", &ok), &pdf), Ok(good));
    let bad = OwnerEvalCounters { pages_seen: 1, pages_used: 2, ..Default::default() };
    let bad = serde_json::to_vec(&worker::Response::OwnerEval { counters: Box::new(bad) }).unwrap();
    assert_eq!(worker::owner_eval_in_child(&fake_worker("bad", &bad), &pdf), Err("internal"));
    let err = serde_json::to_vec(&worker::Response::Error { code: "Salary Kiwi".into(), detail: "1,500.00".into() }).unwrap();
    assert_eq!(worker::owner_eval_in_child(&fake_worker("err", &err), &pdf), Err("internal"));
    let err = serde_json::to_vec(&worker::Response::Error { code: "password".into(), detail: "x".into() }).unwrap();
    assert_eq!(worker::owner_eval_in_child(&fake_worker("pw", &err), &pdf), Err("password"));
    let extra = br#"{"status":"owner_eval","counters":{"pages_seen":0,"pages_used":0,"pages_gt_unusable":0,"slices":[],"digit_confusion":[[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0],[0,0,0,0,0,0,0,0,0,0]],"name":"x"}}"#;
    assert_eq!(worker::owner_eval_in_child(&fake_worker("extra", extra), &pdf), Err("internal"), "unknown fields refused");
}

/// The worker gets the per-run data folder and nothing else from the parent's environment.
#[cfg(unix)]
#[test]
fn the_worker_gets_the_data_folder_and_no_backtrace() {
    use std::os::unix::fs::PermissionsExt;
    let good = OwnerEvalCounters::default();
    let ok = fake_worker("env", &serde_json::to_vec(&worker::Response::OwnerEval { counters: Box::new(good.clone()) }).unwrap());
    let script = format!(
        "#!/bin/sh\n[ \"$INSTACONVERT_DATA_DIR\" = /tmp/ic-oe-run ] && [ -z \"$RUST_BACKTRACE\" ] && exec /bin/cat {}\nexit 9\n",
        ok.with_file_name("out.bin").display()
    );
    std::fs::write(&ok, script).unwrap();
    std::fs::set_permissions(&ok, std::fs::Permissions::from_mode(0o755)).unwrap();
    // Only this test touches these variables in this binary.
    unsafe {
        std::env::set_var("INSTACONVERT_DATA_DIR", "/tmp/ic-oe-run");
        std::env::set_var("RUST_BACKTRACE", "1");
    }
    let r = worker::owner_eval_in_child(&ok, b"%PDF-1.4");
    unsafe {
        std::env::remove_var("INSTACONVERT_DATA_DIR");
        std::env::remove_var("RUST_BACKTRACE");
    }
    assert_eq!(r, Ok(good));
}
