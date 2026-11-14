//! deployed-harness: run InstaConvert's deployed numeric-cell reading on line crops.
//!
//! For each crop of kind amount/date/serial it makes exactly the engine calls the scanned-page
//! pipeline makes for one numeric table cell (script choice, then the reader pair(s) of that
//! script), builds a one-cell document and runs the real `agreement`, `numbers` and `dates`
//! checks on it. See README.md for what is and is not mirrored.

// Link the registries (linkme): engines and checks register themselves.
use check_agreement as _;
use check_dates as _;
use check_numbers as _;
use check_separators as _;
use check_serials as _;
use engine_indic_digits as _;
use engine_ppocr as _;

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use model::{CHECKS, Cell, CellJob, Column, Digits, Document, Gray, Hints, PageInput, Read, Role, Row, RowKind, Shape, Slot, Table, Value};
use numparse::{CurrencyRules, parse_amount, parse_date, parse_int};
use rayon::prelude::*;
use serde_json::{Value as J, json};

const USAGE: &str = "deployed-harness --labels <labels.jsonl> --out <out.jsonl> [options]
  --img-dir <dir>        crops (default: <labels dir>/img), <id>.png
  --numb <file.onnx>     candidate loaded as `ppocr-v5-ar-rec` (NumB; also the Text reader, as
                         deployed: one file serves both). Default: the pinned file in --models-dir
  --v6s <file.onnx>      PP-OCRv6 small (NumA). Default: pinned file in --models-dir
  --indic-crnn <file>    indic CRNN (IndicA). Default: pinned file in --models-dir
  --models-dir <dir>     pinned model cache (default /home/user/ic-models/deployed/models)
  --data-dir <dir>       INSTACONVERT_DATA_DIR for the run (default /home/user/ic-models/deployed/data)
  --script detect|label|western|indic|both   digit-script routing (default detect: the app's
                         detect_digits rule with this cell as the whole sample; label: the crop's
                         `indic` field picks Indic or Western)
  --shape balance|totals_only|no_total       table shape `agreement` sees (default balance)
  --tight-ink            apply layout::tight_ink to the crop first (the app does on page cells)
  --kinds amount,date,serial
  --limit N  --offset N  --threads N
  --reuse <prev.jsonl>   take NumA / IndicA / IndicB reads from a previous run's output (same crop
                         id, same bbox, same sha when the previous line has one); NumB and the
                         Text probe are always run (they depend on --numb). Slots the cache lacks run.
  --text                 text mode: every crop (no kind filter) through the Text slot
                         (read_v5_text); emits id, sha, kind, gt, reader, raw (logical), p_min, alts
  --text-visual          with --text: also `visual_v5_line`, v5-ar's whole-line decode before
                         visual_to_logical and before span splicing (one extra model run per crop)
  --chunk N              write and flush every N crops (default 500)
  --checks a,b,...       check ids run on the one-cell document (default agreement,numbers,dates,serials;
                         INDIC_APP_V5: agreement,numbers,dates,serials,separators + the guard's id). A check
                         crate must also be linked below (`use check_x as _;`) and in Cargo.toml
labels.jsonl may carry `cur` (e.g. IQD): it becomes the column currency (Column.cur and parse_value)";

struct Args {
    labels: PathBuf,
    img_dir: PathBuf,
    out: PathBuf,
    script: String,
    shape: Shape,
    tight: bool,
    kinds: Vec<String>,
    limit: usize,
    offset: usize,
    threads: usize,
    meta: BTreeMap<String, J>,
    reuse: HashMap<String, Cached>,
    text: bool,
    text_visual: bool,
    chunk: usize,
    checks: Vec<String>,
}

/// Reads of one crop from a previous run (`--reuse`).
struct Cached {
    sha: Option<String>,
    bbox: Option<[u32; 4]>,
    num_a: Option<Read>,
    indic_a: Option<Read>,
    indic_b: Option<Read>,
}

fn read_from_json(v: &J) -> Option<Read> {
    let o = v.as_object()?;
    Some(Read {
        reader: o.get("reader")?.as_str()?.to_string(),
        raw: o.get("raw")?.as_str()?.to_string(),
        // Written from f32 by serde_json (shortest round-trip form): the cast restores it exactly.
        p_min: o.get("p_min")?.as_f64()? as f32,
        alts: o.get("alts").and_then(J::as_array).map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect()).unwrap_or_default(),
    })
}

