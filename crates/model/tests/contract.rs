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

fn statement(rows: &[&[&str]]) -> Table {
    table("t0", Shape::Balance, &[("debit", Role::Debit), ("credit", Role::Credit), ("balance", Role::Balance)], rows)
}

/// A statement printed newest first is reconciled from the bottom up: closing balance on the
/// first row, opening before the last.
#[test]
fn newest_first_statement() {
    let mut t = statement(&[&["", "50", "850"], &["200", "", "800"], &["", "1000", "1000"]]);
    assert!(newest_first(&t));
    t.opening_balance = Some(total("0", "balance"));
    let d = doc(vec![t.clone()]);
    assert_eq!((d.summary.state, d.summary.diff.as_deref()), (State::Consistent, Some("0")));
    // With no printed opening balance either.
    t.opening_balance = None;
    assert_eq!(table_diff(&t).map(|m| m.to_string()).as_deref(), Some("0"));
    // A wrong closing balance (now on the first row) is still a mismatch.
    t.rows[0].cells[2] = build::cell("balance", Role::Balance, "860");
    assert_eq!(table_diff(&t).map(|m| m.to_string()).as_deref(), Some("10"));
    // Oldest first stays oldest first.
    assert!(!newest_first(&statement(&[&["", "1000", "1000"], &["200", "", "800"], &["", "50", "850"]])));
}

/// When no row tells the order, the dates do.
#[test]
fn dates_decide_the_order_when_rows_cannot() {
    let mut t = table(
        "t0",
        Shape::Balance,
        &[("date", Role::Date), ("credit", Role::Credit), ("balance", Role::Balance)],
        &[&["2026-03-02", "10", "500"], &["2026-03-01", "20", "100"]],
    );
    let date = |iso: &str| Some(Value::Date { iso: iso.into(), cal: Calendar::Gregorian });
    t.rows[0].cells[0].value = date("2026-03-02");
    t.rows[1].cells[0].value = date("2026-03-01");
    assert!(newest_first(&t));
    t.rows[1].cells[0].value = date("2026-03-02");
    assert!(!newest_first(&t), "the same day twice says nothing");
}

/// The total row prints a total for each side: each is reconciled on its own, so a wrong
/// credit total is a mismatch even when the debit total (the printed total) agrees.
#[test]
fn debit_and_credit_totals_are_reconciled_separately() {
    let ledger = |credit_total: &str| {
        let mut t = table(
            "t0",
            Shape::TotalsOnly,
            &[("details", Role::Details), ("debit", Role::Debit), ("credit", Role::Credit)],
            &[&["a", "200", ""], &["b", "", "1,000"], &["c", "300", "50"], &["المجموع", "500", credit_total]],
        );
        t.rows[3].kind = RowKind::Subtotal;
        t.printed_total = Some(total("500", "debit"));
        t
    };
    let ok = doc(vec![ledger("1,050")]);
    assert_eq!((ok.summary.state, ok.summary.diff.as_deref()), (State::Consistent, Some("0")));
    let bad = doc(vec![ledger("1,150")]);
    assert_eq!((bad.summary.state, bad.summary.diff.as_deref()), (State::Mismatch, Some("-100")));
    assert_eq!(printed_total_diff(&bad.tables[0]).map(|m| m.to_string()).as_deref(), Some("0"), "the debit total agrees");
    assert_eq!(side_total_diffs(&bad.tables[0]), vec![("credit".to_string(), Some(Money::new(-100, 0)))]);
    // An unreadable side total is never "0".
    assert_eq!(doc(vec![ledger("1,O50")]).summary.diff, None);

    // A statement: the running balance agrees, the printed debit and credit totals are checked too.
    let mut t = statement(&[&["", "1000", "1000"], &["200", "", "800"], &["", "50", "850"], &["200", "1,050", ""]]);
    t.rows[3].kind = RowKind::Subtotal;
    t.opening_balance = Some(total("0", "balance"));
    t.printed_total = Some(total("200", "debit"));
    assert_eq!(doc(vec![t.clone()]).summary.state, State::Consistent);
    t.rows[3].cells[0] = build::cell("debit", Role::Debit, "250");
    t.printed_total = Some(total("250", "debit"));
    let d = doc(vec![t]);
    assert_eq!((d.summary.state, d.summary.diff.as_deref()), (State::Mismatch, Some("-50")));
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
