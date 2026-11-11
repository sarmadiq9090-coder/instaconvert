//! Pixel probe for the span re-read (O3b): the scan gate's pages hold few stray marks, so this
//! draws them. For every details cell of the statement pages of a gate corpus
//! (`crates/pipeline/bench/gen_scan.py`), on the page as read:
//! - `bar`, `bar_near`: a thin vertical rule at the cell's left edge, well apart or close (a
//!   border remnant);
//! - `dots`: two dots after the text's end (left of an Arabic cell, right of an English one).
//!
//! Then the page is read again and each marked cell scored: was the mark read into the text, was
//! it flagged, by the re-read (`pipe_span_*`) or the text check (`tsp_*`), and is the suggestion
//! the cell as first read. Span flags on the unmarked pages are false alarms.
//!
//! ```sh
//! cargo run --release -p pipeline --example span_probe -- <corpus>/gate [--out probe.json]
//! ```
//! Synthetic pages only. Never writes `bench/accuracy.json`.

extern crate check_text_spans;
extern crate engine_indic_digits;
extern crate engine_ppocr;

use std::collections::BTreeMap;
use std::path::Path;

use image::GrayImage;
use model::{Document, Mode, Role, Source, SourceKind};
use pipeline::{Options, PageData, convert};
use rayon::prelude::*;
use serde_json::{Value as J, json};

/// (table, row, col, bbox, raw) of every details cell with ink.
fn details(d: &Document) -> Vec<(String, [u32; 4], String)> {
    let mut out = Vec::new();
    for t in &d.tables {
        let Some(col) = t.column(Role::Details) else { continue };
        for r in &t.rows {
            if let Some(c) = r.cell(&col.key)
                && let Some(cr) = &c.crop_ref
                && !c.raw.trim().is_empty()
            {
                out.push((format!("{}/{}/{}", t.id, r.id, col.key), cr.bbox, c.raw.clone()));
            }
        }
    }
    out
}

fn has_arabic(s: &str) -> bool {
    s.chars().any(|c| ('\u{0621}'..='\u{064A}').contains(&c))
}

fn ink(img: &mut GrayImage, x0: u32, y0: u32, w: u32, h: u32) {
    for y in y0..(y0 + h).min(img.height()) {
        for x in x0..(x0 + w).min(img.width()) {
            img.put_pixel(x, y, image::Luma([20]));
        }
    }
}

/// Draw `mark` beside each cell box.
fn marked(img: &GrayImage, cells: &[(String, [u32; 4], String)], mark: &str) -> GrayImage {
    let mut m = img.clone();
    for (_, [x, y, w, h], raw) in cells {
        let unit = (*h / 6).max(3);
        match mark {
            "bar" => ink(&mut m, x.saturating_sub(*h * 3 / 4), *y + 2, (*h / 12).max(2), h.saturating_sub(4)),
            "bar_near" => ink(&mut m, x.saturating_sub(*h / 3), *y + 2, (*h / 12).max(2), h.saturating_sub(4)),
            _ => {
                // Two dots on the baseline after the text's end.
                let left = has_arabic(raw);
                for k in 0..2u32 {
                    let off = unit * 2 * k + unit;
                    let dx = if left { x.saturating_sub(off + unit) } else { x + w + off };
                    ink(&mut m, dx, y + h - unit - 2, unit, unit);
                }
            }
        }
    }
    m
}

fn read(img: GrayImage, dpi: u32, id: &str) -> (Document, GrayImage) {
    let src = Source { sha256: id.into(), kind: SourceKind::Scan, pages: 1, locked: false, name: None };
    let (d, mut imgs) = convert(&[PageData { i: 0, dpi, image: img, chars: vec![] }], &Options { mode: Mode::Fast, source: src });
    let used = imgs.pop().unwrap_or_default();
    (d, used)
}

fn span_flag<'a>(d: &'a Document, cell: &str) -> Option<&'a model::Flag> {
    d.flags.iter().find(|f| f.is_open() && f.cell.as_deref() == Some(cell) && (f.reason.starts_with("pipe_span_") || f.reason.starts_with("tsp_")))
}

/// The cell of `d` whose box overlaps `b` most.
fn same_cell(d: &Document, b: [u32; 4]) -> Option<(String, &str)> {
    let mut best: Option<(u64, String, &str)> = None;
    for t in &d.tables {
        for r in &t.rows {
            for c in &r.cells {
                let Some(cr) = &c.crop_ref else { continue };
                let [x, y, w, h] = cr.bbox;
                let ox = (x + w).min(b[0] + b[2]).saturating_sub(x.max(b[0])) as u64;
                let oy = (y + h).min(b[1] + b[3]).saturating_sub(y.max(b[1])) as u64;
                if ox * oy > 0 && best.as_ref().is_none_or(|bb| ox * oy > bb.0) {
                    best = Some((ox * oy, format!("{}/{}/{}", t.id, r.id, c.col), c.raw.as_str()));
                }
            }
        }
    }
    best.map(|b| (b.1, b.2))
}