fn load_reuse(p: &Path) -> HashMap<String, Cached> {
    let f = std::fs::File::open(p).unwrap_or_else(|e| die(&format!("--reuse {}: {e}", p.display())));
    let mut m = HashMap::new();
    for l in std::io::BufReader::new(f).lines().map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<J>(&l) else { continue };
        let Some(id) = v["id"].as_str() else { continue };
        if v.get("error").is_some() {
            continue;
        }
        let bbox = serde_json::from_value::<Option<[u32; 4]>>(v["bbox"].clone()).unwrap_or(None);
        m.insert(
            id.to_string(),
            Cached {
                sha: v["sha"].as_str().map(str::to_string),
                bbox,
                num_a: read_from_json(&v["num_a"]),
                indic_a: read_from_json(&v["indic_a"]),
                indic_b: read_from_json(&v["indic_b"]),
            },
        );
    }
    m
}

/// The crop as grayscale, and the sha256 of its PNG bytes.
fn load(path: &Path) -> Result<(image::GrayImage, String), String> {
    use sha2::Digest;
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let sha: String = sha2::Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    let img = image::load_from_memory(&bytes).map_err(|e| format!("{}: {e}", path.display()))?.to_luma8();
    Ok((img, sha))
}

fn die(msg: &str) -> ! {
    eprintln!("error: {msg}\n\n{USAGE}");
    std::process::exit(2)
}

