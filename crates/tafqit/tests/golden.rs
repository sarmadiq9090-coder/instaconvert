//! InstaWords (tafket) golden cases, Arabic and English: the Rust port must give the
//! same words, byte for byte.

use tafqit::{Hundreds, Lang, Opts, tafqit};

#[test]
fn tafket_golden_cases() {
    let g: serde_json::Value = serde_json::from_str(include_str!("golden.json")).unwrap();
    let cases = g["cases"].as_array().unwrap();
    assert!(cases.len() >= 60, "{}", cases.len());
    let mut failed = Vec::new();
    for c in cases {
        let o = &c["options"];
        let opts = Opts {
            lang: if o["language"] == "en" { Lang::En } else { Lang::Ar },
            hundreds: if o["hundredsForm"] == "مئة" { Hundreds::Mia } else { Hundreds::Maa },
            prefix: o["prefix"].as_str().unwrap_or("").into(),
            suffix: o["suffix"].as_str().unwrap_or("").into(),
        };
        let got = tafqit(c["input"].as_str().unwrap(), c["unit"].as_str().unwrap(), &opts);
        match c["expected"].as_str() {
            Some(want) if got.as_deref() == Ok(want) => {}
            Some(want) => failed.push(format!("{}: {:?} != {want}", c["id"], got)),
            None => assert!(got.is_err(), "{} should fail", c["id"]),
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}
