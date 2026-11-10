//! InstaWords golden cases (vendored copy of `tests/golden/cases.json`, see `tests/SOURCE`):
//! the Rust port must give the same words, byte for byte. Cases whose options the port does
//! not support are skipped explicitly by option name (counted and printed), never silently.

use sha2::{Digest, Sha256};
use tafqit::{Hundreds, Lang, Opts, tafqit};

const GOLDEN: &str = include_str!("golden.json");
const SOURCE: &str = include_str!("SOURCE");

/// Cases the Rust port gets differently, kept visible: (id, reason). Expected text is never edited.
const KNOWN_DIFFERENCES: &[(&str, &str)] = &[];

/// Option values the port does not support: (option, value).
const UNSUPPORTED: &[(&str, &str)] = &[("language", "fr")];

#[test]
fn golden_file_matches_source_sha256() {
    let want = SOURCE.lines().find_map(|l| l.strip_prefix("sha256: ")).expect("sha256 line in SOURCE").trim();
    let got: String = Sha256::digest(GOLDEN.as_bytes()).iter().map(|b| format!("{b:02x}")).collect();
    assert_eq!(got, want, "golden.json was edited locally; re-copy it from InstaWords and update SOURCE");
}

#[test]
fn instawords_golden_cases() {
    let g: serde_json::Value = serde_json::from_str(GOLDEN).unwrap();
    let cases = g["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 107, "case count changed; update SOURCE and this number together");
    let (mut run, mut known) = (0, 0);
    let mut skipped: Vec<(String, usize)> = Vec::new();
    let mut failed = Vec::new();
    for c in cases {
        let o = &c["options"];
        if let Some((name, val)) = UNSUPPORTED.iter().find(|(n, v)| o[*n] == *v) {
            let key = format!("{name}={val}");
            match skipped.iter_mut().find(|(k, _)| *k == key) {
                Some(e) => e.1 += 1,
                None => skipped.push((key, 1)),
            }
            continue;
        }
        let opts = Opts {
            lang: if o["language"] == "en" { Lang::En } else { Lang::Ar },
            hundreds: if o["hundredsForm"] == "مئة" { Hundreds::Mia } else { Hundreds::Maa },
            prefix: o["prefix"].as_str().unwrap_or("").into(),
            suffix: o["suffix"].as_str().unwrap_or("").into(),
        };
        let id = c["id"].as_str().unwrap();
        let got = tafqit(c["input"].as_str().unwrap(), c["unit"].as_str().unwrap(), &opts);
        let ok = match c["expected"].as_str() {
            Some(want) => got.as_deref() == Ok(want),
            None => got.is_err(),
        };
        if let Some((_, why)) = KNOWN_DIFFERENCES.iter().find(|(k, _)| *k == id) {
            known += 1;
            println!("known difference {id}: {why}");
            continue;
        }
        run += 1;
        if !ok {
            failed.push(format!("{id}: {got:?} != {}", c["expected"]));
        }
    }
    let nskip: usize = skipped.iter().map(|s| s.1).sum();
    println!("golden: {} total, {run} run, {nskip} skipped {skipped:?}, {known} known differences, {} failed", cases.len(), failed.len());
    assert_eq!(run + nskip + known, cases.len());
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}