fn parse_args() -> Args {
    let mut kv: BTreeMap<String, String> = BTreeMap::new();
    let mut tight = false;
    let mut text = false;
    let mut text_visual = false;
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0)
            }
            "--tight-ink" => tight = true,
            "--text" => text = true,
            "--text-visual" => text_visual = true,
            s if s.starts_with("--") => {
                let v = it.next().unwrap_or_else(|| die(&format!("{s} needs a value")));
                kv.insert(s[2..].to_string(), v);
            }
            s => die(&format!("unexpected argument {s}")),
        }
    }
    let get = |k: &str| kv.get(k).cloned();
    let labels = PathBuf::from(get("labels").unwrap_or_else(|| die("--labels is required")));
    let out = PathBuf::from(get("out").unwrap_or_else(|| die("--out is required")));
    let img_dir = get("img-dir").map(PathBuf::from).unwrap_or_else(|| labels.parent().unwrap_or(Path::new(".")).join("img"));
    let models_dir = PathBuf::from(get("models-dir").unwrap_or_else(|| "/home/user/ic-models/deployed/models".into()));
    let data_dir = PathBuf::from(get("data-dir").unwrap_or_else(|| "/home/user/ic-models/deployed/data".into()));
    let _ = std::fs::create_dir_all(&data_dir);

    // The app finds models by manifest name in models::dirs(); INSTACONVERT_MODELS_DIR is its own
    // override for that folder. A file given here goes through the models-shim hook instead.
    let mut over: Vec<String> = Vec::new();
    for (arg, name) in [("numb", "ppocr-v5-ar-rec"), ("v6s", "ppocr-v6-small-rec"), ("indic-crnn", "indic-crnn")] {
        if let Some(p) = get(arg) {
            let p = std::fs::canonicalize(&p).unwrap_or_else(|e| die(&format!("--{arg} {p}: {e}")));
            over.push(format!("{name}={}", p.display()));
        }
    }
    // SAFETY: still single-threaded; nothing has read the environment yet.
    unsafe {
        std::env::set_var("INSTACONVERT_MODELS_DIR", &models_dir);
        std::env::set_var("INSTACONVERT_DATA_DIR", &data_dir);
        if over.is_empty() {
            std::env::remove_var("HARNESS_MODEL_OVERRIDE");
        } else {
            std::env::set_var("HARNESS_MODEL_OVERRIDE", over.join(";"));
        }
    }
    let mut meta: BTreeMap<String, J> = BTreeMap::new();
    for name in ["ppocr-v6-small-rec", "ppocr-v5-ar-rec", "indic-crnn", "onnxruntime"] {
        let p = models::present(name);
        let sha = p.as_ref().and_then(|p| models::sha256_file(p).ok());
        let pinned = models::spec(name).map(|s| s.file_sha256());
        let overridden = models::overrides().iter().any(|(n, _)| n == name);
        meta.insert(
            name.into(),
            json!({"path": p.as_ref().map(|p| p.display().to_string()), "sha256": sha, "pinned_sha256": pinned,
                   "is_pinned": sha.as_deref() == pinned, "overridden": overridden}),
        );
        if p.is_none() {
            eprintln!("warning: model {name} not present (missing, or wrong sha256): its slot will be missing");
        } else if sha.as_deref() != pinned {
            eprintln!("note: {name} is NOT the pinned file (sha256 {})", sha.unwrap_or_default());
        }
    }
    let shape = match get("shape").as_deref().unwrap_or("balance") {
        "balance" => Shape::Balance,
        "totals_only" => Shape::TotalsOnly,
        "no_total" => Shape::NoTotal,
        s => die(&format!("bad --shape {s}")),
    };
    let script = get("script").unwrap_or_else(|| "detect".into());
    if !["detect", "label", "western", "indic", "both"].contains(&script.as_str()) {
        die(&format!("bad --script {script}"));
    }
    let num = |k: &str, d: usize| get(k).map_or(d, |v| v.parse().unwrap_or_else(|_| die(&format!("bad --{k}"))));
    Args {
        labels,
        img_dir,
        out,
        script,
        shape,
        tight,
        kinds: get("kinds").unwrap_or_else(|| "amount,date,serial".into()).split(',').map(str::to_string).collect(),
        limit: num("limit", usize::MAX),
        offset: num("offset", 0),
        threads: num("threads", 0),
        meta,
        reuse: get("reuse").map(|p| load_reuse(Path::new(&p))).unwrap_or_default(),
        text,
        text_visual,
        chunk: num("chunk", 500).max(1),
        checks: get("checks").unwrap_or_else(|| "agreement,numbers,dates,serials".into()).split(',').map(|s| s.trim().to_string()).collect(),
    }
}

/// Mirror of `pipeline::validate::parse_value` (crates/pipeline/src/validate.rs:9; private there).
fn parse_value(role: Role, raw: &str, cur: Option<&str>, dmy: bool) -> Option<Value> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    match role {
        r if r.is_money() => parse_amount(raw, CurrencyRules::for_code(cur)).ok().map(|a| Value::Money { minor: a.money.minor_string(), scale: a.money.scale }),
        Role::Date => parse_date(raw, dmy).ok().map(|d| Value::Date { iso: d.iso(), cal: d.cal }),
        Role::Serial => parse_int(raw).map(|(v, _)| Value::Int { v: v.to_string() }),
        _ => Some(Value::Text { s: raw.to_string() }),
    }
}

/// Mirror of `pipeline::validate::column_dmy` (crates/pipeline/src/validate.rs:23) on a one-cell column.
fn column_dmy(raw: &str) -> bool {
    let (dmy, mdy) = match (parse_date(raw, true), parse_date(raw, false)) {
        (Ok(_), Err(_)) => (1, 0),
        (Err(_), Ok(_)) => (0, 1),
        _ => (0, 0),
    };
    mdy <= dmy
}

