use model::build::{doc, table, total};
use model::*;

fn owner_shape() -> Document {
    let mut t = table(
        "t0",
        Shape::TotalsOnly,
        &[("serial", Role::Serial), ("details", Role::Details), ("amount", Role::Amount)],
        &[&["1", "إيداع", "1,000"], &["2", "سحب", "250.50"], &["3", "رسوم", "49.50"]],
    );
    t.printed_total = Some(total("1,300.00", "amount"));
    let mut d = doc(vec![t]);
    d.pages.push(Page {
        i: 0,
        dpi: 300,
        width: 2480,
        height: 3508,
        words: vec![Word { text: "إيداع".into(), bbox: [10, 20, 30, 40], ..Default::default() }],
        ..Default::default()
    });
    d.blocks.push(Block {
        page: 0,
        kind: BlockKind::Heading,
        text: "كشف".into(),
        bbox: Some([0, 0, 10, 10]),
        align: BlockAlign::Center,
        table: None,
        crop_ref: None,
    });
    d.blocks.push(Block {
        page: 0,
        kind: BlockKind::Table,
        text: String::new(),
        bbox: None,
        align: BlockAlign::Start,
        table: Some("t0".into()),
        crop_ref: None,
    });
    d.fields.push(Field { key: "ref_no".into(), raw: "١٢/٣".into(), ..Default::default() });
    d
}

#[test]
fn schema_round_trip() {
    let d = owner_shape();
    let s = serde_json::to_string_pretty(&d).unwrap();
    assert!(s.contains("\"schema\": \"instaconvert/doc@1\""));
    assert!(s.contains("\"t\": \"money\""));
    let back = Document::from_json(&s).unwrap();
    assert_eq!(back, d);
    assert!(Document::from_json(&s.replace("instaconvert/doc@1", "other@9")).is_err());
}

/// The frozen JSON shape: fields may be added (with defaults) but never renamed or removed.
#[test]
fn schema_snapshot() {
    let v = serde_json::to_value(owner_shape()).unwrap();
    let mut keys: Vec<String> = Vec::new();
    fn walk(prefix: &str, v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            serde_json::Value::Object(m) => {
                for (k, x) in m {
                    let p = format!("{prefix}.{k}");
                    out.push(p.clone());
                    walk(&p, x, out);
                }
            }
            serde_json::Value::Array(a) => {
                for x in a {
                    walk(&format!("{prefix}[]"), x, out);
                }
            }
            _ => {}
        }
    }
    walk("", &v, &mut keys);
    keys.sort();
    keys.dedup();
    let got = keys.join("\n");
    let snap = include_str!("schema-v1.keys");
    for want in snap.lines().filter(|l| !l.is_empty()) {
        assert!(keys.iter().any(|k| k == want), "contract key removed or renamed: {want}\n--- current keys:\n{got}");
    }
}

#[test]
fn consistent_needs_total_zero_diff_and_no_open_flags() {
    let mut d = owner_shape();
    assert_eq!(d.summary.state, State::Consistent);
    assert_eq!(d.summary.diff.as_deref(), Some("0.00"));
    d.flags.push(Flag::new("x", "y"));
    d.flags[0].id = "f0".into();
    recompute_summary(&mut d);
    assert_eq!(d.summary.state, State::Open);
    apply_decision(&mut d, "f0", Decision::Keep).unwrap();
    assert_eq!(d.summary.state, State::Consistent);
}

#[test]
fn unparsed_amount_is_never_zero_diff() {
    let mut d = owner_shape();
    let c = d.cell_mut(&CellRef::new("t0", "r1", "amount")).unwrap();
    c.value = None;
    c.raw = "25O.50".into();
    recompute_summary(&mut d);
    assert_eq!(d.summary.state, State::NoTotal);
    assert_eq!(d.summary.diff, None);
}

/// Two readings for every filled cell.
fn read_twice(d: &mut Document) {
    let read = |reader: &str, raw: &str| Read { reader: reader.into(), raw: raw.into(), p_min: 1.0, alts: vec![] };
    for t in &mut d.tables {
        for r in &mut t.rows {
            for c in r.cells.iter_mut().filter(|c| !c.raw.is_empty()) {
                c.reads = vec![read("a", &c.raw), read("b", &c.raw)];
            }
        }
    }
    recompute_summary(d);
}

