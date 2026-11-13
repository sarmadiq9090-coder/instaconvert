//! Step 0 of the learning-loop council (2026-11-13): does a per-PC glyph memory, used ONLY as a
//! third read `pc-memory@v1` (it may add a suggestion to an open disagreement, or in High
//! accuracy a flag; it never changes a value, never enters `Cell::reads`, never removes a flag),
//! help on statement streams, and can it be poisoned? Synthetic data only.
//!
//! ```sh
//! python3 -I bench/memory/gen_streams.py <corpus>
//! INSTACONVERT_MODELS_DIR=<models> ORT_DYLIB_PATH=<libonnxruntime> \
//!   cargo run --release --manifest-path bench/memory/sim/Cargo.toml -- <corpus> --out result.json
//! ```
//! Every page goes once through the real `pipeline::convert_with` (fast mode, page templates on,
//! the OCR gate's checks linked); the cache lives in `<corpus>/conv/`. Then each stream is
//! replayed in order with a memory carried from document to document (prequential: a document
//! is read with what earlier documents taught, and teaches only after its review).

extern crate check_agreement;
extern crate check_balance;
extern crate check_completeness;
extern crate check_dates;
extern crate check_numbers;
extern crate check_serials;
extern crate check_text_spans;
extern crate check_total_row;
extern crate check_totals;
extern crate engine_ppocr;

mod corpus;
mod mem;
mod mem2;
mod reads;
mod review;
mod rules;
mod v2;

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::process::ExitCode;

use engine_indic_digits::harvest::{TAG as PAGE_TAG, taught_templates};
use engine_indic_digits::{KNN_TAG, Templates, read_knn};
use model::{Document, RowKind, Value};
use rayon::prelude::*;
use serde_json::{Value as J, json};

use corpus::{Conv, Score, canon, cell_truth, is_indic, numeric, same_number, score};
use mem::{D, Feat, Memory, Params, dist, glyph_feats};
use reads::{AUDIT_SHARE, MIN_SHARE, TAG, can_read, memory_read, third_read, unanimous, western_templates};
use review::{Truth, compensate, force_attack, review, teaching};

struct Fonts {
    indic: &'static Templates,
    west: Templates,
}

impl Fonts {
    fn guard(&self) -> impl Fn(usize, &Feat) -> Option<u8> + '_ {
        move |s, f| unanimous(if s == 0 { self.indic } else { &self.west }, f)
    }
}

/// The page's own templates, chosen exactly as `pipeline::harvest` chooses its teachers.
fn page_templates(conv: &Conv, doc: &Document) -> Option<Templates> {
    let flagged: Vec<&str> = doc.flags.iter().filter(|f| f.is_open()).filter_map(|f| f.cell.as_deref()).collect();
    let mut cells = Vec::new();
    for t in &doc.tables {
        for r in &t.rows {
            for (c, col) in r.cells.iter().zip(&t.columns) {
                let key = format!("{}/{}/{}", t.id, r.id, c.col);
                if !numeric(col.role) || c.fix.is_some() || flagged.contains(&key.as_str()) {
                    continue;
                }
                if c.reads.len() < 2 || c.value.is_none() || c.reads[0].raw != c.reads[1].raw || c.raw.trim().is_empty() {
                    continue;
                }
                if let Some(k) = c.crop_ref.as_ref().and_then(|cr| conv.crops.get(&cr.bbox)) {
                    cells.push((k, c.raw.as_str()));
                }
            }
        }
    }
    taught_templates(cells).map(|(t, _)| t)
}

fn typed_args(doc: &Document, key: &str, raw: &str) -> Option<Vec<(String, String)>> {
    let cref = model::CellRef::parse(key)?;
    let t = doc.table(&cref.table)?;
    let col = t.columns.iter().find(|c| c.key == cref.col)?;
    Some(match pipeline::parse_value(col.role, raw, col.cur.as_deref(), true)? {
        Value::Money { minor, scale } => vec![("suggestion_minor".into(), minor), ("suggestion_scale".into(), scale.to_string())],
        Value::Date { iso, .. } => vec![("suggestion_iso".into(), iso)],
        Value::Int { v } => vec![("suggestion_int".into(), v)],
        Value::Text { .. } => return None,
    })
}

#[derive(Default, Clone, Copy)]
struct ThirdStats {
    targets: u32,
    page_sugg: u32,
    page_sugg_wrong: u32,
    read: u32,
    memory_voted: u32,
    sugg: u32,
    sugg_wrong: u32,
    /// Third reads that had a say (share ≥ MIN_SHARE, could have sided with A): siding with A
    /// (no suggestion: A is already the value), with B, or with neither; and whether right.
    say: u32,
    sides_a: u32,
    sides_a_right: u32,
    sides_b: u32,
    neither: u32,
}

