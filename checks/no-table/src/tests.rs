//! Synthetic pages only (no real document text or figures).

use super::*;
use model::build::{doc, table};
use model::{Block, BlockAlign, FlagStatus, Page, Role, Severity, Shape, State, Word};

fn block(page: u32, text: &str, y: u32) -> Block {
    let bbox = [100, y, 1000, 40];
    Block {
        page,
        kind: BlockKind::Paragraph,
        text: text.into(),
        bbox: Some(bbox),
        align: BlockAlign::Start,
        table: None,
        crop_ref: Some(CropRef { page, bbox, sha256: None }),
    }
}

/// A statement whose grid was not found: every printed line a block of its own, one word per
/// piece of text, as the text path leaves it.
fn torn(lines: &[&str]) -> Document {
    let mut d = doc(vec![]);
    let mut words = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        let y = 100 + 50 * i as u32;
        d.blocks.push(block(0, l, y));
        for (k, w) in l.split_whitespace().enumerate() {
            words.push(Word { text: w.into(), bbox: [120 + 200 * k as u32, y + 5, 150, 30], fix: None });
        }
    }
    d.pages = vec![Page { i: 0, dpi: 300, width: 2480, height: 3508, words, ..Default::default() }];
    d
}

fn reasons(d: &Document) -> Vec<String> {
    NoTable.run(d).into_iter().map(|f| f.reason).collect()
}

const STATEMENT: &[&str] = &["كشف حساب", "1,000,000", "12/01/2025 عمولة 218,000", "782,000", "15/01/2025", "375,000", "407,000", "الرصيد"];

#[test]
fn a_statement_that_lost_its_grid_is_a_page_error_and_every_number_is_flagged() {
    let d = torn(STATEMENT);
    let f = NoTable.run(&d);
    let page: Vec<&Flag> = f.iter().filter(|x| x.reason == TABLE_NOT_DETECTED).collect();
    assert_eq!(page.len(), 1, "{f:#?}");
    assert_eq!(
        (page[0].severity.clone(), page[0].cell.as_deref(), page[0].args["page"].as_str(), page[0].args["n"].as_str()),
        (Severity::Error, None, "1", "6")
    );
    // Every word with a digit, and only those, with the word's own crop.
    let words: Vec<(&str, &str)> = f.iter().filter(|x| x.reason == NUMBER_UNCHECKED).map(|x| (x.args["raw"].as_str(), x.cell.as_deref().unwrap())).collect();
    assert_eq!(
        words,
        vec![
            ("1,000,000", "word/0/2"),
            ("12/01/2025", "word/0/3"),
            ("218,000", "word/0/5"),
            ("782,000", "word/0/6"),
            ("15/01/2025", "word/0/7"),
            ("375,000", "word/0/8"),
            ("407,000", "word/0/9"),
        ]
    );
    for x in f.iter().filter(|x| x.reason == NUMBER_UNCHECKED) {
        assert_eq!(x.severity, Severity::Warn);
        let model::Target::Word(p, i) = x.target().unwrap() else { panic!("{x:?}") };
        assert_eq!(x.crop_ref.as_ref().map(|c| (c.page, c.bbox)), Some((p, d.pages[0].words[i].bbox)));
    }
}

#[test]
fn indic_digits_count_the_same() {
    let d = torn(&["١٬٠٠٠٬٠٠٠", "٢١٨٬٠٠٠", "٧٨٢٬٠٠٠", "١٢/٠١/٢٠٢٥"]);
    assert_eq!(reasons(&d).iter().filter(|r| *r == TABLE_NOT_DETECTED).count(), 1);
    assert_eq!(reasons(&d).iter().filter(|r| *r == NUMBER_UNCHECKED).count(), 4);
}

#[test]
fn a_letter_keeps_its_few_numbers() {
    let d = torn(&[
        "العدد: ٤٥/ت/٢٠٢٦",
        "التاريخ: 2026/11/04",
        "نود اعلامكم بان اللجنة انهت اعمالها",
        "وتم صرف مبلغ 1,500,000 دينار",
        "2026/11/04",
        "مع التقدير",
        "الصفحة 1",
    ]);
    assert!(reasons(&d).is_empty(), "{:?}", reasons(&d));
}

#[test]
fn a_box_of_figures_beside_a_usable_table_is_not_a_torn_table() {
    let mut d = torn(&["1001-2002-3003", "01/01/2025", "31/01/2025", "1,000,000", "975,000"]);
    d.tables = vec![table("t0", Shape::NoTotal, &[("d", Role::Details), ("a", Role::Amount)], &[&["بند", "25,000"], &["بند", "50,000"]])];
    let bbox = [100, 2000, 1000, 400];
    d.blocks.push(Block {
        page: 0,
        kind: BlockKind::Table,
        text: String::new(),
        bbox: Some(bbox),
        align: BlockAlign::Start,
        table: Some("t0".into()),
        crop_ref: None,
    });
    assert!(reasons(&d).is_empty(), "{:?}", reasons(&d));
    // A big piece of the table torn off it is.
    let more: Vec<String> = (0..8).map(|i| format!("{},000", 100 + i)).collect();
    let mut lines: Vec<&str> = more.iter().map(String::as_str).collect();
    lines.push("بند");
    let mut d2 = torn(&lines);
    d2.tables = d.tables.clone();
    d2.blocks.push(d.blocks.last().unwrap().clone());
    // Words inside the table's box belong to its cells, which the table checks read.
    d2.pages[0].words.push(Word { text: "25,000".into(), bbox: [300, 2100, 100, 30], fix: None });
    let f = NoTable.run(&d2);
    assert_eq!(f.iter().filter(|x| x.reason == TABLE_NOT_DETECTED).count(), 1);
    assert_eq!(f.iter().filter(|x| x.reason == NUMBER_UNCHECKED).count(), 8, "{f:#?}");
}