fn probe(dir: &Path, id: &str) -> Option<(BTreeMap<String, [u64; 6]>, u64, Vec<String>)> {
    let truth: J = serde_json::from_str(&std::fs::read_to_string(dir.join(format!("{id}.json"))).ok()?).ok()?;
    let dpi = truth["dpi"].as_u64().unwrap_or(300) as u32;
    let img = image::open(dir.join(format!("{id}.png"))).ok()?.to_luma8();
    let (d0, used) = read(img, dpi, id);
    let cells = details(&d0);
    let false_alarms = cells.iter().filter(|c| span_flag(&d0, &c.0).is_some()).count() as u64;
    let mut by: BTreeMap<String, [u64; 6]> = BTreeMap::new();
    let mut ex = Vec::new();
    for mark in ["bar", "bar_near", "dots"] {
        let (d1, _) = read(marked(&used, &cells, mark), dpi, id);
        for (_, b, raw0) in &cells {
            let Some((cref, raw1)) = same_cell(&d1, *b) else { continue };
            let lang = if has_arabic(raw0) { "ar" } else { "en" };
            let t = by.entry(format!("{mark}/{lang}")).or_default();
            // [cells, read the same, read with a slip the text shows, flagged by span, by the re-read, suggestion right]
            t[0] += 1;
            let slip = raw1 != raw0;
            t[1] += u64::from(!slip);
            if !slip {
                continue;
            }
            let shown = check_text_spans::edge_trim(raw1).is_some_and(|tr| tr.rest.split_whitespace().eq(raw0.split_whitespace()));
            t[2] += u64::from(shown);
            let f = span_flag(&d1, &cref);
            t[3] += u64::from(f.is_some());
            t[4] += u64::from(f.is_some_and(|f| f.reason.starts_with("pipe_span_")));
            let right = f.and_then(|f| f.suggestion.as_deref()).is_some_and(|s| s.split_whitespace().eq(raw0.split_whitespace()));
            t[5] += u64::from(right);
            if !right && ex.len() < 12 {
                ex.push(format!("{mark} | {raw0} | {raw1} | {:?}", f.map(|f| (&f.reason, &f.suggestion))));
            }
        }
    }
    Some((by, false_alarms, ex))
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut dir, mut out) = (None, None);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--out" => out = args.next(),
            _ => dir = Some(a),
        }
    }
    let dir = std::path::PathBuf::from(dir.expect("usage: span_probe <corpus>/gate [--out file]"));
    let mut ids: Vec<String> = std::fs::read_dir(&dir)
        .expect("corpus")
        .flatten()
        .filter_map(|e| e.file_name().to_string_lossy().strip_suffix(".png").map(String::from))
        .filter(|id| ["english_", "ledger_", "totals_", "twocol_"].iter().any(|p| id.starts_with(p)))
        .collect();
    ids.sort();
    let results: Vec<_> = ids.par_iter().filter_map(|id| probe(&dir, id)).collect();
    let mut by: BTreeMap<String, [u64; 6]> = BTreeMap::new();
    let (mut false_alarms, mut examples) = (0u64, Vec::new());
    for (b, f, ex) in results {
        for (k, v) in b {
            let t = by.entry(k).or_default();
            for i in 0..6 {
                t[i] += v[i];
            }
        }
        false_alarms += f;
        examples.extend(ex.into_iter().take(4));
    }
    let marks: serde_json::Map<String, J> = by
        .into_iter()
        .map(|(k, v)| {
            (k, json!({"cells": v[0], "read_unchanged": v[1], "read_with_slip": v[0] - v[1], "slip_shown_at_edge": v[2], "span_flagged": v[3], "by_reread": v[4], "suggestion_right": v[5]}))
        })
        .collect();
    let report = json!({"pages": ids.len(), "marks": marks, "span_flags_on_unmarked_details": false_alarms, "misses": examples});
    let s = serde_json::to_string_pretty(&report).unwrap_or_default();
    match out {
        Some(p) if p.ends_with("accuracy.json") => panic!("the probe never writes accuracy.json"),
        Some(p) => std::fs::write(&p, s).unwrap_or_else(|e| panic!("{p}: {e}")),
        None => println!("{s}"),
    }
}