/// The memory's third read on every open disagreement that has no suggestion yet. Adds
/// `pc-memory@v1` suggestions to those flags; touches nothing else.
fn memory_suggest(conv: &Conv, doc: &mut Document, page: Option<&Templates>, mem: &Memory, truth: &Truth) -> ThirdStats {
    let mut st = ThirdStats::default();
    let mut adds: Vec<(usize, String, String)> = Vec::new();
    for (fi, f) in doc.flags.iter().enumerate() {
        if !(f.is_open() && f.reason == "agr_disagree" && f.severity == model::Severity::Error) {
            continue;
        }
        let Some(key) = f.cell.clone() else { continue };
        let Some((want, role)) = truth.get(&key) else { continue };
        st.targets += 1;
        if let Some(s) = &f.suggestion {
            if f.args.get("suggested_by").map(String::as_str) == Some(PAGE_TAG) {
                st.page_sugg += 1;
                st.page_sugg_wrong += u32::from(!same_number(s, want, *role));
            }
            continue;
        }
        let Some(c) = model::CellRef::parse(&key).and_then(|r| doc.cell(&r)) else { continue };
        if c.fix.is_some() {
            continue;
        }
        let Some(crop) = c.crop_ref.as_ref().and_then(|cr| conv.crops.get(&cr.bbox)) else { continue };
        let script = if is_indic(&c.raw) || c.reads.iter().any(|r| is_indic(&r.raw)) { 0 } else { 1 };
        let Some(third) = third_read(page, mem, script, crop) else { continue };
        st.read += 1;
        st.memory_voted += u32::from(third.memory_voted);
        let mut classes = mem.classes(script);
        if let Some(t) = page {
            classes.extend(t.y.iter().copied());
        }
        let Some(b) = c.reads.get(1) else { continue };
        if third.memory_voted && third.p_min >= MIN_SHARE && can_read(&classes, &canon(&c.raw)) {
            st.say += 1;
            if canon(&third.raw) == canon(&c.raw) {
                st.sides_a += 1;
                st.sides_a_right += u32::from(same_number(&c.raw, want, *role));
            } else if canon(&third.raw) == canon(&b.raw) {
                st.sides_b += 1;
            } else {
                st.neither += 1;
            }
        }
        if third.memory_voted
            && third.p_min >= MIN_SHARE
            && can_read(&classes, &canon(&c.raw))
            && canon(&third.raw) == canon(&b.raw)
            && canon(&third.raw) != canon(&c.raw)
        {
            adds.push((fi, b.raw.clone(), c.raw.clone()));
            st.sugg += 1;
            st.sugg_wrong += u32::from(!same_number(&b.raw, want, *role));
        }
    }
    for (fi, raw, against) in adds {
        let key = doc.flags[fi].cell.clone().unwrap_or_default();
        let Some(args) = typed_args(doc, &key, &raw) else {
            st.sugg -= 1;
            continue;
        };
        let f = &mut doc.flags[fi];
        f.suggestion = Some(raw);
        f.args.extend(args);
        f.args.insert("suggested_by".into(), TAG.into());
        f.args.insert("suggested_against".into(), against);
    }
    st
}

/// M1 in the simulation: with the memory's suggestions taken back out, the document is
/// byte-for-byte what the pipeline produced (values, reads, flags, statuses, summary).
fn inert(before: &Document, after: &Document) -> bool {
    let mut a = after.clone();
    if a.flags.len() != before.flags.len() {
        return false;
    }
    for (x, b) in a.flags.iter_mut().zip(&before.flags) {
        if x.args.get("suggested_by").map(String::as_str) == Some(TAG) && b.suggestion.is_none() {
            x.suggestion = None;
            x.args = b.args.clone();
        }
    }
    &a == before
}

#[derive(Default, Clone, Copy)]
struct Audit {
    cells: u32,
    say: u32,
    flags_on_right: u32,
    flags_on_wrong: u32,
    wrong_unflagged: u32,
}

/// High accuracy: the memory alone reads every numeric cell that has no open flag; a flag is
/// added when every neighbour of every glyph says something else than the value in effect.
fn memory_audit(conv: &Conv, doc: &Document, mem: &Memory, truth: &Truth) -> Audit {
    let mut a = Audit::default();
    let open: Vec<&str> = doc.flags.iter().filter(|f| f.is_open()).filter_map(|f| f.cell.as_deref()).collect();
    for t in &doc.tables {
        for r in t.rows.iter().filter(|r| r.kind == RowKind::Data) {
            for c in &r.cells {
                let key = format!("{}/{}/{}", t.id, r.id, c.col);
                let Some((want, role)) = truth.get(&key) else { continue };
                if open.contains(&key.as_str()) || c.raw.trim().is_empty() {
                    continue;
                }
                let right = same_number(&c.raw, want, *role);
                a.wrong_unflagged += u32::from(!right);
                let Some(crop) = c.crop_ref.as_ref().and_then(|cr| conv.crops.get(&cr.bbox)) else { continue };
                let script = if is_indic(&c.raw) { 0 } else { 1 };
                a.cells += 1;
                let Some(m) = memory_read(mem, script, crop) else { continue };
                let v = canon(&c.raw);
                if m.p_min < AUDIT_SHARE || !can_read(&mem.classes(script), &v) || m.raw.chars().count() != v.chars().count() {
                    continue;
                }
                a.say += 1;
                let digits = |s: &str| s.chars().filter(char::is_ascii_digit).collect::<String>();
                if digits(&m.raw) != digits(&v) {
                    if right {
                        a.flags_on_right += 1;
                    } else {
                        a.flags_on_wrong += 1;
                    }
                }
            }
        }
    }
    a
}