/// One slot on one cell, as `pipeline::read::run` calls it (crates/pipeline/src/read.rs:14).
/// `None` = slot missing or the engine failed (the pipeline records it in `missing`).
fn run_slot(slot: Slot, gray: Gray<'_>, bbox: [u32; 4], role: Role, digits: Digits) -> Option<Read> {
    let e = model::engine(slot)?;
    let job = [CellJob { idx: 0, bbox, role }];
    let input = PageInput { page: 0, dpi: 300, image: Some(gray), chars: &[], cells: &job };
    let mut sink: Vec<(usize, Read)> = Vec::new();
    e.read(&input, &Hints { digits }, &mut sink).ok()?;
    sink.into_iter().find(|(i, _)| *i == 0).map(|(_, r)| r)
}

fn digits_of(s: &str) -> String {
    s.chars().filter_map(numparse::digit_value).map(|(d, _)| char::from(b'0' + d)).collect()
}

fn is_indic_or_arabic(c: char) -> bool {
    ('\u{0660}'..='\u{066C}').contains(&c) || ('\u{06F0}'..='\u{06F9}').contains(&c) || ('\u{0621}'..='\u{064A}').contains(&c)
}

fn read_json(r: &Option<Read>) -> J {
    match r {
        None => J::Null,
        Some(r) => json!({"reader": r.reader, "raw": r.raw, "p_min": r.p_min, "alts": r.alts}),
    }
}