#[test]
fn the_grey_bar_says_read_twice_only_when_the_reads_show_it() {
    let rows: &[&[&str]] = &[&["25,000"], &["31,000"]];
    let mut d = doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Amount)], rows)]);
    assert_eq!(d.summary.state, State::NoTotal);
    assert_eq!(d.summary.match_bar, "mb_no_total_unchecked", "no reads recorded: nothing to claim");
    read_twice(&mut d);
    assert_eq!(d.summary.match_bar, "mb_no_total");
    // One cell with a single reading, as a text layer gives.
    let r1 = CellRef::new("t0", "r1", "a");
    d.cell_mut(&r1).unwrap().reads.truncate(1);
    recompute_summary(&mut d);
    assert_eq!(d.summary.match_bar, "mb_no_total_unchecked");
    // A reader saw ink there and returned nothing.
    let c = d.cell_mut(&r1).unwrap();
    c.raw = String::new();
    c.reads = vec![Read { reader: "a".into(), raw: String::new(), p_min: 0.0, alts: vec![] }];
    recompute_summary(&mut d);
    assert_eq!(d.summary.match_bar, "mb_no_total_unchecked");
    // Nothing there at all: not an amount.
    d.cell_mut(&r1).unwrap().reads.clear();
    recompute_summary(&mut d);
    assert_eq!(d.summary.match_bar, "mb_no_total");
    // No amounts in the document: nothing to say about them.
    let mut d = doc(vec![table("t0", Shape::NoTotal, &[("d", Role::Details)], &[&["x"]])]);
    read_twice(&mut d);
    assert_eq!(d.summary.match_bar, "mb_no_total_unchecked");
}

#[test]
fn the_grey_bar_names_a_target_it_could_not_compare() {
    // A printed total, and one amount that is not a number.
    let mut d = owner_shape();
    read_twice(&mut d);
    let c = d.cell_mut(&CellRef::new("t0", "r1", "amount")).unwrap();
    c.value = None;
    c.raw = "25O.50".into();
    recompute_summary(&mut d);
    assert_eq!(d.summary.state, State::NoTotal);
    assert_eq!(d.summary.match_bar, "mb_total_unchecked");
    assert_eq!(d.summary.diff, None);
    // A running balance the same way.
    let mut d = doc(vec![table("t0", Shape::Balance, &[("amt", Role::Amount), ("bal", Role::Balance)], &[&["100", "x"]])]);
    read_twice(&mut d);
    assert_eq!(d.summary.state, State::NoTotal);
    assert_eq!(d.summary.match_bar, "mb_total_unchecked");
    // The totals shape with no printed total found: no target to name.
    let mut d = doc(vec![table("t0", Shape::TotalsOnly, &[("amount", Role::Amount)], &[&["1,000"]])]);
    read_twice(&mut d);
    assert_eq!(d.summary.state, State::NoTotal);
    assert_eq!(d.summary.match_bar, "mb_no_total");
}

#[test]
fn every_grey_bar_has_both_languages() {
    for key in ["mb_no_total", "mb_no_total_unchecked", "mb_total_unchecked"] {
        let args = Default::default();
        let (ar, en) = (reason_text(key, &args, Lang::Ar), reason_text(key, &args, Lang::En));
        assert!(ar != key && en != key && ar != en, "{key}: {ar} / {en}");
    }
}

#[test]
fn mismatch_and_fix_keeps_original() {
    let mut d = owner_shape();
    let r = CellRef::new("t0", "r1", "amount");
    d.cell_mut(&r).unwrap().value = Some(Value::Money { minor: "28050".into(), scale: 2 });
    d.cell_mut(&r).unwrap().raw = "280.50".into();
    recompute_summary(&mut d);
    assert_eq!(d.summary.state, State::Mismatch);
    assert_eq!(d.summary.diff.as_deref(), Some("30.00"));
    let mut f = Flag::new("totals", "x").at(&r).suggest("250.50").arg("suggestion_minor", "25050").arg("suggestion_scale", "2");
    f.id = "f1".into();
    d.flags.push(f);
    apply_decision(&mut d, "f1", Decision::Accept).unwrap();
    let c = d.cell(&r).unwrap();
    assert_eq!(c.raw, "280.50", "raw is never overwritten");
    assert_eq!(c.fix.as_ref().unwrap().original, "280.50");
    assert_eq!(d.summary.state, State::Consistent);
    apply_decision(&mut d, "f1", Decision::Reopen).unwrap();
    assert!(d.cell(&r).unwrap().fix.is_none());
    assert_eq!(d.summary.state, State::Mismatch);
}

#[test]
fn balance_shape() {
    let mut t = table(
        "t0",
        Shape::Balance,
        &[("debit", Role::Debit), ("credit", Role::Credit), ("balance", Role::Balance)],
        &[&["", "1000", "1000"], &["200", "", "800"], &["", "50", "850"]],
    );
    t.opening_balance = Some(total("0", "balance"));
    let d = doc(vec![t]);
    assert_eq!(d.summary.state, State::Consistent);
    assert_eq!(d.summary.match_bar, "mb_consistent_balance");
}

#[test]
fn empty_is_hard_fail() {
    let d = doc(vec![table("t0", Shape::TotalsOnly, &[("amount", Role::Amount)], &[])]);
    assert_eq!(d.summary.state, State::Empty);
}