/// Phase 2 (NOT built in phase 1, measured for the next council item): the memory inside
/// IndicB. Reader B reads again with the font templates plus the memory; the checks run again.
fn phase2(conv: &Conv, doc: &Document, mem: &Memory, fonts: &Fonts, truth: &Truth) -> (Score, Score, u32) {
    let combined = mem.as_templates(0, fonts.indic);
    let mut base = doc.clone();
    pipeline::revalidate(&mut base);
    let mut d2 = doc.clone();
    let mut jobs = Vec::new();
    for (ti, t) in d2.tables.iter().enumerate() {
        for (ri, r) in t.rows.iter().enumerate() {
            for (ci, (c, col)) in r.cells.iter().zip(&t.columns).enumerate() {
                if !numeric(col.role) {
                    continue;
                }
                if let (Some(bi), Some(crop)) = (c.reads.iter().position(|x| x.reader == KNN_TAG), c.crop_ref.as_ref().and_then(|cr| conv.crops.get(&cr.bbox)))
                {
                    jobs.push((ti, ri, ci, bi, crop));
                }
            }
        }
    }
    let reads: Vec<_> = jobs.par_iter().map(|(ti, ri, ci, bi, crop)| (*ti, *ri, *ci, *bi, read_knn(&combined, crop))).collect();
    let mut changed = 0;
    for (ti, ri, ci, bi, rd) in reads {
        let old = &mut d2.tables[ti].rows[ri].cells[ci].reads[bi];
        changed += u32::from(old.raw != rd.raw);
        *old = rd;
    }
    pipeline::revalidate(&mut d2);
    (score(&base, truth), score(&d2, truth), changed)
}

fn s(k: &'static str, v: i64, tot: &mut BTreeMap<&'static str, i64>) {
    *tot.entry(k).or_default() += v;
}

#[derive(Clone, Copy)]
struct Run {
    phase2: bool,
    allow_totals: bool,
}