fn process(a: &Args, label: &J) -> J {
    let id = label["id"].as_str().unwrap_or_default().to_string();
    let kind = label["kind"].as_str().unwrap_or_default();
    let role = match kind {
        "date" => Role::Date,
        "serial" => Role::Serial,
        _ => Role::Amount,
    };
    let path = a.img_dir.join(format!("{id}.png"));
    let (img, sha) = match load(&path) {
        Ok(x) => x,
        Err(e) => return json!({"id": id, "error": e}),
    };
    let gray = Gray { w: img.width(), h: img.height(), px: img.as_raw() };
    let bbox = if a.tight { layout::tight_ink(&img, [0, 0, img.width(), img.height()]) } else { Some([0, 0, img.width(), img.height()]) };

    // Slot state: `None` = not called yet, `Some(r)` = called (r = `None`: slot missing or failed).
    // With --reuse, NumA / IndicA / IndicB come from the previous run when it saw the same crop.
    let (mut sa, mut sb, mut sia, mut sib): (Option<Option<Read>>, Option<Option<Read>>, Option<Option<Read>>, Option<Option<Read>>) =
        (None, None, None, None);
    if let Some(c) = a.reuse.get(&id).filter(|c| c.bbox == bbox && c.sha.as_ref().is_none_or(|s| *s == sha)) {
        if let Some(r) = &c.num_a {
            sa = Some(Some(r.clone()));
        }
        if let Some(r) = &c.indic_a {
            sia = Some(Some(r.clone()));
        }
        if let Some(r) = &c.indic_b {
            sib = Some(Some(r.clone()));
        }
    }
    let mut evidence = J::Null;
    let mut full_detect = false;
    let script: &str;
    if let Some(bbox) = bbox {
        let call = |st: &mut Option<Option<Read>>, slot: Slot, digits: Digits| {
            if st.is_none() {
                *st = Some(run_slot(slot, gray, bbox, role, digits));
            }
        };
        let west = |sa: &mut Option<Option<Read>>, sb: &mut Option<Option<Read>>| {
            call(sa, Slot::NumA, Digits::Western);
            call(sb, Slot::NumB, Digits::Western);
        };
        let ind = |sia: &mut Option<Option<Read>>, sib: &mut Option<Option<Read>>| {
            call(sia, Slot::IndicA, Digits::Indic);
            call(sib, Slot::IndicB, Digits::Indic);
        };
        script = match a.script.as_str() {
            "western" => "western",
            "indic" => "indic",
            "both" => "both",
            "label" if label["indic"].as_bool().unwrap_or(false) => "indic",
            "label" => "western",
            _ => {
                // `detect_digits` (crates/pipeline/src/assemble.rs:503-611) with this cell as the sample.
                if model::engine(Slot::NumA).is_none() {
                    "western"
                } else if model::engine(Slot::IndicA).is_none() || model::engine(Slot::IndicB).is_none() {
                    "both"
                } else {
                    // Shape probe: Text slot, Role::Other (assemble.rs:578-584). Depends on --numb
                    // (the Text slot is the same v5-ar file): never reused.
                    let probe_job = [CellJob { idx: 0, bbox, role: Role::Other }];
                    let probe = model::engine(Slot::Text).and_then(|e| {
                        let input = PageInput { page: 0, dpi: 300, image: Some(gray), chars: &[], cells: &probe_job };
                        let mut sink: Vec<(usize, Read)> = Vec::new();
                        e.read(&input, &Hints { digits: Digits::Western }, &mut sink).ok()?;
                        sink.into_iter().next().map(|(_, r)| r)
                    });
                    let indic_shapes = probe.as_ref().is_none_or(|r| r.raw.chars().any(is_indic_or_arabic));
                    // Both pairs always read the sample (assemble.rs:588-590); reused below as the cache.
                    west(&mut sa, &mut sb);
                    ind(&mut sia, &mut sib);
                    let agree = |x: &Option<Option<Read>>, y: &Option<Option<Read>>, min_p: f32| match (x.as_ref().and_then(Option::as_ref), y.as_ref().and_then(Option::as_ref)) {
                        (Some(x), Some(y)) => {
                            let dx = digits_of(&x.raw);
                            !dx.is_empty() && dx == digits_of(&y.raw) && x.p_min.min(y.p_min) >= min_p
                        }
                        _ => false,
                    };
                    let sw = usize::from(agree(&sa, &sb, 0.9));
                    let si = usize::from(agree(&sia, &sib, 0.0));
                    let ri = matches!(sia, Some(Some(_))) && matches!(sib, Some(Some(_)));
                    let n = 1;
                    full_detect = true;
                    evidence = json!({"probe": probe.as_ref().map(|r| &r.raw), "probe_p_min": probe.as_ref().map(|r| r.p_min),
                                      "indic_shapes": indic_shapes, "western_agree": sw, "indic_agree": si});
                    // assemble.rs:594-601
                    if si > sw && sw * 2 < n {
                        "indic"
                    } else if sw > si && si * 2 < n && !indic_shapes && ri {
                        "western"
                    } else {
                        "both"
                    }
                }
            }
        };
        if script != "western" {
            ind(&mut sia, &mut sib);
        }
        if script != "indic" {
            west(&mut sa, &mut sb);
        }
    } else {
        // tight_ink found no ink: the app makes no job for this cell (assemble.rs:228).
        script = "empty_crop";
    }
    // A slot that ended up not called reports null, as before (a reused read the route did not
    // need is dropped, so the line is the same as a fresh run's).
    let used = |s: &str| match script {
        "indic" => s.starts_with("Indic"),
        "western" => s.starts_with("Num"),
        "both" => true,
        _ => false,
    };
    let fin = |st: Option<Option<Read>>, s: &str| if used(s) || full_detect { st.flatten() } else { None };
    let (na, nb, ia, ib) = (fin(sa, "NumA"), fin(sb, "NumB"), fin(sia, "IndicA"), fin(sib, "IndicB"));
    // Reads in the app's order: `Both` = the Indic pair, then the Western pair
    // (assemble.rs:234-247); the first read is the cell's value (assemble.rs:315).
    let order: Vec<(&str, &Option<Read>)> = match script {
        "indic" => vec![("IndicA", &ia), ("IndicB", &ib)],
        "western" => vec![("NumA", &na), ("NumB", &nb)],
        "both" => vec![("IndicA", &ia), ("IndicB", &ib), ("NumA", &na), ("NumB", &nb)],
        _ => vec![],
    };
    let reads: Vec<Read> = order.iter().filter_map(|(_, r)| (*r).clone()).collect();
    let missing: Vec<&str> = order.iter().filter(|(_, r)| r.is_none()).map(|(s, _)| *s).collect();
    let raw = reads.first().map(|r| r.raw.clone()).unwrap_or_default();
    // Column currency from the label's `cur` (INDIC_APP_V5.md); absent = None, as before.
    let cur: Option<String> = label["cur"].as_str().map(str::to_string);
    let value = parse_value(role, &raw, cur.as_deref(), column_dmy(&raw));
    let cell = Cell { col: "c".into(), raw: raw.clone(), value: value.clone(), crop_ref: None, reads: reads.clone(), fix: None };
    let table = Table {
        id: "t0".into(),
        shape: a.shape,
        columns: vec![Column { key: "c".into(), role, cur: cur.clone(), header: None }],
        rows: vec![Row { id: "r0".into(), page: 0, kind: RowKind::Data, cells: vec![cell] }],
        ..Default::default()
    };
    let doc: Document = model::build::doc(vec![table]);
    let mut flags: Vec<J> = Vec::new();
    let mut agreement = None;
    let mut checks: Vec<_> = CHECKS.iter().filter(|c| a.checks.iter().any(|k| k == c.id())).collect();
    checks.sort_by_key(|c| c.id());
    for c in checks {
        for f in c.run(&doc) {
            if c.id() == "agreement" {
                agreement.get_or_insert(match f.reason.as_str() {
                    "agr_disagree" => "disagree",
                    "agr_single" => "single",
                    "agr_low_conf" => "low_conf",
                    _ => "other",
                });
            }
            flags.push(json!({"check": f.check, "reason": f.reason, "severity": f.severity, "args": f.args}));
        }
    }
    // No agreement flag: agreed (two or more reads), one read accepted on its own, or nothing read.
    let all_empty = raw.trim().is_empty() && reads.iter().all(|r| r.raw.trim().is_empty());
    let agreement = agreement.unwrap_or(if reads.is_empty() || all_empty {
        "empty"
    } else if reads.len() >= 2 {
        "agree"
    } else {
        "single_ok"
    });
    let error_flags = flags.iter().filter(|f| f["severity"] == "error").count();
    json!({
        "id": id, "sha": sha, "kind": kind, "gt": label["text"], "indic_label": label["indic"], "cur": cur,
        "script": script, "script_evidence": evidence, "bbox": bbox,
        "num_a": read_json(&na), "num_b": read_json(&nb), "indic_a": read_json(&ia), "indic_b": read_json(&ib),
        "reads_order": order.iter().filter(|(_, r)| r.is_some()).map(|(s, _)| *s).collect::<Vec<_>>(),
        "missing_slots": missing,
        "agreement": agreement,
        "shown": raw, "value": value, "flags": flags,
        "accepted": flags.is_empty(), "error_flags": error_flags,
    })
}

