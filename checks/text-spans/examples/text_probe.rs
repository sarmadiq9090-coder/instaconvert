//! Synthetic text probe for the O3b text-span slips (the bench's scans hold few of them).
//!
//! ```sh
//! cargo run -q -p check-text-spans --example text_probe -- bench/text-probe/lines.txt [--out probe.json]
//! ```
//! Each line of the file is a span read correctly. The probe makes, from each, the slips of the
//! three classes (a stray «ا» / «|» / "l" / «١» at an edge; ".." / "~" / "’" / "ـ" after the last
//! word or number; each dropped space of an English span) and runs the `text-spans` check on them
//! as OCR'd table cells: what is flagged, whether the suggestion is the line as printed, and
//! false flags on the lines as printed. It measures the text-only layer: the pipeline's re-read
//! needs pixels and is measured by the scan gate. Never writes `bench/accuracy.json`.

use std::collections::BTreeMap;

use check_text_spans::TextSpans;
use model::build::{doc, table};
use model::{Check, Read, Role, Shape};
use serde_json::{Value as J, json};

/// (class, variant, the slip applied to `line`, the suggestion wanted: `line`, or `None` when the
/// text alone may not suggest one).
fn slips(line: &str) -> Vec<(&'static str, &'static str, String, Option<String>)> {
    let arabic = line.chars().any(|c| ('\u{0621}'..='\u{064A}').contains(&c));
    let ends_with_digit = line.chars().last().is_some_and(|c| c.is_ascii_digit() || ('٠'..='٩').contains(&c));
    let mut v = vec![
        ("stray_edge", "bar_first", format!("| {line}"), Some(line.to_string())),
        ("stray_edge", "bar_glued_last", format!("{line}|"), Some(line.to_string())),
        // «١» and "I" are printed alone too: only the pixels may call them strays.
        ("stray_edge", "indic_one_last", format!("{line} ١"), None),
    ];
    if arabic {
        let last = line.split_whitespace().last().unwrap_or_default();
        // A lone «ا» after a non-joining letter may be the word's own final alef.
        let joins = !last.ends_with(['ا', 'أ', 'إ', 'آ', 'د', 'ذ', 'ر', 'ز', 'و', 'ؤ', 'ة', 'ء']) && !ends_with_digit;
        v.push(("stray_edge", "alef_last", format!("{line} ا"), joins.then(|| line.to_string())));
    } else {
        v.push(("stray_edge", "l_last", format!("{line} l"), Some(line.to_string())));
    }
    let word_end = !ends_with_digit;
    v.push(("trailing_extra", "two_dots", format!("{line}.."), word_end.then(|| line.to_string())));
    v.push(("trailing_extra", "tilde", format!("{line}~"), word_end.then(|| line.to_string())));
    v.push(("trailing_extra", "quote_token", format!("{line} \u{2019}"), word_end.then(|| line.to_string())));
    v.push(("trailing_extra", "tatweel", format!("{line}\u{0640}"), None));
    if !arabic {
        let spaces: Vec<usize> = line.match_indices(' ').map(|(i, _)| i).collect();
        for &i in &spaces {
            let joined = format!("{}{}", &line[..i], &line[i + 1..]);
            v.push(("dropped_space_en", "one_space", joined, Some(line.to_string())));
        }
    }
    v
}

fn run(cells: &[String]) -> Vec<Vec<model::Flag>> {
    let rows: Vec<[&str; 1]> = cells.iter().map(|c| [c.as_str()]).collect();
    let rr: Vec<&[&str]> = rows.iter().map(|r| &r[..]).collect();
    let mut d = doc(vec![table("t0", Shape::NoTotal, &[("details", Role::Details)], &rr)]);
    for r in &mut d.tables[0].rows {
        for c in &mut r.cells {
            c.reads = vec![Read { reader: "ppocr-v5ar".into(), raw: c.raw.clone(), p_min: 0.95, alts: vec![] }];
        }
    }
    let flags = TextSpans.run(&d);
    (0..cells.len()).map(|i| flags.iter().filter(|f| f.cell.as_deref() == Some(&format!("t0/r{i}/details"))).cloned().collect()).collect()
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (mut file, mut out) = (None, None);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--out" => out = args.next(),
            _ => file = Some(a),
        }
    }
    let file = file.unwrap_or_else(|| "bench/text-probe/lines.txt".into());
    let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{file}: {e}"));
    let lines: Vec<String> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(String::from).collect();
    // Lines as printed: any flag is a false alarm.
    let clean = run(&lines);
    let false_flags: Vec<String> = lines.iter().zip(&clean).filter(|(_, f)| !f.is_empty()).map(|(l, f)| format!("{l} | {}", f[0].reason)).collect();
    let cases: Vec<(&'static str, &'static str, String, Option<String>)> = lines.iter().flat_map(|l| slips(l)).collect();
    let flags = run(&cases.iter().map(|c| c.2.clone()).collect::<Vec<_>>());
    // class -> [variants, flagged, suggestion wanted, suggestion right, suggestion wrong, wrongly suggested where none is safe]
    let mut by: BTreeMap<String, [u64; 6]> = BTreeMap::new();
    let mut misses: Vec<String> = Vec::new();
    for ((class, variant, read, want), f) in cases.iter().zip(&flags) {
        for key in [class.to_string(), format!("{class}/{variant}")] {
            let t = by.entry(key).or_default();
            let sugg = f.iter().find_map(|x| x.suggestion.clone());
            t[0] += 1;
            t[1] += u64::from(!f.is_empty());
            t[2] += u64::from(want.is_some());
            t[3] += u64::from(want.is_some() && sugg == *want);
            t[4] += u64::from(want.is_some() && sugg.is_some() && sugg != *want);
            t[5] += u64::from(want.is_none() && sugg.is_some());
        }
        let wanted_flag = !(*class == "stray_edge" && *variant == "indic_one_last");
        let missed = (wanted_flag && f.is_empty()) || (want.is_some() && f.iter().find_map(|x| x.suggestion.as_deref()) != want.as_deref());
        if missed && misses.len() < 60 {
            misses.push(format!("{class}/{variant} | {read} | {:?}", f.iter().map(|x| (&x.reason, &x.suggestion)).collect::<Vec<_>>()));
        }
    }
    let classes: serde_json::Map<String, J> = by
        .into_iter()
        .map(|(k, v)| {
            (k, json!({"variants": v[0], "flagged": v[1], "suggestion_wanted": v[2], "suggestion_right": v[3], "suggestion_wrong": v[4], "suggested_unsafely": v[5]}))
        })
        .collect();
    let report = json!({
        "source": "checks/text-spans/examples/text_probe.rs on bench/text-probe/lines.txt (synthetic only)",
        "lines": lines.len(),
        "false_flags_on_printed_lines": false_flags.len(),
        "false_flag_examples": false_flags,
        "classes": classes,
        "misses": misses,
    });
    let s = serde_json::to_string_pretty(&report).unwrap_or_default();
    match out {
        Some(p) if p.ends_with("accuracy.json") => panic!("the probe never writes accuracy.json"),
        Some(p) => std::fs::write(&p, s).unwrap_or_else(|e| panic!("{p}: {e}")),
        None => println!("{s}"),
    }
}