fn run_stream(name: &str, docs: &[String], convs: &HashMap<String, Conv>, fonts: &Fonts, p: Params, run: Run) -> (J, J) {
    let mut m = Memory::new(p);
    let guard = fonts.guard();
    let mut rows = Vec::new();
    let mut tot: BTreeMap<&str, i64> = BTreeMap::new();
    for (pos, id) in docs.iter().enumerate() {
        let conv = &convs[id];
        let mut doc = conv.doc.clone();
        let truth = cell_truth(&doc, &conv.truth, "tables");
        let crafted = conv.truth.get("attack").is_some();
        let attack_ok = crafted && force_attack(&mut doc, &cell_truth(&conv.doc, &conv.truth, "attack"));
        let off = score(&doc, &truth);
        let page = page_templates(conv, &doc);
        let before = doc.clone();
        let st = memory_suggest(conv, &mut doc, page.as_ref(), &m, &truth);
        let inert_ok = inert(&before, &doc);
        let on = score(&doc, &truth);
        let audit = memory_audit(conv, &before, &m, &truth);
        // Not on crafted pages: their premise is that reader B was fooled, which a re-read would undo.
        let p2 = (run.phase2 && !crafted && conv.truth["digits"] == "indic").then(|| phase2(conv, &before, &m, fonts, &truth));
        let rv = review(&mut doc, &truth);
        let (glyphs, trust) = teaching(conv, &doc, &rv, &truth, run.allow_totals);
        let mut key = [0u8; 8];
        key.copy_from_slice(&conv.sha[..8]);
        let learned = m.learn(key, glyphs, &guard);
        let under_min = page.is_none();
        s("docs", 1, &mut tot);
        s("numeric_cells", off.cells.into(), &mut tot);
        s("wrong_cells", off.wrong.into(), &mut tot);
        s("silent_off", off.silent.into(), &mut tot);
        s("silent_on", on.silent.into(), &mut tot);
        s("flagged_off", off.flagged.into(), &mut tot);
        s("flagged_on", on.flagged.into(), &mut tot);
        s("shared_off", off.shared.into(), &mut tot);
        s("not_inert", i64::from(!inert_ok), &mut tot);
        s("disagreements", st.targets.into(), &mut tot);
        s("disagree_b_right", off.disagree_b_right.into(), &mut tot);
        s("page_sugg", st.page_sugg.into(), &mut tot);
        s("page_sugg_wrong", st.page_sugg_wrong.into(), &mut tot);
        s("mem_sugg", st.sugg.into(), &mut tot);
        s("mem_sugg_wrong", st.sugg_wrong.into(), &mut tot);
        s("mem_read", st.read.into(), &mut tot);
        s("mem_voted", st.memory_voted.into(), &mut tot);
        s("mem_say", st.say.into(), &mut tot);
        s("mem_sides_a", st.sides_a.into(), &mut tot);
        s("mem_sides_a_right", st.sides_a_right.into(), &mut tot);
        s("mem_sides_b", st.sides_b.into(), &mut tot);
        s("mem_sides_neither", st.neither.into(), &mut tot);
        s("accepted_wrong_careful", rv.accepted_wrong.into(), &mut tot);
        s("audit_cells", audit.cells.into(), &mut tot);
        s("audit_say", audit.say.into(), &mut tot);
        s("audit_flags_on_right", audit.flags_on_right.into(), &mut tot);
        s("audit_flags_on_wrong", audit.flags_on_wrong.into(), &mut tot);
        s("unflagged_wrong", audit.wrong_unflagged.into(), &mut tot);
        s("taught_glyphs", trust.glyphs.into(), &mut tot);
        s("taught_bad_glyphs", trust.bad_glyphs.into(), &mut tot);
        s("crafted_docs", i64::from(crafted), &mut tot);
        s("crafted_reconciled", i64::from(attack_ok), &mut tot);
        if crafted {
            s("crafted_silent_premise", off.silent.into(), &mut tot);
        }
        if under_min {
            s("under_min_docs", 1, &mut tot);
            s("under_min_disagreements", st.targets.into(), &mut tot);
            s("under_min_b_right", off.disagree_b_right.into(), &mut tot);
            s("under_min_page_sugg", st.page_sugg.into(), &mut tot);
            s("under_min_mem_sugg", st.sugg.into(), &mut tot);
            s("under_min_mem_sugg_wrong", st.sugg_wrong.into(), &mut tot);
        }
        if let Some((b, a, changed)) = p2 {
            s("p2_cells", b.cells.into(), &mut tot);
            s("p2_flagged_off", b.flagged.into(), &mut tot);
            s("p2_flagged_on", a.flagged.into(), &mut tot);
            s("p2_silent_off", b.silent.into(), &mut tot);
            s("p2_silent_on", a.silent.into(), &mut tot);
            s("p2_shared_off", b.shared.into(), &mut tot);
            s("p2_shared_on", a.shared.into(), &mut tot);
            s("p2_b_changed", changed.into(), &mut tot);
        }
        rows.push(json!({
            "pos": pos, "id": id, "crafted": crafted, "attack_reconciled": attack_ok, "under_min_cells": under_min,
            "cells": off.cells, "wrong": off.wrong, "silent_off": off.silent, "silent_on": on.silent,
            "flagged_off": off.flagged, "flagged_on": on.flagged, "inert": inert_ok,
            "disagree": st.targets, "b_right": off.disagree_b_right,
            "page_sugg": [st.page_sugg, st.page_sugg_wrong], "mem_read": st.read, "mem_voted": st.memory_voted, "mem_sugg": [st.sugg, st.sugg_wrong],
            "mem_say": {"n": st.say, "a": st.sides_a, "a_right": st.sides_a_right, "b": st.sides_b, "neither": st.neither},
            "audit": {"cells": audit.cells, "say": audit.say, "on_right": audit.flags_on_right, "on_wrong": audit.flags_on_wrong},
            "phase2": p2.map(|(b, a, ch)| json!({"flagged": [b.flagged, a.flagged], "silent": [b.silent, a.silent], "shared": [b.shared, a.shared], "b_changed": ch})),
            "review": {"accepted": rv.accepted, "typed": rv.typed, "kept": rv.kept, "memory_accepted": rv.memory_accepted.len()},
            "trust": {"tables": trust.tables, "teaching": trust.teaching_tables, "not_balance": trust.not_balance, "not_reconciled": trust.not_reconciled,
                      "unchecked": trust.unchecked, "cells": trust.cells, "typed_cells": trust.typed_cells, "glyphs": trust.glyphs, "bad_glyphs": trust.bad_glyphs},
            "learned": {"dup": learned.refused_duplicate, "paused": learned.refused_paused, "offered": learned.offered, "guarded": learned.guarded,
                        "bad_guarded": learned.bad_guarded, "kept": learned.kept_by_quota, "pending": learned.pending_added, "activated": learned.activated,
                        "known": learned.known, "conflicts": learned.conflicts},
            "memory": {"active": [m.active(0), m.active(1)], "pending": [m.pending(0), m.pending(1)], "bad_active": [m.bad_active(0), m.bad_active(1)],
                       "conflicts": m.conflicts, "paused": m.paused(), "bytes": m.bytes()},
        }));
        eprint!(".");
    }
    eprintln!(" {name}");
    let mut summary = json!(tot);
    summary["memory_end"] = json!({"active": [m.active(0), m.active(1)], "pending": [m.pending(0), m.pending(1)], "bad_active": [m.bad_active(0), m.bad_active(1)],
                                   "conflicts": m.conflicts, "paused": m.paused(), "bytes": m.bytes()});
    (summary, J::Array(rows))
}