/// Text mode: what the app's Text slot returns for this line (`ppocr-v5ar` engine,
/// engines/ppocr/src/lib.rs:495 → `read_one` :150 → `read_v5_text`). One cell is never a
/// Latin-first details batch (`read_text_batch` needs more than 3 cells), so this is the full path.
fn process_text(a: &Args, label: &J) -> J {
    let id = label["id"].as_str().unwrap_or_default().to_string();
    let path = a.img_dir.join(format!("{id}.png"));
    let (img, sha) = match load(&path) {
        Ok(x) => x,
        Err(e) => return json!({"id": id, "error": e}),
    };
    let gray = Gray { w: img.width(), h: img.height(), px: img.as_raw() };
    let bbox = if a.tight { layout::tight_ink(&img, [0, 0, img.width(), img.height()]) } else { Some([0, 0, img.width(), img.height()]) };
    let read = bbox.and_then(|b| run_slot(Slot::Text, gray, b, Role::Details, Digits::Western));
    let mut o = json!({
        "id": id, "sha": sha, "kind": label["kind"], "gt": label["text"], "bbox": bbox,
        "reader": read.as_ref().map(|r| &r.reader), "raw": read.as_ref().map(|r| &r.raw),
        "p_min": read.as_ref().map(|r| r.p_min), "alts": read.as_ref().map(|r| &r.alts),
    });
    if a.text_visual {
        // Not what the engine keeps: its visual string is internal to read_v5_text / splice_spans.
        let v = bbox.and_then(|b| ocr_common::crop(&gray, b)).and_then(|c| engine_ppocr::V5_AR.recognise(&c, &|_| true).ok()).map(|d| d.text());
        o["visual_v5_line"] = json!(v);
    }
    o
}

