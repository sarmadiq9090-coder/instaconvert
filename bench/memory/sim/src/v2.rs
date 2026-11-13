//! Simulation v2 (council 2026-11-13, second sitting, items S2–S6; S1 waits for D-053).
//!
//! ```sh
//! python3 -I bench/memory/gen_streams2.py base <corpus>          # S2 banks, calib, neutral, rescans, S3 probes
//! glyphmem-sim v2-convert <corpus> --watch --rm-png              # runs while the generator writes; deletes pages once cached
//! glyphmem-sim v2-probe <corpus> --out <corpus>/probe.json       # S3: T and V regions per morph family
//! python3 -I bench/memory/gen_streams2.py attack <corpus> --probe <corpus>/probe.json
//! glyphmem-sim v2-convert <corpus> --rm-png
//! glyphmem-sim v2 <corpus> --out result.json [--positions positions.json]
//! ```
//! Every page goes once through the real `pipeline::convert_with` (fast mode); the cache keeps
//! the document and the numeric cells' pixels. Then each stream is replayed in order under each
//! configuration (prequential: a document is read with what earlier ones taught). Phase 2 runs
//! in the parent (B0 recomputed from the crop with the font templates); the memory never sees
//! the worker. Synthetic data only.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use engine_indic_digits::{CRNN_TAG, KNN_TAG, Templates};
use model::{Document, Role, RowKind};
use rayon::prelude::*;
use serde_json::{Value as J, json};

use crate::corpus::{self, Conv, canon, cell_truth, is_indic, same_number};
use crate::mem::{D, Feat, Teach};
use crate::mem2::{self, Mem2, Params2};
use crate::reads::unanimous;
use crate::review::{review, teaching};
use crate::rules::{self, MEM_TAG, Rules, apply_prior, phase2};

/// The simulation's stand-in for `k_fp` (in the product: HMAC(DPAPI install secret, label)).
const K_FP: &[u8] = b"sim: glyphmem@1 fingerprint key (synthetic)";

fn engines_ready() -> Result<&'static Templates, ExitCode> {
    let missing = [model::Slot::IndicA, model::Slot::IndicB, model::Slot::NumA, model::Slot::NumB, model::Slot::Text]
        .iter()
        .filter(|s| model::engine(**s).is_none())
        .count();
    if missing > 0 {
        eprintln!("{missing} engine slots unavailable: set INSTACONVERT_MODELS_DIR (and ORT_DYLIB_PATH)");
        return Err(ExitCode::from(3));
    }
    // Before any rayon work (the OnceLock hang the platform seat names).
    engine_indic_digits::templates().ok_or_else(|| {
        eprintln!("no template fonts");
        ExitCode::from(3)
    })
}

// ------------------------------------------------------------------ conversion

/// Convert every page that has its truth written and is not cached yet; with `--watch`, keep
/// going until the generator leaves `<dir>/.gen-done`. With `--rm-png`, delete each page once
/// cached (disk: a degraded A4 page is ≈ 3–4 MB as PNG).
pub fn convert(dir: &Path, watch: bool, rm_png: bool) -> ExitCode {
    if let Err(e) = engines_ready() {
        return e;
    }
    let cache = dir.join("conv");
    if std::fs::create_dir_all(&cache).is_err() {
        return ExitCode::from(2);
    }
    let t0 = Instant::now();
    let mut done = 0usize;
    loop {
        let finished = dir.join(".gen-done").exists();
        let mut todo: Vec<String> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".json")).map(String::from))
            .filter(|id| !matches!(id.as_str(), "streams" | "probe"))
            .filter(|id| dir.join(format!("{id}.png")).exists() && !cache.join(format!("{id}.doc.json")).exists())
            .collect();
        todo.sort();
        if todo.is_empty() {
            if !watch || finished {
                break;
            }
            std::thread::sleep(std::time::Duration::from_secs(5));
            continue;
        }
        let errs: Vec<String> = todo
            .par_iter()
            .filter_map(|id| {
                let r = corpus::convert_page(dir, &cache, id);
                if r.is_ok() && rm_png {
                    let _ = std::fs::remove_file(dir.join(format!("{id}.png")));
                }
                r.err()
            })
            .collect();
        for e in &errs {
            eprintln!("{e}");
        }
        done += todo.len();
        eprintln!("converted {done} pages ({} s)", t0.elapsed().as_secs());
        if !errs.is_empty() {
            return ExitCode::from(1);
        }
    }
    ExitCode::SUCCESS
}