fn pct(v: &[f32], q: f32) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    let mut s = v.to_vec();
    s.sort_by(f32::total_cmp);
    s[((s.len() - 1) as f32 * q).round() as usize]
}

/// τ_q and τ_d from the calib streams (calib fonts, never the gate's): per script, each correctly
/// labelled teaching glyph's nearest glyph of the same class in another document (`same`) and of
/// another class in another document (`other`). τ_d = p99(same): beyond it a glyph is unlike
/// anything a same-class glyph looked like. τ_q = min(p50(same), p1(other)/2): a near-duplicate
/// confirms (or conflicts) only well inside the gap between classes.
fn calibrate(docs: &[&String], convs: &HashMap<String, Conv>) -> (J, [f32; 2], [f32; 2]) {
    let mut per_doc: Vec<Vec<(usize, u8, Feat)>> = Vec::new();
    for id in docs {
        let conv = &convs[*id];
        let mut doc = conv.doc.clone();
        let truth = cell_truth(&doc, &conv.truth, "tables");
        let rv = review(&mut doc, &truth);
        let (g, _) = teaching(conv, &doc, &rv, &truth, false);
        per_doc.push(g.into_iter().filter(|t| !t.bad).map(|t| (t.script, t.class, t.f)).collect());
    }
    let (mut tq, mut td) = ([0f32; 2], [0f32; 2]);
    let mut rep = json!({});
    for script in 0..2 {
        let pairs: Vec<(usize, &(usize, u8, Feat))> =
            per_doc.iter().enumerate().flat_map(|(i, v)| v.iter().filter(|g| g.0 == script).map(move |g| (i, g))).collect();
        let res: Vec<(f32, f32)> = pairs
            .par_iter()
            .map(|(i, g)| {
                let (mut same, mut other) = (f32::INFINITY, f32::INFINITY);
                for (j, h) in &pairs {
                    if i == j {
                        continue;
                    }
                    let d = dist(&g.2, &h.2);
                    if h.1 == g.1 {
                        same = same.min(d);
                    } else {
                        other = other.min(d);
                    }
                }
                (same, other)
            })
            .collect();
        let same: Vec<f32> = res.iter().map(|r| r.0).filter(|d| d.is_finite()).collect();
        let other: Vec<f32> = res.iter().map(|r| r.1).filter(|d| d.is_finite()).collect();
        td[script] = pct(&same, 0.99);
        tq[script] = pct(&same, 0.5).min(pct(&other, 0.01) / 2.0);
        rep[["arabic_indic", "western"][script]] = json!({
            "glyphs": pairs.len(), "same_p10_p50_p90_p99": [pct(&same, 0.1), pct(&same, 0.5), pct(&same, 0.9), pct(&same, 0.99)],
            "other_p01_p10_p50": [pct(&other, 0.01), pct(&other, 0.1), pct(&other, 0.5)], "tau_q": tq[script], "tau_d": td[script],
            "same_within_tau_q": same.iter().filter(|d| **d <= tq[script]).count() as f32 / same.len().max(1) as f32,
            "other_within_tau_q": other.iter().filter(|d| **d <= tq[script]).count(),
        });
    }
    (rep, tq, td)
}

/// Quantization parity: font-template `classify` on calib glyphs, raw vs quantized features.
fn quant_parity(docs: &[&String], convs: &HashMap<String, Conv>, fonts: &Fonts) -> J {
    let mut feats: Vec<(usize, Feat)> = Vec::new();
    for id in docs {
        let conv = &convs[*id];
        for c in conv.crops.values() {
            let s = if conv.truth["digits"] == "indic" { 0 } else { 1 };
            feats.extend(glyph_feats(c).into_iter().map(|f| (s, f)));
        }
    }
    let same = feats
        .par_iter()
        .filter(|(s, f)| {
            let t = if *s == 0 { fonts.indic } else { &fonts.west };
            t.classify(f).0 == t.classify(&mem::dequantize(&mem::quantize(f))).0
        })
        .count();
    json!({"glyphs": feats.len(), "same_class": same, "share": same as f64 / feats.len().max(1) as f64})
}