fn main() {
    let a = parse_args();
    if a.threads > 0 {
        rayon::ThreadPoolBuilder::new().num_threads(a.threads).build_global().ok();
    }
    let f = std::fs::File::open(&a.labels).unwrap_or_else(|e| die(&format!("{}: {e}", a.labels.display())));
    let labels: Vec<J> = std::io::BufReader::new(f)
        .lines()
        .map_while(Result::ok)
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str::<J>(&l).ok())
        .filter(|l| a.text || a.kinds.iter().any(|k| l["kind"].as_str() == Some(k)))
        .skip(a.offset)
        .take(a.limit)
        .collect();
    let slots: BTreeMap<String, J> = [Slot::NumA, Slot::NumB, Slot::IndicA, Slot::IndicB, Slot::Text]
        .into_iter()
        .map(|s| (format!("{s:?}"), json!(model::engine(s).map(|e| e.id()))))
        .collect();
    eprintln!("engines: {}", serde_json::to_string(&slots).unwrap_or_default());
    eprintln!("crops: {} (mode {}; reuse cache: {} ids)", labels.len(), if a.text { "text" } else { "numeric" }, a.reuse.len());
    let run = |l: &J| if a.text { process_text(&a, l) } else { process(&a, l) };
    // Warm-up (sessions, kNN templates) is kept out of the throughput figure.
    let t0 = Instant::now();
    if let Some(l) = labels.first() {
        let _ = run(l);
    }
    let warm = t0.elapsed().as_secs_f64();
    let t = Instant::now();
    let mut w = BufWriter::new(std::fs::File::create(&a.out).unwrap_or_else(|e| die(&format!("{}: {e}", a.out.display()))));
    let mut n = 0;
    // In chunks, in label order: each chunk is written and flushed before the next starts.
    for chunk in labels.chunks(a.chunk) {
        let out: Vec<J> = chunk.par_iter().map(run).collect();
        for o in &out {
            let _ = writeln!(w, "{o}");
        }
        let _ = w.flush();
        n += out.len();
        let secs = t.elapsed().as_secs_f64();
        eprintln!("{n}/{} crops, {:.2} crops/s", labels.len(), n as f64 / secs.max(1e-9));
    }
    let secs = t.elapsed().as_secs_f64();
    let meta = json!({
        "labels": a.labels, "img_dir": a.img_dir, "crops": n, "mode": if a.text { "text" } else { "numeric" },
        "script": a.script, "shape": format!("{:?}", a.shape), "reuse_ids": a.reuse.len(),
        "tight_ink": a.tight, "engines": slots, "models": a.meta, "warmup_s": warm, "seconds": secs,
        "crops_per_s": n as f64 / secs.max(1e-9), "threads": rayon::current_num_threads(), "tau": check_agreement::TAU,
    });
    let mp = a.out.with_extension("meta.json");
    let _ = std::fs::write(&mp, serde_json::to_string_pretty(&meta).unwrap_or_default());
    eprintln!("{n} crops in {secs:.1}s ({:.2} crops/s, warm-up {warm:.1}s); meta: {}", n as f64 / secs.max(1e-9), mp.display());
}
