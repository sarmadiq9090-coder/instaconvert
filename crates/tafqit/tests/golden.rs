//! InstaWords (tafket) golden cases G01-G107, Arabic and English: the Rust port must give the
//! same words, byte for byte. A case in a language or unit this crate does not have carries a
//! `skip` reason in golden.json and is listed by id (`cargo test -p tafqit -- --nocapture`).
//! Every case, skipped or not, must normalise to its `cleaned` number.

use serde_json::Value;
use tafqit::{Hundreds, Lang, Opts, Unit, tafqit};

/// Cases converted here and cases skipped with a reason; together all 107.
const RUN: usize = 72;
const SKIPPED: usize = 35;

/// The case's language, or `None` when this crate does not implement it.
fn lang(o: &Value) -> Option<Lang> {
    match o["language"].as_str() {
        None | Some("ar") => Some(Lang::Ar),
        Some("en") => Some(Lang::En),
        Some(_) => None,
    }
}

#[test]
fn tafket_golden_cases() {
    let g: Value = serde_json::from_str(include_str!("golden.json")).unwrap();
    let defaults = &g["defaults"];
    let cases = g["cases"].as_array().unwrap();
    let ids: Vec<&str> = cases.iter().map(|c| c["id"].as_str().unwrap()).collect();
    let all: Vec<String> = (1..=RUN + SKIPPED).map(|i| format!("G{i:02}")).collect();
    assert_eq!(ids, all, "golden.json must hold every InstaWords case, G01-G107, in order");

    let (mut failed, mut skipped, mut run) = (Vec::new(), Vec::new(), 0);
    for c in cases {
        let id = c["id"].as_str().unwrap();
        let input = c["input"].as_str().unwrap();
        let cleaned = numparse::normalize_number(input).map(|n| n.cleaned());
        if cleaned.as_deref().ok() != c["cleaned"].as_str() {
            failed.push(format!("{id}: cleaned {cleaned:?} != {}", c["cleaned"]));
        }
        let o = &c["options"];
        let unit = c["unit"].as_str().unwrap();
        let supported = lang(o).is_some() && Unit::find(unit).is_some();
        match (c["skip"].as_str(), supported) {
            (Some(reason), false) if !reason.trim().is_empty() => {
                skipped.push(format!("{id}: {reason}"));
                continue;
            }
            (Some(_), false) => {
                failed.push(format!("{id}: a skip needs its reason"));
                continue;
            }
            (Some(_), true) => {
                failed.push(format!("{id}: language and unit exist now; remove its skip"));
                continue;
            }
            (None, false) => {
                failed.push(format!("{id}: language or unit not supported here; run it or add a skip reason"));
                continue;
            }
            (None, true) => {}
        }
        let opt = |k: &str| o[k].as_str().or(defaults[k].as_str()).unwrap_or("").to_string();
        let opts = Opts {
            lang: lang(o).unwrap_or_default(),
            hundreds: if opt("hundredsForm") == "مئة" { Hundreds::Mia } else { Hundreds::Maa },
            prefix: opt("prefix"),
            suffix: opt("suffix"),
        };
        let got = tafqit(input, unit, &opts);
        run += 1;
        match c["expected"].as_str() {
            Some(want) if got.as_deref() == Ok(want) => {}
            Some(want) => failed.push(format!("{id}: {got:?} != {want}")),
            None if got.is_ok() => failed.push(format!("{id}: should fail, got {got:?}")),
            None => {}
        }
    }
    eprintln!("tafket golden: {} cases, {run} run, {} skipped:\n  {}", cases.len(), skipped.len(), skipped.join("\n  "));
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    assert_eq!((run, skipped.len()), (RUN, SKIPPED), "update RUN/SKIPPED when a case starts or stops running");
}