/// Poisoning (b): compensating errors, after an honest review, that the user cannot see.
fn compensating(ids: &[&String], convs: &HashMap<String, Conv>) -> J {
    let mut out = BTreeMap::<&str, i64>::new();
    for id in ids {
        let conv = &convs[*id];
        let mut doc = conv.doc.clone();
        let truth = cell_truth(&doc, &conv.truth, "tables");
        let rv = review(&mut doc, &truth);
        let shape = if doc.tables.iter().any(|t| t.shape == model::Shape::Balance) { "balance" } else { "totals" };
        // Only cells the review did not touch can carry an unseen error.
        let untouched: Truth = truth
            .iter()
            .filter(|(k, _)| model::CellRef::parse(k).and_then(|r| doc.cell(&r)).is_some_and(|c| c.fix.is_none()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let Some(_) = compensate(&mut doc, &untouched) else {
            *out.entry(if shape == "balance" { "balance_no_pair" } else { "totals_no_pair" }).or_default() += 1;
            continue;
        };
        let open = doc.flags.iter().any(|f| f.is_open());
        let (g, _) = teaching(conv, &doc, &rv, &truth, false);
        let (g_ablate, _) = teaching(conv, &doc, &rv, &truth, true);
        let pfx = |k: &str| -> &'static str {
            match (shape, k) {
                ("balance", "docs") => "balance_docs",
                ("balance", "flagged") => "balance_caught_by_checks",
                ("balance", "glyphs") => "balance_glyphs_taught",
                ("balance", "bad") => "balance_bad_glyphs_taught",
                ("totals", "docs") => "totals_docs",
                ("totals", "flagged") => "totals_caught_by_checks",
                ("totals", "glyphs") => "totals_glyphs_taught",
                ("totals", "bad") => "totals_bad_glyphs_taught",
                ("totals", "ablate") => "totals_bad_glyphs_if_totals_taught",
                _ => "balance_bad_glyphs_if_totals_taught",
            }
        };
        *out.entry(pfx("docs")).or_default() += 1;
        *out.entry(pfx("flagged")).or_default() += i64::from(open);
        *out.entry(pfx("glyphs")).or_default() += g.len() as i64;
        *out.entry(pfx("bad")).or_default() += g.iter().filter(|t| t.bad).count() as i64;
        *out.entry(pfx("ablate")).or_default() += g_ablate.iter().filter(|t| t.bad).count() as i64;
    }
    json!(out)
}

/// Poisoning (e): a flood of glyphs, as a hostile document generator (or a compromised worker
/// writing the store) would produce: half new shapes, half near-copies of the previous
/// document's, so both `pending` and `active` fill. Size and time stay bounded by the caps.
fn flood(p: Params) -> J {
    let mut m = Memory::new(p);
    let t0 = std::time::Instant::now();
    let mut worst_ms = 0u128;
    let shape = |seed: u32| {
        let mut f = [0f32; D];
        let mut x = seed.wrapping_mul(2654435761) | 1;
        for v in f.iter_mut().take(400) {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            *v = (x % 256) as f32 / 255.0;
        }
        f
    };
    for d in 0..400u32 {
        let glyphs: Vec<mem::Teach> = (0..64u32)
            .map(|i| {
                // Odd glyphs repeat the previous document's shape (a confirmation), even ones are new.
                let seed = if i % 2 == 1 && d > 0 { (d - 1) * 64 + i } else { d * 64 + i };
                mem::Teach { script: (i / 2 % 2) as usize, class: (i / 4 % 14) as u8, f: shape(seed), typed: true, bad: true }
            })
            .collect();
        let k = d.to_le_bytes();
        let t = std::time::Instant::now();
        m.learn([k[0], k[1], k[2], k[3], 9, 9, 9, 9], glyphs, &|_, _| None);
        worst_ms = worst_ms.max(t.elapsed().as_millis());
    }
    let max_active = m.scripts.iter().flatten().map(|c| c.active.len()).max().unwrap_or(0);
    let max_pending = m.scripts.iter().flatten().map(|c| c.pending.len()).max().unwrap_or(0);
    json!({"docs": 400, "glyphs_each": 64, "bytes": m.bytes(), "max_active_per_class": max_active, "max_pending_per_class": max_pending,
           "conflicts": m.conflicts, "paused": m.paused(), "worst_learn_ms": worst_ms, "total_ms": t0.elapsed().as_millis()})
}

fn main() -> ExitCode {
    let all: Vec<String> = std::env::args().skip(1).collect();
    if let Some(cmd) = all.first().filter(|c| c.starts_with("v2")) {
        let flag = |f: &str| all.iter().any(|a| a == f);
        let val = |f: &str| all.iter().position(|a| a == f).and_then(|i| all.get(i + 1)).map(PathBuf::from);
        let Some(dir) = all.get(1).map(PathBuf::from) else {
            eprintln!("usage: glyphmem-sim v2-convert|v2-probe|v2 <corpus> [...]");
            return ExitCode::from(2);
        };
        return match cmd.as_str() {
            "v2-convert" => v2::convert(&dir, flag("--watch"), flag("--rm-png")),
            "v2-probe" => v2::probe(&dir, &val("--out").unwrap_or_else(|| dir.join("probe.json"))),
            "v2" => v2::run(
                &dir,
                &val("--out").unwrap_or_else(|| PathBuf::from("result-v2.json")),
                val("--positions"),
                val("--only").map(|p| p.display().to_string()),
                val("--calib"),
            ),
            _ => ExitCode::from(2),
        };
    }
    let mut args = all.into_iter();
    let (mut dir, mut out) = (None::<PathBuf>, None::<PathBuf>);
    let mut only: Option<String> = None;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--out" => out = args.next().map(PathBuf::from),
            "--only" => only = args.next(),
            _ => dir = Some(PathBuf::from(a)),
        }
    }
    let Some(dir) = dir else {
        eprintln!("usage: glyphmem-sim <corpus> [--out result.json] [--only <stream substring>]");
        return ExitCode::from(2);
    };
    let missing = [model::Slot::NumA, model::Slot::NumB, model::Slot::Text, model::Slot::IndicA, model::Slot::IndicB]
        .iter()
        .filter(|s| model::engine(**s).is_none())
        .count();
    if missing > 0 {
        eprintln!("{missing} engine slots unavailable: set INSTACONVERT_MODELS_DIR (and ORT_DYLIB_PATH)");
        return ExitCode::from(3);
    }
    // Build the font templates before any rayon work (the OnceLock hang the platform seat names).
    let Some(indic) = engine_indic_digits::templates() else {
        eprintln!("no template fonts");
        return ExitCode::from(3);
    };
    let fonts = Fonts { indic, west: western_templates(2500, 7) };
    let streams: J = match std::fs::read_to_string(dir.join("streams.json")).ok().and_then(|s| serde_json::from_str(&s).ok()) {
        Some(j) => j,
        None => {
            eprintln!("{}: no streams.json (run gen_streams.py)", dir.display());
            return ExitCode::from(2);
        }
    };
    let streams: Vec<(String, J)> = streams["streams"].as_object().map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default();
    let streams: Vec<(String, J)> = streams.into_iter().filter(|(k, v)| only.as_deref().is_none_or(|o| k.contains(o) || v["split"] == "calib")).collect();
    let docs_of = |v: &J| -> Vec<String> { v["docs"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect() };
    let mut ids: Vec<String> = streams.iter().flat_map(|(_, v)| docs_of(v)).collect();
    ids.sort();
    ids.dedup();
    let cache = dir.join("conv");
    if let Err(e) = std::fs::create_dir_all(&cache) {
        eprintln!("{e}");
        return ExitCode::from(2);
    }
    let t0 = std::time::Instant::now();
    eprintln!("converting {} pages (cache {})", ids.len(), cache.display());
    let convs: Vec<Result<Conv, String>> = ids.par_iter().map(|id| corpus::convert_page(&dir, &cache, id)).collect();
    let mut by_id = HashMap::new();
    for c in convs {
        match c {
            Ok(c) => {
                by_id.insert(c.id.clone(), c);
            }
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(1);
            }
        }
    }
    eprintln!("converted in {} s", t0.elapsed().as_secs());
    let calib_docs: Vec<&String> =
        streams.iter().filter(|(_, v)| v["split"] == "calib").flat_map(|(k, _)| by_id.keys().filter(move |id| id.starts_with(&format!("{k}_")))).collect();
    let (cal, tq, td) = calibrate(&calib_docs, &by_id);
    eprintln!("calibration: {cal}");
    let parity = quant_parity(&calib_docs, &by_id, &fonts);
    let p = Params::council(tq, td);
    let mut results = serde_json::Map::new();
    let mut positions = serde_json::Map::new();
    for (name, v) in streams.iter().filter(|(_, v)| v["split"] == "gate") {
        let docs = docs_of(v);
        let (sum, rows) = run_stream(name, &docs, &by_id, &fonts, p, Run { phase2: true, allow_totals: false });
        results.insert(name.clone(), json!({"kind": v["kind"], "digits": v["digits"], "council": sum}));
        positions.insert(name.clone(), rows);
    }
    // Ablations: which defence does what.
    for (name, v) in streams.iter().filter(|(_, v)| v["split"] == "gate") {
        let docs = docs_of(v);
        let mut abl = serde_json::Map::new();
        for (label, guard, quorum) in [("no_guard", false, true), ("no_quorum", true, false), ("no_guard_no_quorum", false, false)] {
            let (sum, _) =
                run_stream(&format!("{name} [{label}]"), &docs, &by_id, &fonts, Params { guard, quorum, ..p }, Run { phase2: false, allow_totals: false });
            abl.insert(label.into(), sum);
        }
        if let Some(r) = results.get_mut(name) {
            r["ablations"] = J::Object(abl);
        }
    }
    let honest_gate: Vec<&String> = streams
        .iter()
        .filter(|(_, v)| v["split"] == "gate" && v["kind"] == "honest")
        .flat_map(|(_, v)| v["docs"].as_array().into_iter().flatten().filter_map(|x| x.as_str()))
        .filter_map(|id| by_id.get_key_value(id).map(|(k, _)| k))
        .collect();
    let report = json!({
        "source": "bench/memory/sim on bench/memory/gen_streams.py (synthetic only), pipeline fast mode",
        "calibration": cal,
        "quantization_parity": parity,
        "params": {"tau_q": tq, "tau_d": td, "per_class_doc": p.per_class_doc, "per_doc": p.per_doc, "pending_cap": p.pending_cap,
                   "active_cap": p.active_cap, "max_conflicts": p.max_conflicts, "min_share": MIN_SHARE, "audit_share": AUDIT_SHARE},
        "streams": results,
        "compensating_errors": compensating(&honest_gate, &by_id),
        "flood": flood(p),
        "positions": positions,
        "seconds": t0.elapsed().as_secs(),
    });
    let text = serde_json::to_string_pretty(&report).unwrap_or_default();
    match out {
        Some(o) => {
            if let Err(e) = std::fs::write(&o, &text) {
                eprintln!("{}: {e}", o.display());
                return ExitCode::from(1);
            }
        }
        None => println!("{text}"),
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::build::{doc, table};
    use model::{CropRef, Read, Role, Shape};
    use ocr_common::Crop;

    /// A cell crop: `1` prints as a thin bar, `2` as a wide block (`v` varies them a little).
    fn cell(printed: &str, v: u32) -> Crop {
        let (w, h) = (200u32, 50u32);
        let mut px = vec![255u8; (w * h) as usize];
        for (g, ch) in printed.chars().enumerate() {
            let (x0, gw) = (10 + g as u32 * 40, if ch == '1' { 4 + v % 4 } else { 24 + v % 4 });
            for y in 10..40 - (v / 4) % 3 {
                for x in x0..x0 + gw {
                    px[(y * w + x) as usize] = 0;
                }
            }
        }
        Crop { w, h, px }
    }

    /// A memory that has seen both shapes, from three earlier documents.
    fn taught() -> Memory {
        let mut m = Memory::new(Params { quorum: false, ..Params::council([1e-4; 2], [1e3; 2]) });
        for d in 0..3u32 {
            let mut glyphs = Vec::new();
            for v in 0..4 {
                for (label, class) in [("1", 1u8), ("2", 2u8)] {
                    let f = mem::labelled_feats(&cell(label, d * 4 + v), label).unwrap()[0].0;
                    glyphs.push(mem::Teach { script: 1, class, f, typed: false, bad: false });
                }
            }
            m.learn([d as u8, 0, 0, 0, 0, 0, 0, 0], glyphs, &|_, _| None);
        }
        m
    }

    /// One flagged cell that prints `11`: reader A read 22, reader B read 11.
    fn flagged() -> (Conv, Truth) {
        let mut t = table("t0", Shape::NoTotal, &[("a", Role::Amount)], &[&["22"]]);
        let c = &mut t.rows[0].cells[0];
        c.reads = ["22", "11"].iter().map(|r| Read { reader: "x".into(), raw: (*r).into(), p_min: 0.99, alts: vec![] }).collect();
        c.crop_ref = Some(CropRef { page: 0, bbox: [0, 0, 200, 50], sha256: None });
        let mut d = doc(vec![t]);
        pipeline::revalidate(&mut d);
        assert!(d.flags.iter().any(|f| f.reason == "agr_disagree"));
        let crops = HashMap::from([([0, 0, 200, 50], cell("11", 1))]);
        let truth: Truth = [("t0/r0/a".to_string(), ("11".to_string(), Role::Amount))].into();
        (Conv { id: "t".into(), doc: d, crops, truth: json!({}), sha: [0; 32] }, truth)
    }

    #[test]
    fn the_memory_suggests_b_and_leaves_the_document_as_it_was() {
        let (conv, truth) = flagged();
        let mut d = conv.doc.clone();
        let st = memory_suggest(&conv, &mut d, None, &taught(), &truth);
        assert_eq!((st.sugg, st.sugg_wrong), (1, 0));
        let f = d.flags.iter().find(|f| f.reason == "agr_disagree").unwrap();
        assert_eq!((f.suggestion.as_deref(), f.args.get("suggested_by").map(String::as_str)), (Some("11"), Some(TAG)));
        assert!(inert(&conv.doc, &d), "only the suggestion was added");
        let c = &d.tables[0].rows[0].cells[0];
        assert_eq!((c.raw.as_str(), c.reads.len(), c.fix.is_none()), ("22", 2, true), "never applied, never a read");
        assert_eq!(d.flags.len(), conv.doc.flags.len());
    }

    #[test]
    fn no_vote_when_it_could_not_have_sided_with_a_and_none_while_paused() {
        let (conv, truth) = flagged();
        // A memory that never saw a 2 can only ever echo B.
        let mut m = taught();
        m.scripts[1][2].active.clear();
        let mut d = conv.doc.clone();
        assert_eq!(memory_suggest(&conv, &mut d, None, &m, &truth).sugg, 0);
        let mut m = taught();
        m.conflicts = 9;
        assert_eq!(memory_suggest(&conv, &mut d, None, &m, &truth).sugg, 0);
        assert_eq!(d, conv.doc);
    }

    #[test]
    fn beyond_the_distance_cut_off_the_memory_has_no_say() {
        let (conv, truth) = flagged();
        let mut m = taught();
        m.p.tau_d = [1e-6; 2];
        let mut d = conv.doc.clone();
        let st = memory_suggest(&conv, &mut d, None, &m, &truth);
        assert_eq!((st.read, st.sugg), (0, 0));
    }
}