#[test]
fn old_documents_still_parse() {
    // A doc@1 document written before blocks/fields/words/privacy existed.
    let mut v = serde_json::to_value(owner_shape()).unwrap();
    for k in ["blocks", "fields", "privacy"] {
        v.as_object_mut().unwrap().remove(k);
    }
    v["pages"][0].as_object_mut().unwrap().remove("words");
    v["tables"][0].as_object_mut().unwrap().remove("words");
    let d = Document::from_json(&v.to_string()).unwrap();
    assert!(d.blocks.is_empty() && d.fields.is_empty() && d.pages[0].words.is_empty());
    assert_eq!(d.privacy, Privacy::Local);
}

#[test]
fn new_roles_are_snake_case() {
    assert_eq!(serde_json::to_string(&Role::UnitPrice).unwrap(), "\"unit_price\"");
    assert!(Role::Tax.is_money() && !Role::Quantity.is_money());
}

#[test]
fn ids_are_frozen() {
    assert_eq!(ids::EXE, "instaconvert.exe");
    assert_eq!(ids::DATA_DIR, "InstaConvert");
    assert_eq!(SCHEMA, "instaconvert/doc@1");
    assert_eq!(ids::APPCONTAINER, "FastKiwi.InstaConvert.Worker");
    assert_eq!(ids::WORKER_EXE, "instaconvert-worker.exe");
    assert_eq!(ids::SHELL_CLSID, "{44161E1D-BD2A-4125-92BC-4C063ADC9DDB}");
    assert_eq!(ids::STARTUP_TASK, "InstaConvertStartup");
}

#[test]
fn field_and_word_fixes_keep_originals() {
    let mut d = owner_shape();
    let mut f = Flag::new("fields", "x").suggest("1,300").arg("suggestion_minor", "1300").arg("suggestion_scale", "0");
    f.id = "f9".into();
    f.cell = Some("field/ref_no".into());
    d.flags.push(f);
    apply_decision(&mut d, "f9", Decision::Accept).unwrap();
    let fld = &d.fields[0];
    assert_eq!(fld.raw, "١٢/٣");
    assert_eq!(fld.fix.as_ref().unwrap().original, "١٢/٣");
    let mut w = Flag::new("words", "y");
    w.id = "f10".into();
    w.cell = Some("word/0/0".into());
    d.flags.push(w);
    apply_decision(&mut d, "f10", Decision::Edit { raw: "ايداع".into(), value: Value::Text { s: "ايداع".into() } }).unwrap();
    assert_eq!(d.pages[0].words[0].fix.as_ref().unwrap().original, "إيداع");
    apply_decision(&mut d, "f10", Decision::Reopen).unwrap();
    assert!(d.pages[0].words[0].fix.is_none());
    assert_eq!(Target::parse("word/0/0"), Some(Target::Word(0, 0)));
    assert_eq!(Target::parse("t0/r1/amount"), Some(Target::Cell(CellRef::new("t0", "r1", "amount"))));
}

#[test]
fn user_edit_on_an_unflagged_cell() {
    let mut d = owner_shape();
    let id = user_edit(&mut d, "t0/r0/details", "إيداع نقدي".into(), Value::Text { s: "إيداع نقدي".into() }).unwrap();
    let c = d.cell(&CellRef::new("t0", "r0", "details")).unwrap();
    assert_eq!(c.raw, "إيداع");
    assert_eq!(c.fix.as_ref().unwrap().by, FixBy::User);
    assert_eq!(d.flags.iter().find(|f| f.id == id).unwrap().status, FlagStatus::Edited);
    // Same target again reuses the flag.
    assert_eq!(user_edit(&mut d, "t0/r0/details", "x".into(), Value::Text { s: "x".into() }).unwrap(), id);
    assert!(user_edit(&mut d, "t0/r99/details", "x".into(), Value::Text { s: "x".into() }).is_err());
    // Undo restores the original and removes the user flag: nothing is left open.
    let before = d.flags.len();
    apply_decision(&mut d, &id, Decision::Reopen).unwrap();
    assert!(d.cell(&CellRef::new("t0", "r0", "details")).unwrap().fix.is_none());
    assert_eq!(d.flags.len(), before - 1);
    assert!(d.flags.iter().all(|f| f.id != id));
    assert_eq!(d.summary.state, State::Consistent);
}

#[test]
fn letters_are_documents_not_failures() {
    let mut d = owner_shape();
    d.tables.clear();
    recompute_summary(&mut d);
    assert_eq!(d.summary.state, State::Document);
    assert_eq!(d.summary.match_bar, "mb_document");
    d.blocks.clear();
    d.fields.clear();
    recompute_summary(&mut d);
    assert_eq!(d.summary.state, State::Empty);
}

#[test]
fn info_notes_never_block_green() {
    let mut d = owner_shape();
    let mut f = Flag::new("numbers", "num_sep_assumed").info();
    f.id = "f0".into();
    d.flags.push(f);
    recompute_summary(&mut d);
    assert_eq!(d.summary.state, State::Consistent);
    assert_eq!(d.summary.open, 0);
    assert_eq!(serde_json::to_value(Severity::Info).unwrap(), "info");
}