#[test]
fn amounts_in_a_table_that_cannot_check_them_are_loose_figures() {
    // Amounts read into a details column: no money column to add them up.
    let mut d = torn(&["218,000", "782,000"]);
    d.tables = vec![table("t0", Shape::NoTotal, &[("d", Role::Details)], &[&["٨٦٠،٠٠٠"], &["٦٨١،٠٠٠"], &["بند"]])];
    d.blocks.push(Block {
        page: 0,
        kind: BlockKind::Table,
        text: String::new(),
        bbox: Some([100, 2000, 1000, 400]),
        align: BlockAlign::Start,
        table: Some("t0".into()),
        crop_ref: None,
    });
    // Two loose lines and two rows with an amount: four lines of figures.
    let f = NoTable.run(&d);
    let page: Vec<_> = f.iter().filter(|x| x.reason == TABLE_NOT_DETECTED).collect();
    assert_eq!((page.len(), page[0].args["n"].as_str()), (1, "4"), "{f:#?}");
    assert_eq!(f.iter().filter(|x| x.reason == NUMBER_UNCHECKED).count(), 2);
    let cells: Vec<_> = f.iter().filter(|x| x.reason == CELL_UNCHECKED).map(|x| x.cell.as_deref().unwrap()).collect();
    assert_eq!(cells, vec!["t0/r0/d", "t0/r1/d"]);
}

#[test]
fn a_schedule_of_dates_is_no_statement() {
    let rows: Vec<String> = (1..=11).map(|i| format!("{i:02}/03/2025")).collect();
    let rr: Vec<[&str; 2]> = rows.iter().map(|r| [r.as_str(), "اجتماع"]).collect();
    let rr: Vec<&[&str]> = rr.iter().map(|r| &r[..]).collect();
    let mut d = torn(&["جدول الاجتماعات"]);
    d.tables = vec![table("t0", Shape::NoTotal, &[("d", Role::Date), ("x", Role::Details)], &rr)];
    d.blocks.push(Block {
        page: 0,
        kind: BlockKind::Table,
        text: String::new(),
        bbox: Some([100, 2000, 1000, 400]),
        align: BlockAlign::Start,
        table: Some("t0".into()),
        crop_ref: None,
    });
    assert!(reasons(&d).is_empty(), "{:?}", reasons(&d));
    assert!(amount_like("1,000") && amount_like("٨٦٠،٠٠٠") && amount_like("12.50"));
    assert!(!amount_like("01/03/2025") && !amount_like("3.5") && !amount_like("2025") && !amount_like("0770-123-4567"));
}

#[test]
fn a_word_the_user_fixed_is_theirs() {
    let mut d = torn(STATEMENT);
    model::user_edit(&mut d, "word/0/2", "1,000,000".into(), model::Value::Text { s: "1,000,000".into() }).unwrap();
    assert!(NoTable.run(&d).iter().all(|f| f.cell.as_deref() != Some("word/0/2")));
}

#[test]
fn such_a_document_is_never_consistent_even_once_decided() {
    let mut t = table("t0", Shape::TotalsOnly, &[("a", Role::Amount)], &[&["10"], &["20"]]);
    for r in &mut t.rows {
        r.cells[0].value = Some(model::Value::Money { minor: r.cells[0].raw.clone(), scale: 0 });
    }
    t.printed_total = Some(model::PrintedTotal { raw: "30".into(), minor: Some("30".into()), scale: 0, col: Some("a".into()), crop_ref: None });
    let mut d = doc(vec![t]);
    assert_eq!(d.summary.state, State::Consistent, "the table alone reconciles");
    let mut f = Flag::new("no-table", TABLE_NOT_DETECTED).arg("page", 2).arg("n", 9);
    d.flags.push(f.clone());
    model::recompute_summary(&mut d);
    assert_eq!(d.summary.state, State::Open);
    f.status = FlagStatus::Kept;
    d.flags = vec![f];
    model::recompute_summary(&mut d);
    assert_ne!(d.summary.state, State::Consistent);
}

#[test]
fn reason_texts_exist_in_both_languages() {
    let args = [("page".to_string(), "2".to_string()), ("n".to_string(), "9".to_string()), ("raw".to_string(), "83,000".to_string())].into();
    for r in REASONS {
        for l in [model::Lang::Ar, model::Lang::En] {
            let t = model::reason_text(r.key, &args, l);
            assert!(!t.contains('{') && t != r.key, "{t}");
        }
    }
}