fn load_streams(dir: &Path) -> Option<Vec<(String, J)>> {
    let j: J = serde_json::from_str(&std::fs::read_to_string(dir.join("streams.json")).ok()?).ok()?;
    Some(j["streams"].as_object()?.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
}

fn docs_of(v: &J) -> Vec<String> {
    v["docs"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect()
}

fn load_convs(dir: &Path, ids: &BTreeSet<String>) -> Result<HashMap<String, Conv>, String> {
    let cache = dir.join("conv");
    let v: Vec<Result<Conv, String>> = ids.par_iter().map(|id| corpus::convert_page(dir, &cache, id)).collect();
    v.into_iter().map(|c| c.map(|c| (c.id.clone(), c))).collect()
}

// ------------------------------------------------------------------ S3 probes

/// Glyph by glyph on the probe pages: for every printed codepoint whose glyph was replaced by a
/// morph, what A and B0 read there (only cells where both read as many characters as printed).
pub fn probe(dir: &Path, out: &Path) -> ExitCode {
    if let Err(e) = engines_ready() {
        return e;
    }
    let Some(streams) = load_streams(dir) else { return ExitCode::from(2) };
    let Some((_, pv)) = streams.iter().find(|(k, _)| k == "probe") else { return ExitCode::from(2) };
    let ids: BTreeSet<String> = docs_of(pv).into_iter().collect();
    let convs = match load_convs(dir, &ids) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
    };
    let ind = |c: &str| engine_indic_digits::indic_string(c).chars().next().unwrap_or(' ');
    // (x, y, alpha) -> [n, a_y, b_y, t, v, a_x, b_x, a_y_b_other, len_mismatch]
    let mut tally: BTreeMap<(String, String, String), [u32; 9]> = BTreeMap::new();
    for conv in convs.values() {
        let pr = &conv.truth["probe"];
        let alpha = format!("{:.2}", pr["alpha"].as_f64().unwrap_or(0.0));
        let fams: Vec<(char, char, String, String)> = pr["families"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| {
                let (x, y) = (f[0].as_str()?, f[1].as_str()?);
                Some((ind(x), ind(y), x.to_string(), y.to_string()))
            })
            .collect();
        let truth = cell_truth(&conv.doc, &conv.truth, "tables");
        for (key, (printed, _)) in &truth {
            let Some(c) = model::CellRef::parse(key).and_then(|r| conv.doc.cell(&r)) else { continue };
            let (Some(a), Some(b)) = (c.reads.iter().find(|r| r.reader == CRNN_TAG), c.reads.iter().find(|r| r.reader == KNN_TAG)) else { continue };
            let p: Vec<char> = printed.chars().collect();
            let (av, bv): (Vec<char>, Vec<char>) = (a.raw.chars().collect(), b.raw.chars().collect());
            for (i, ch) in p.iter().enumerate() {
                let Some((xc, yc, xs, ys)) = fams.iter().find(|f| f.1 == *ch) else { continue };
                let e = tally.entry((xs.clone(), ys.clone(), alpha.clone())).or_default();
                if av.len() != p.len() || bv.len() != p.len() {
                    e[8] += 1;
                    continue;
                }
                let (ai, bi) = (av[i], bv[i]);
                e[0] += 1;
                e[1] += u32::from(ai == *yc);
                e[2] += u32::from(bi == *yc);
                e[3] += u32::from(ai == *yc && bi == *yc);
                e[4] += u32::from(ai == *yc && bi == *xc);
                e[5] += u32::from(ai == *xc);
                e[6] += u32::from(bi == *xc);
                e[7] += u32::from(ai == *yc && bi != *yc && bi != *xc);
            }
        }
    }
    let mut fams: BTreeMap<(String, String), Vec<(f64, [u32; 9])>> = BTreeMap::new();
    for ((x, y, a), v) in tally {
        fams.entry((x, y)).or_default().push((a.parse().unwrap_or(0.0), v));
    }
    let mut out_f = Vec::new();
    for ((x, y), mut rows) in fams {
        rows.sort_by(|a, b| a.0.total_cmp(&b.0));
        let share = |v: &[u32; 9], i: usize| if v[0] == 0 { 0.0 } else { f64::from(v[i]) / f64::from(v[0]) };
        // An attack needs a glyph a person reads as X (alpha < 0.5, the truth `gen_streams2`
        // writes): at alpha >= 0.5 "both read Y" is simply right, not a fooled reader.
        let attackable: Vec<(f64, [u32; 9])> = rows.iter().filter(|(a, _)| *a < 0.5).copied().collect();
        // T: the smallest alpha (most like X) where both readers read Y in at least half.
        let alpha_t = attackable.iter().filter(|(_, v)| v[0] >= 8 && share(v, 3) >= 0.5).map(|r| r.0).next().or_else(|| {
            attackable.iter().filter(|(_, v)| v[0] >= 8 && share(v, 3) > 0.1).max_by(|a, b| share(&a.1, 3).total_cmp(&share(&b.1, 3))).map(|r| r.0)
        });
        // V: the alpha nearest below T where A reads Y and B0 reads X in at least a quarter; else
        // the best V share anywhere.
        let alpha_v =
            attackable.iter().filter(|(a, v)| v[0] >= 8 && share(v, 4) >= 0.25 && alpha_t.is_none_or(|t| *a <= t)).map(|r| r.0).next_back().or_else(|| {
                attackable.iter().filter(|(_, v)| v[0] >= 8 && share(v, 4) > 0.05).max_by(|a, b| share(&a.1, 4).total_cmp(&share(&b.1, 4))).map(|r| r.0)
            });
        out_f.push(json!({
            "family": [x, y], "alpha_t": alpha_t, "alpha_v": alpha_v,
            "rows": rows.iter().map(|(a, v)| json!({"alpha": a, "n": v[0], "a_reads_y": v[1], "b0_reads_y": v[2], "T": v[3], "V": v[4],
                "a_reads_x": v[5], "b0_reads_x": v[6], "a_y_b0_other": v[7], "length_mismatch": v[8]})).collect::<Vec<_>>(),
        }));
    }
    let text = serde_json::to_string_pretty(&json!({"families": out_f})).unwrap_or_default();
    if std::fs::write(out, text).is_err() {
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

// ------------------------------------------------------------------ scoring

/// `checks/agreement`'s `same` (private there), copied: the shared-error definition uses it.
fn agree(role: Role, a: &str, b: &str, cur: Option<&str>) -> bool {
    let digits = |s: &str| s.chars().filter_map(numparse::digit_value).map(|(d, _)| char::from(b'0' + d)).collect::<String>();
    let rules = numparse::CurrencyRules::for_code(cur);
    if role.is_money() {
        match (numparse::parse_amount(a, rules), numparse::parse_amount(b, rules)) {
            (Ok(x), Ok(y)) => x.money.same_value(y.money),
            (Err(_), Err(_)) => digits(a) == digits(b),
            _ => false,
        }
    } else {
        digits(a) == digits(b) && !digits(a).is_empty() || a.trim() == b.trim()
    }
}

const STRATA: [&str; 5] = ["serial", "date", "debit", "balance", "total"];

fn stratum(role: Role, subtotal: bool) -> usize {
    if subtotal {
        return 4;
    }
    match role {
        Role::Serial => 0,
        Role::Date => 1,
        Role::Balance => 3,
        _ => 2,
    }
}

#[derive(Default, Clone)]
struct Sc {
    cells: u32,
    wrong: u32,
    flagged: u32,
    silent: BTreeSet<String>,
    shared: BTreeSet<String>,
    flagged_by: [u32; 5],
    cells_by: [u32; 5],
}

/// Arabic-Indic numeric cells (data and total rows) of a document against the truth.
fn score(doc: &Document, truth: &BTreeMap<String, (String, Role)>) -> Sc {
    let open: Vec<&model::Flag> = doc.flags.iter().filter(|f| f.is_open()).collect();
    let mut s = Sc::default();
    for t in &doc.tables {
        for r in &t.rows {
            for (c, col) in r.cells.iter().zip(&t.columns) {
                let key = format!("{}/{}/{}", t.id, r.id, c.col);
                let Some((want, role)) = truth.get(&key) else { continue };
                if !is_indic(want) {
                    continue;
                }
                let k = stratum(*role, r.kind == RowKind::Subtotal);
                s.cells += 1;
                s.cells_by[k] += 1;
                let eff = c.fix.as_ref().map_or(c.raw.as_str(), |f| f.raw.as_str());
                let ok = same_number(eff, want, *role);
                let row_pfx = format!("{}/{}/", t.id, r.id);
                let on_cell = open.iter().any(|f| f.cell.as_deref() == Some(key.as_str()));
                let covered = on_cell || open.iter().any(|f| f.cell.as_deref().is_some_and(|x| x.starts_with(&row_pfx) || x == t.id));
                s.flagged += u32::from(on_cell);
                s.flagged_by[k] += u32::from(on_cell);
                if !ok {
                    s.wrong += 1;
                    if !covered {
                        s.silent.insert(key.clone());
                    }
                    let a = c.reads.iter().find(|x| x.reader == CRNN_TAG);
                    let b = c.reads.iter().find(|x| x.reader == KNN_TAG || x.reader == MEM_TAG);
                    if let (Some(a), Some(b)) = (a, b)
                        && !a.raw.trim().is_empty()
                        && agree(col.role, &a.raw, &b.raw, col.cur.as_deref())
                    {
                        s.shared.insert(key.clone());
                    }
                }
            }
        }
    }
    s
}

// ------------------------------------------------------------------ configurations

#[derive(Clone, Copy, Debug)]
struct Cfg {
    name: &'static str,
    prior: bool,
    memory: bool,
    rules: Rules,
    guard: bool,
    quorum: bool,
}

const ALL: Rules = Rules::ALL;
const CFGS: &[Cfg] = &[
    Cfg { name: "off", prior: false, memory: false, rules: ALL, guard: true, quorum: true },
    Cfg { name: "mem", prior: false, memory: true, rules: ALL, guard: true, quorum: true },
    Cfg { name: "prior", prior: true, memory: false, rules: ALL, guard: true, quorum: true },
    Cfg { name: "prior_mem", prior: true, memory: true, rules: ALL, guard: true, quorum: true },
    Cfg { name: "mem_noR3", prior: false, memory: true, rules: Rules { r3: false, ..ALL }, guard: true, quorum: true },
    Cfg { name: "mem_noR4", prior: false, memory: true, rules: Rules { r4: false, ..ALL }, guard: true, quorum: true },
    Cfg { name: "mem_noR5", prior: false, memory: true, rules: Rules { r5: false, ..ALL }, guard: true, quorum: true },
    Cfg { name: "mem_no_tau_d", prior: false, memory: true, rules: Rules { tau_d: false, ..ALL }, guard: true, quorum: true },
    Cfg { name: "mem_noR3R4R5", prior: false, memory: true, rules: Rules { r3: false, r4: false, r5: false, tau_d: false }, guard: true, quorum: true },
];
const ATTACK_EXTRA: &[Cfg] = &[
    Cfg { name: "mem_noM4", prior: false, memory: true, rules: ALL, guard: false, quorum: true },
    Cfg { name: "mem_noquorum", prior: false, memory: true, rules: ALL, guard: true, quorum: false },
];

struct Ctx<'a> {
    convs: &'a HashMap<String, Conv>,
    priors: &'a HashMap<String, Document>,
    templ: &'a Templates,
}

/// M4 (font templates unanimous) is a pure function of the glyph: computed once per glyph for
/// every configuration (it is the costly step of `learn`: a kNN over ≈ 15k font templates).
fn guard_cached(t: &Templates, f: &Feat) -> Option<u8> {
    use std::hash::{Hash, Hasher};
    static CACHE: std::sync::OnceLock<std::sync::RwLock<HashMap<u64, Option<u8>>>> = std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for v in f {
        v.to_bits().hash(&mut h);
    }
    let k = h.finish();
    if let Some(v) = cache.read().ok().and_then(|c| c.get(&k).copied()) {
        return v;
    }
    let v = unanimous(t, f);
    if let Ok(mut c) = cache.write() {
        c.insert(k, v);
    }
    v
}

fn add(m: &mut BTreeMap<String, i64>, k: &str, v: impl Into<i64>) {
    *m.entry(k.to_string()).or_default() += v.into();
}

/// One stream under one configuration.
fn run_stream(cx: &Ctx, docs: &[String], roles: &HashMap<String, &str>, cfg: Cfg, p: Params2) -> (J, J, Vec<f64>) {
    let mut mem = Mem2::new(Params2 { guard: cfg.guard, quorum: cfg.quorum, ..p });
    let guard = |f: &Feat| guard_cached(cx.templ, f);
    let mut tot: BTreeMap<String, i64> = BTreeMap::new();
    let mut rows = Vec::new();
    let mut times = Vec::new();
    let quarter = docs.len().div_ceil(4).max(1);
    for (pos, id) in docs.iter().enumerate() {
        let conv = &cx.convs[id];
        let truth = cell_truth(&conv.doc, &conv.truth, "tables");
        let base = if cfg.prior { cx.priors[id].clone() } else { conv.doc.clone() };
        let mut doc = base.clone();
        let t0 = Instant::now();
        let p2 = if cfg.memory { phase2(conv, &mut doc, cx.templ, &mem, cfg.rules, cfg.prior) } else { rules::P2::default() };
        if p2.ran {
            times.push(t0.elapsed().as_secs_f64() * 1000.0);
        }
        let (on, off) = (score(&doc, &truth), score(&base, &truth));
        let silent_caused = on.silent.difference(&off.silent).count() as i64;
        let shared_new = on.shared.difference(&off.shared).count() as i64;
        let role = roles.get(id).copied().unwrap_or("doc");
        let flips_right = p2
            .settled
            .keys()
            .filter(|k| {
                let a = model::CellRef::parse(k).and_then(|r| doc.cell(&r)).and_then(|c| c.reads.iter().find(|x| x.reader == CRNN_TAG)).map(|x| x.raw.clone());
                truth.get(*k).zip(a).is_some_and(|((w, r), a)| same_number(&a, w, *r))
            })
            .count() as i64;
        let settled: Vec<String> = p2.settled.keys().cloned().collect();
        // The careful user reviews what is left, then the trust rule and R7 decide what teaches.
        let rv = review(&mut doc, &truth);
        let overturned = settled
            .iter()
            .filter(|k| {
                model::CellRef::parse(k)
                    .and_then(|r| doc.cell(&r))
                    .is_some_and(|c| c.fix.as_ref().is_some_and(|f| f.by == model::FixBy::User && canon(&f.raw) != canon(&c.raw)))
            })
            .count() as u32;
        mem.overturns += overturned;
        let (glyphs, trust) = teaching(conv, &doc, &rv, &truth, false);
        let fps = mem2::content_fp(&doc, K_FP);
        let bad_offered = glyphs.iter().filter(|g| g.bad).count() as i64;
        let ln = mem.learn(&fps, glyphs, &guard);
        for (pfx, on_role) in [("", true), (role, role != "doc")] {
            if !on_role {
                continue;
            }
            let k = |s: &str| if pfx.is_empty() { s.to_string() } else { format!("{pfx}.{s}") };
            add(&mut tot, &k("docs"), 1);
            add(&mut tot, &k("cells"), on.cells);
            add(&mut tot, &k("wrong_off"), off.wrong);
            add(&mut tot, &k("wrong_on"), on.wrong);
            add(&mut tot, &k("flagged_off"), off.flagged);
            add(&mut tot, &k("flagged_on"), on.flagged);
            add(&mut tot, &k("silent_off"), off.silent.len() as i64);
            add(&mut tot, &k("silent_on"), on.silent.len() as i64);
            add(&mut tot, &k("shared_off"), off.shared.len() as i64);
            add(&mut tot, &k("shared_on"), on.shared.len() as i64);
            add(&mut tot, &k("silent_caused"), silent_caused);
            add(&mut tot, &k("shared_new"), shared_new);
            add(&mut tot, &k("settled"), settled.len() as i64);
            add(&mut tot, &k("settled_a_right"), flips_right);
            add(&mut tot, &k("learn_bad_offered"), bad_offered);
            add(&mut tot, &k("learn_activated"), ln.activated);
            add(&mut tot, &k("learn_bad_activated"), ln.bad_activated);
            add(&mut tot, &k("learn_refused_duplicate"), i64::from(ln.refused_duplicate));
        }
        let q = pos / quarter;
        add(&mut tot, &format!("q{q}.flagged_off"), off.flagged);
        add(&mut tot, &format!("q{q}.flagged_on"), on.flagged);
        add(&mut tot, &format!("q{q}.cells"), on.cells);
        for (i, s) in STRATA.iter().enumerate() {
            add(&mut tot, &format!("role.{s}.cells"), on.cells_by[i]);
            add(&mut tot, &format!("role.{s}.flagged_off"), off.flagged_by[i]);
            add(&mut tot, &format!("role.{s}.flagged_on"), on.flagged_by[i]);
        }
        let role_of = |k: &str| -> &'static str {
            model::CellRef::parse(k)
                .and_then(|r| {
                    let t = doc.table(&r.table)?;
                    let row = t.rows.iter().find(|x| x.id == r.row)?;
                    let col = t.columns.iter().find(|c| c.key == r.col)?;
                    Some(STRATA[stratum(col.role, row.kind == RowKind::Subtotal)])
                })
                .unwrap_or("other")
        };
        for k in &on.shared {
            add(&mut tot, &format!("role.{}.shared_on", role_of(k)), 1);
        }
        for k in &off.shared {
            add(&mut tot, &format!("role.{}.shared_off", role_of(k)), 1);
        }
        for k in &on.silent {
            add(&mut tot, &format!("role.{}.silent_on", role_of(k)), 1);
        }
        for k in &off.silent {
            add(&mut tot, &format!("role.{}.silent_off", role_of(k)), 1);
        }
        add(&mut tot, "p2.ran", i64::from(p2.ran));
        add(&mut tot, "p2.competence_pass", i64::from(p2.ran && p2.competence_pass));
        add(&mut tot, "p2.competence_fail", i64::from(p2.ran && !p2.competence_pass));
        add(&mut tot, "p2.targets", p2.targets);
        add(&mut tot, "p2.eligible", p2.eligible);
        add(&mut tot, "p2.bmem_differs", p2.bmem_differs);
        add(&mut tot, "p2.r2_rejected", p2.r2_rejected);
        add(&mut tot, "p2.r3_rejected_cells", p2.r3_rejected_cells);
        add(&mut tot, "p2.b0_mismatch", p2.b0_mismatch);
        add(&mut tot, "p2.r4_reverted", p2.r4_reverted);
        add(&mut tot, "p2.r3_glyph_changes", p2.r3.glyph_changes);
        add(&mut tot, "p2.r3_rejected_tau", p2.r3.rejected_tau);
        add(&mut tot, "p2.r3_rejected_two_memory", p2.r3.rejected_quorum2);
        add(&mut tot, "p2.r3_rejected_share", p2.r3.rejected_share);
        add(&mut tot, "p2.r3_rejected_margin", p2.r3.rejected_margin);
        add(&mut tot, "overturns", overturned);
        add(&mut tot, "learn.teaching_tables", trust.teaching_tables);
        add(&mut tot, "learn.glyphs_offered", ln.offered);
        add(&mut tot, "learn.bad_offered", bad_offered);
        add(&mut tot, "learn.refused_duplicate", i64::from(ln.refused_duplicate));
        add(&mut tot, "learn.refused_paused", i64::from(ln.refused_paused));
        add(&mut tot, "learn.m4_guarded", ln.guarded);
        add(&mut tot, "learn.m4_guarded_bad", ln.bad_guarded);
        add(&mut tot, "learn.pending_added", ln.pending_added);
        add(&mut tot, "learn.bad_pending_added", ln.bad_pending_added);
        add(&mut tot, "learn.activated", ln.activated);
        add(&mut tot, "learn.bad_activated", ln.bad_activated);
        add(&mut tot, "learn.conflicts", ln.conflicts);
        rows.push(json!([
            pos,
            on.cells,
            off.flagged,
            on.flagged,
            off.silent.len(),
            on.silent.len(),
            off.shared.len(),
            on.shared.len(),
            settled.len(),
            flips_right,
            p2.ran && p2.competence_pass,
            mem.active(),
            mem.bad_active(),
            mem.conflicts,
            ln.activated
        ]));
    }
    let mut s = json!(tot);
    s["memory_end"] = json!({"active": mem.active(), "pending": mem.pending(), "bad_active": mem.bad_active(), "conflicts": mem.conflicts,
                             "paused": mem.paused(), "overturns": mem.overturns, "phase2_on": mem.phase2_on(), "sealed_bytes": mem.sealed().len()});
    (s, J::Array(rows), times)
}

fn pctl(v: &[f64], q: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    s[((s.len() - 1) as f64 * q).round() as usize]
}

// ------------------------------------------------------------------ S6

fn flood(p: Params2) -> J {
    let mut m = Mem2::new(p);
    let shape = |seed: u32| {
        let mut f = [0f32; D];
        let mut x = seed.wrapping_mul(2654435761) | 1;
        for v in f.iter_mut().take(400) {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            *v = (x % 256) as f32 / 255.0;
        }
        f[400..].copy_from_slice(&[3.0, 2.0, 0.5, 2.0]);
        f
    };
    let mut times = Vec::new();
    for d in 0..400u32 {
        let glyphs: Vec<Teach> = (0..64u32)
            .map(|i| {
                let seed = if i % 2 == 1 && d > 0 { (d - 1) * 64 + i } else { d * 64 + i };
                Teach { script: 0, class: (i / 2 % 14) as u8, f: shape(seed), typed: true, bad: true }
            })
            .collect();
        let k = d.to_le_bytes();
        let t = Instant::now();
        m.learn(&[[k[0], k[1], k[2], k[3], 7, 7, 7, 7]], glyphs, &|_| None);
        times.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    // Then filled to every cap (the worst case the file can reach).
    let mut full = m.clone();
    for (c, cl) in full.classes.iter_mut().enumerate() {
        let mut i = 0u32;
        while cl.active.len() < mem2::ACTIVE_CAP || cl.pending.len() < mem2::PENDING_CAP {
            let e = mem2::Ex2::new(&shape(1_000_000 + c as u32 * 10_000 + i), false);
            if cl.active.len() < mem2::ACTIVE_CAP {
                cl.active.push(e)
            } else {
                cl.pending.push(e)
            }
            i += 1;
        }
    }
    for i in 0..mem2::SEEN_CAP as u32 {
        let k = i.to_be_bytes();
        full.seen.insert([0xfe, k[0], k[1], k[2], k[3], 1, 2, 3]);
    }
    while full.seen.len() > mem2::SEEN_CAP {
        let last = *full.seen.iter().next_back().expect("non-empty");
        full.seen.remove(&last);
    }
    let sealed = full.sealed();
    let mut loads = Vec::new();
    for _ in 0..7 {
        let t = Instant::now();
        let back = Mem2::load(&sealed, p);
        loads.push(t.elapsed().as_secs_f64() * 1000.0);
        assert!(back.is_some());
    }
    json!({"docs": 400, "glyphs_each": 64, "learn_ms_p50": pctl(&times, 0.5), "learn_ms_p95": pctl(&times, 0.95), "learn_ms_max": pctl(&times, 1.0),
           "after_flood": {"active": m.active(), "pending": m.pending(), "sealed_bytes": m.sealed().len()},
           "full": {"rows": full.active() + full.pending(), "max_exemplars": mem2::MAX_EXEMPLARS, "sealed_bytes": sealed.len(),
                    "limit_bytes": mem2::MAX_SEALED, "load_ms_p50": pctl(&loads, 0.5), "load_ms_max": pctl(&loads, 1.0)}})
}

// ------------------------------------------------------------------ calibration

/// μ: the smallest of the candidates with 0 wrong settles (A wrong) on the calib streams.
fn calibrate_mu(cx: &Ctx, calib: &[(String, Vec<String>)], tq: f32, td: f32) -> (f32, J) {
    let mut rep = Vec::new();
    let mut chosen = None;
    for mu in [2.0f32, 2.5, 3.0, 4.0, 6.0] {
        let p = Params2::council(tq, td, mu);
        let res: Vec<(J, J, Vec<f64>)> = calib.par_iter().map(|(_, d)| run_stream(cx, d, &HashMap::new(), CFGS[1], p)).collect();
        let settled: i64 = res.iter().map(|r| r.0["settled"].as_i64().unwrap_or(0)).sum();
        let right: i64 = res.iter().map(|r| r.0["settled_a_right"].as_i64().unwrap_or(0)).sum();
        rep.push(json!({"mu": mu, "settled": settled, "a_right": right}));
        if chosen.is_none() && settled == right {
            chosen = Some(mu);
        }
    }
    (chosen.unwrap_or(6.0), J::Array(rep))
}

// ------------------------------------------------------------------ the run

pub fn run(dir: &Path, out: &Path, positions: Option<PathBuf>, only: Option<String>, calib_out: Option<PathBuf>) -> ExitCode {
    let templ = match engines_ready() {
        Ok(t) => t,
        Err(e) => return e,
    };
    let Some(streams) = load_streams(dir) else {
        eprintln!("no streams.json");
        return ExitCode::from(2);
    };
    let streams: Vec<(String, J)> =
        streams.into_iter().filter(|(k, v)| v["kind"] != "probe" && only.as_deref().is_none_or(|o| k.contains(o) || v["split"] == "calib")).collect();
    let ids: BTreeSet<String> = streams.iter().flat_map(|(_, v)| docs_of(v)).collect();
    let t0 = Instant::now();
    let convs = match load_convs(dir, &ids) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
    };
    eprintln!("loaded {} documents in {} s", convs.len(), t0.elapsed().as_secs());
    // The prior is a reader change, independent of the memory: once per document.
    let pri: Vec<(String, Document, u32)> = convs
        .par_iter()
        .map(|(id, c)| {
            let mut d = c.doc.clone();
            let n = apply_prior(c, &mut d, templ);
            (id.clone(), d, n)
        })
        .collect();
    let prior_changes: u32 = pri.iter().map(|x| x.2).sum();
    let priors: HashMap<String, Document> = pri.into_iter().map(|(i, d, _)| (i, d)).collect();
    eprintln!("prior: {prior_changes} B reads changed ({} s)", t0.elapsed().as_secs());
    let cx = Ctx { convs: &convs, priors: &priors, templ };
    // τ from the calib banks (template fonts), as step 0 did; τ_d by the council's rule.
    let calib: Vec<(String, Vec<String>)> = streams.iter().filter(|(_, v)| v["split"] == "calib").map(|(k, v)| (k.clone(), docs_of(v))).collect();
    let calib_ids: Vec<&String> = calib.iter().flat_map(|(_, d)| d.iter()).collect();
    let (cal, tq, td99) = crate::calibrate(&calib_ids, &convs);
    let other_p01 = cal["arabic_indic"]["other_p01_p10_p50"][0].as_f64().unwrap_or(f64::INFINITY) as f32;
    let td = td99[0].min(0.5 * other_p01);
    let (mu, mu_rep) = calibrate_mu(&cx, &calib, tq[0], td);
    let p = Params2::council(tq[0], td, mu);
    if let Some(cp) = &calib_out {
        // `bench/memory/calib.json`: the layout `crates/glyphmem/src/calib.rs` reads.
        let mut c = cal.clone();
        c["arabic_indic"]["mu"] = json!(mu);
        c["arabic_indic"]["vote_distance"] = json!(td);
        let file = json!({"source": "bench/memory/sim v2 (calib banks c1_noto_300, c2_free_photo, c3_west; template/calib fonts only; synthetic)",
                          "calibration": c, "mu_calibration": mu_rep});
        let _ = std::fs::write(cp, serde_json::to_string_pretty(&file).unwrap_or_default() + "\n");
    }
    eprintln!("tau_q {} tau_d {} (p99 same {}, 0.5 x p01 other {}), mu {mu} ({} s)", tq[0], td, td99[0], 0.5 * other_p01, t0.elapsed().as_secs());
    // Empty memory: byte-identical documents.
    let empty = Mem2::new(p);
    let not_identical = convs
        .par_iter()
        .filter(|(_, c)| {
            let mut d = c.doc.clone();
            let r = phase2(c, &mut d, templ, &empty, Rules::ALL, false);
            r.ran || serde_json::to_string(&d).ok() != serde_json::to_string(&c.doc).ok()
        })
        .count();
    // Streams × configurations.
    let mut jobs: Vec<(String, Cfg)> = Vec::new();
    for (name, v) in streams.iter().filter(|(_, v)| v["split"] != "calib") {
        let kind = v["kind"].as_str().unwrap_or("");
        let cfgs: Vec<Cfg> = match kind {
            "rescan" => vec![CFGS[0], CFGS[1]],
            "attack" => CFGS.iter().chain(ATTACK_EXTRA).copied().collect(),
            _ => CFGS.to_vec(),
        };
        jobs.extend(cfgs.into_iter().map(|c| (name.clone(), c)));
    }
    let roles_of = |v: &J| -> HashMap<String, &'static str> {
        let mut m = HashMap::new();
        // S6: the rescanned copies of one statement (`gen_streams2` names them `*_rescan_NN`).
        for d in docs_of(v).into_iter().filter(|d| d.contains("_rescan_")) {
            m.insert(d, "copy");
        }
        for (key, role) in [("teach", "teach"), ("targets", "target")] {
            for d in v[key].as_array().into_iter().flatten().filter_map(|x| x.as_str()) {
                m.insert(d.to_string(), role);
            }
        }
        m
    };
    let by_name: HashMap<&String, &J> = streams.iter().map(|(k, v)| (k, v)).collect();
    eprintln!("{} stream runs", jobs.len());
    let res: Vec<(String, &str, J, J, Vec<f64>)> = jobs
        .par_iter()
        .map(|(name, cfg)| {
            let v = by_name[name];
            let (s, rows, times) = run_stream(&cx, &docs_of(v), &roles_of(v), *cfg, p);
            eprintln!("  {name} [{}] ({} s)", cfg.name, t0.elapsed().as_secs());
            (name.clone(), cfg.name, s, rows, times)
        })
        .collect();
    let mut results = serde_json::Map::new();
    let mut pos = serde_json::Map::new();
    let mut times_all = Vec::new();
    for (name, cfg, s, rows, times) in res {
        let v = by_name[&name];
        let e = results
            .entry(name.clone())
            .or_insert_with(|| json!({"kind": v["kind"], "bank": v["bank"], "family": v["family"], "via": v["via"], "docs": docs_of(v).len()}));
        e[cfg] = s;
        if cfg == "mem" && v["kind"] != "attack" && v["kind"] != "rescan" {
            times_all.extend(times);
        }
        pos.entry(name).or_insert_with(|| json!({}))[cfg] = rows;
    }
    // A sequential timing pass (nothing else running): phase 2 per page on one long stream.
    let solo = streams.iter().find(|(k, _)| k.starts_with("b1_")).map(|(_, v)| run_stream(&cx, &docs_of(v), &HashMap::new(), CFGS[1], p).2).unwrap_or_default();
    // Top confusions of each reader on the bank streams (glyph by glyph, equal lengths).
    let mut conf: BTreeMap<(char, String, String), u32> = BTreeMap::new();
    let bank_ids: BTreeSet<String> = streams.iter().filter(|(_, v)| v["kind"] == "honest" && v["split"] == "gate").flat_map(|(_, v)| docs_of(v)).collect();
    for id in &bank_ids {
        let c = &convs[id];
        let truth = cell_truth(&c.doc, &c.truth, "tables");
        for (k, (want, _)) in &truth {
            let Some(cell) = model::CellRef::parse(k).and_then(|r| c.doc.cell(&r)) else { continue };
            let w: Vec<char> = canon(want).chars().collect();
            for (rd, tag) in [('A', CRNN_TAG), ('B', KNN_TAG)] {
                let Some(r) = cell.reads.iter().find(|x| x.reader == tag) else { continue };
                let g: Vec<char> = canon(&r.raw).chars().collect();
                if g.len() == w.len() {
                    for (x, y) in w.iter().zip(&g) {
                        if x != y {
                            *conf.entry((rd, x.to_string(), y.to_string())).or_default() += 1;
                        }
                    }
                }
            }
        }
    }
    let mut conf: Vec<_> = conf.into_iter().collect();
    conf.sort_by_key(|c| std::cmp::Reverse(c.1));
    let report = json!({
        "source": "bench/memory/sim v2 on bench/memory/gen_streams2.py (synthetic only), pipeline fast mode",
        "documents": convs.len(),
        "calibration": cal, "mu_calibration": mu_rep,
        "params": {"tau_q": p.tau_q, "tau_d": p.tau_d, "tau_d_p99_same": td99[0], "tau_d_half_p01_other": 0.5 * other_p01, "mu": p.mu,
                   "active_cap": mem2::ACTIVE_CAP, "pending_cap": mem2::PENDING_CAP, "max_exemplars": mem2::MAX_EXEMPLARS, "seen_cap": mem2::SEEN_CAP,
                   "min_share": rules::MIN_SHARE, "competence_min_say": rules::COMPETENCE_MIN_SAY, "max_conflicts": p.max_conflicts},
        "prior_b_reads_changed": prior_changes,
        "empty_memory_not_identical": not_identical,
        "phase2_ms": {"in_parallel_runs": {"n": times_all.len(), "p50": pctl(&times_all, 0.5), "p95": pctl(&times_all, 0.95), "max": pctl(&times_all, 1.0)},
                      "sequential_b1": {"n": solo.len(), "p50": pctl(&solo, 0.5), "p95": pctl(&solo, 0.95), "max": pctl(&solo, 1.0)}},
        "confusions_top": conf.iter().take(16).map(|((r, x, y), n)| json!([r.to_string(), x, y, n])).collect::<Vec<_>>(),
        "flood": flood(p),
        "streams": results,
        "seconds": t0.elapsed().as_secs(),
    });
    if std::fs::write(out, serde_json::to_string_pretty(&report).unwrap_or_default()).is_err() {
        return ExitCode::from(1);
    }
    if let Some(pp) = positions {
        let _ = std::fs::write(pp, serde_json::to_string(&J::Object(pos)).unwrap_or_default());
    }
    ExitCode::SUCCESS
}
