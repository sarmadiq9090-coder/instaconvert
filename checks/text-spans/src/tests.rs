//! Synthetic lines only (no real document text).

use super::*;
use model::build::{doc, table};
use model::{Page, Read, Shape, Word};

/// A one-column details table whose cells were read by OCR.
fn ocr_doc(cells: &[&str]) -> Document {
    let rows: Vec<[&str; 1]> = cells.iter().map(|c| [*c]).collect();
    let rr: Vec<&[&str]> = rows.iter().map(|r| &r[..]).collect();
    let mut d = doc(vec![table("t0", Shape::NoTotal, &[("details", Role::Details)], &rr)]);
    for r in &mut d.tables[0].rows {
        for c in &mut r.cells {
            c.reads = vec![Read { reader: "ppocr-v5ar".into(), raw: c.raw.clone(), p_min: 0.95, alts: vec![] }];
        }
    }
    d
}

fn reasons(d: &Document) -> Vec<(String, Option<String>)> {
    TextSpans.run(d).into_iter().map(|f| (f.reason, f.suggestion)).collect()
}

#[test]
fn a_lone_alef_or_bar_at_an_edge_is_a_stray_mark() {
    // RTL: the stray «ا» typed last (drawn leftmost), and a bar typed first.
    let d = ocr_doc(&["تسديد فاتورة الهاتف ا", "| أجور نقل بضاعة", "Office stationery l", "مشتريات قرطاسية|"]);
    assert_eq!(
        reasons(&d),
        vec![
            ("tsp_stray".into(), Some("تسديد فاتورة الهاتف".into())),
            ("tsp_stray".into(), Some("أجور نقل بضاعة".into())),
            ("tsp_stray".into(), Some("Office stationery".into())),
            ("tsp_stray".into(), Some("مشتريات قرطاسية".into())),
        ]
    );
    let f = &TextSpans.run(&d)[0];
    assert_eq!(f.args["suggestion_text"], "تسديد فاتورة الهاتف");
    assert_eq!(f.cell.as_deref(), Some("t0/r0/details"));
    assert_eq!(f.severity, model::Severity::Warn);
}

#[test]
fn a_digit_one_or_an_english_i_is_left_to_the_pixels() {
    // «١» and "I" are printed alone too: only the pipeline's re-read may say they are strays.
    assert!(reasons(&ocr_doc(&["الفقرة ١", "Item 1", "I confirm the payment"])).is_empty());
    let t = edge_trim("الفقرة ١").unwrap();
    assert_eq!((t.class, t.end, t.removed.as_str(), t.rest.as_str(), t.sure), (Class::Stray, End::End, "١", "الفقرة", false));
    let t = edge_trim("I confirm the payment").unwrap();
    assert_eq!((t.end, t.rest.as_str()), (End::Start, "confirm the payment"));
    // In Arabic text a lone Latin "I" is a stroke, not a word.
    assert_eq!(reasons(&ocr_doc(&["قسط تأمين صحي I"])), vec![("tsp_stray".into(), Some("قسط تأمين صحي".into()))]);
}

#[test]
fn an_alef_cut_off_its_word_is_flagged_without_a_suggestion() {
    // "شهرا" read as "شهر ا", "المبلغ" read as "ا لمبلغ": removing the «ا» would be wrong.
    assert_eq!(
        reasons(&ocr_doc(&["مدة العقد شهر ا", "ا لمبلغ الكلي", "بتاريخ ١٢/٠٣/٢٠٢٥ ا"])),
        vec![("tsp_stray".into(), None), ("tsp_stray".into(), None), ("tsp_stray".into(), None)],
        "a word cut in two, or a digit one beside its number"
    );
}

#[test]
fn correct_spans_get_no_flag() {
    let ok = [
        "تسديد فاتورة كهرباء",
        "اشتراك إنترنت",
        "إيداع من الفرع الرئيسي",
        "Electricity bill payment",
        "Transfer from head office",
        "رقم ١٢٣",
        "A4 copy paper",
        "ا",
        "|",
        "",
    ];
    assert!(reasons(&ocr_doc(&ok)).is_empty(), "{:?}", reasons(&ocr_doc(&ok)));
}

#[test]
fn text_layers_hand_edits_and_pipeline_flags_are_left_alone() {
    let mut d = ocr_doc(&["تسديد فاتورة ا", "أجور نقل ا", "صيانة مولدة ا"]);
    d.tables[0].rows[0].cells[0].reads[0].reader = "text-layer".into();
    d.tables[0].rows[1].cells[0].fix = Some(model::Fix {
        original: "أجور نقل ا".into(),
        value: model::Value::Text { s: "أجور نقل".into() },
        raw: "أجور نقل".into(),
        reason: "user".into(),
        by: model::FixBy::User,
    });
    let mut p = Flag::new("pipeline", "pipe_span_edge").at(&CellRef::new("t0", "r2", "details"));
    p.id = "p0".into();
    d.flags.push(p);
    assert!(reasons(&d).is_empty());
}

#[test]
fn a_lone_alef_word_outside_tables_is_flagged_on_ocr_pages_only() {
    let mut d = doc(vec![]);
    let w = |t: &str, x: u32| Word { text: t.into(), bbox: [x, 100, 40, 30], fix: None };
    d.pages = vec![Page { i: 0, dpi: 300, words: vec![w("تسديد", 300), w("الفاتورة", 200), w("ا", 150)], ..Default::default() }];
    let f = TextSpans.run(&d);
    assert_eq!(f.len(), 1);
    assert_eq!((f[0].reason.as_str(), f[0].cell.as_deref(), f[0].suggestion.as_deref()), ("tsp_stray", Some("word/0/2"), None));
    d.pages[0].text_order = Some(model::TextOrder { score: 0.99, fallback_ocr: false });
    assert!(TextSpans.run(&d).is_empty(), "a text layer has the characters as typed");
}

#[test]
fn extra_marks_after_the_last_word_or_number() {
    let d = ocr_doc(&[
        "تسديد فاتورة كهرباء فقط..",
        "Office stationery~",
        "Payment to supplier \u{2018}",
        "أجور نقل بضاعة ـ",
        "المبلغ ٢٥٠٬٠٠٠٬",
        "Refund of deposit 1,250.00`",
        "مكتبـ",
    ]);
    assert_eq!(
        reasons(&d),
        vec![
            ("tsp_tail".into(), Some("تسديد فاتورة كهرباء فقط".into())),
            ("tsp_tail".into(), Some("Office stationery".into())),
            ("tsp_tail".into(), Some("Payment to supplier".into())),
            // A tatweel may be the end of a letter, a mark after a number a lost digit: no suggestion.
            ("tsp_tail".into(), None),
            ("tsp_tail".into(), None),
            ("tsp_tail".into(), None),
            ("tsp_tail".into(), None),
        ]
    );
    let f = &TextSpans.run(&d)[0];
    assert_eq!((f.args["tail"].as_str(), f.args["core"].as_str()), ("..", "فقط"));
}

#[test]
fn punctuation_as_typed_is_not_a_tail() {
    let ok = [
        "Payment is due by 12/03/2025.",
        "We thank you for your continued cooperation.",
        "المبلغ الكلي :",
        "رقم الفاتورة:",
        "Yours sincerely,",
        "Dear Sir/Madam,",
        "Dear Tigris Contracting Ltd.,",
        "Invoice No.:",
        "Is it paid?",
        "Wait...",
        "The clients' accounts",
        "Refund to suppliers'",
        "Total*",
        "Signature ________",
        "Name ..........",
        "Balance 1,250.00-",
        "\u{2018}Net 30\u{2019}",
        "\"Bill to\"",
        "شاكرين تعاونكم.",
        "١٢/٠٣/٢٠٢٥،",
    ];
    assert!(reasons(&ocr_doc(&ok)).is_empty(), "{:?}", reasons(&ocr_doc(&ok)));
}

#[test]
fn a_tail_glued_to_a_word_outside_tables() {
    let mut d = doc(vec![]);
    let w = |t: &str, x: u32| Word { text: t.into(), bbox: [x, 100, 40, 30], fix: None };
    d.pages = vec![Page { i: 0, dpi: 300, words: vec![w("دينار", 300), w("فقط..", 200), w("amount.", 100)], ..Default::default() }];
    let f = TextSpans.run(&d);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!((f[0].reason.as_str(), f[0].cell.as_deref(), f[0].suggestion.as_deref()), ("tsp_tail", Some("word/0/1"), Some("فقط")));
}

#[test]
fn dropped_spaces_in_english() {
    let d = ocr_doc(&["Totalamount", "Payment USD1,250.00", "شراء طابعة HPLaser", "Transfer from headoffice", "Date:12/03/2025"]);
    assert_eq!(
        reasons(&d),
        vec![
            ("tsp_joined".into(), Some("Total amount".into())),
            ("tsp_joined".into(), Some("Payment USD 1,250.00".into())),
            ("tsp_joined".into(), Some("Transfer from head office".into())),
            ("tsp_joined".into(), Some("Date: 12/03/2025".into())),
        ]
    );
    let mut d = doc(vec![]);
    d.pages = vec![Page { i: 0, dpi: 300, words: vec![Word { text: "Thankyou".into(), bbox: [0, 0, 80, 30], fix: None }], ..Default::default() }];
    let f = TextSpans.run(&d);
    assert_eq!((f[0].reason.as_str(), f[0].cell.as_deref(), f[0].args["suggestion_text"].as_str()), ("tsp_joined", Some("word/0/0"), "Thank you"));
}

/// Every English string the synthetic generators print, as read correctly: no flag at all.
#[test]
fn the_synthetic_vocabulary_reads_clean() {
    let lines = [
        "Opening balance",
        "Closing balance",
        "Brought forward",
        "Carried forward",
        "Statement of account",
        "Account number",
        "Value date",
        "Posting date",
        "Net amount",
        "Service charge",
        "Interest earned",
        "Wire transfer",
        "Cheque deposit",
        "ATM withdrawal",
        "POS purchase",
        "Standing order",
        "Direct debit",
        "Salary credit",
        "Loan instalment",
        "Accounts payable",
        "Accounts receivable",
        "General ledger",
        "Trial balance",
        "Journal entry",
        "Petty cash",
        "Payment voucher",
        "Receipt voucher",
        "Remittance advice",
        "Credit note",
        "Debit note",
        "Electricity bill payment",
        "Staff salaries for",
        "Office stationery",
        "Freight charges",
        "Generator maintenance",
        "Warehouse rent",
        "Bank commission",
        "Internet subscription",
        "Printer purchase",
        "Car loan instalment",
        "Fuel for generator",
        "Meeting hospitality",
        "Air conditioner repair",
        "Salary advance",
        "End of service benefit",
        "Health insurance",
        "Licence renewal fee",
        "Transfer from head office",
        "Payment to supplier",
        "Advance to contractor",
        "Refund of deposit",
        "Late payment penalty",
        "Courier and postage",
        "Northern Trading Co.",
        "Tigris Contracting Ltd.",
        "Babylon Transport",
        "Euphrates Services",
        "Al-Noor Supplies",
        "Office printer",
        "Printer toner",
        "Copy paper",
        "Device maintenance",
        "Small generator",
        "Stationery",
        "Cleaning services",
        "Please review the attached documents and reply soon.",
        "We thank you for your continued cooperation.",
        "Our accounts have been reviewed in the usual way.",
        "Please let us know if anything needs to be changed.",
        "We enclose invoice No. 4471 for the amount of 1,250,000 IQD.",
        "Payment is due by 12/03/2025 as agreed in the contract.",
        "A transfer of 3,500.00 was made to account 88231 today.",
        "Call 0770-123-4567 during working hours for help.",
        "Ministry of Finance",
        "Federal Board of Supreme Audit",
        "Oasis Commercial Bank",
        "Al-Noor General Trading Co.",
        "Horizon Contracting LLC",
        "Rafid Oilfield Services",
        "Office of the Director General",
        "Dear Sir/Madam,",
        "Dear Mr.",
        "To whom it may concern,",
        "Yours sincerely,",
        "Yours faithfully,",
        "Kind regards,",
        "Best regards,",
        "Thank you for your cooperation.",
        "MEMORANDUM",
        "INTERNAL MEMO",
        "To:",
        "From:",
        "CC:",
        "Date:",
        "Subject:",
        "Re:",
        "Attachments:",
        "A4 copy paper (5 reams)",
        "HP toner cartridge",
        "Office swivel chair",
        "Monthly maintenance service",
        "Annual subscription",
        "Laptop computer",
        "24-inch monitor",
        "Cat6 network cable",
        "50 KVA generator",
        "UPS battery",
        "Split air conditioner",
        "Steel filing cabinet",
        "Bottled water (carton)",
        "Installation labour",
        "Shipping charges",
        "Assorted stationery",
        "Receipt book",
        "Self-inking stamp",
        "TAX INVOICE",
        "Invoice No.",
        "Invoice date",
        "Due date",
        "Tax ID",
        "Qty",
        "Unit",
        "Unit price",
        "Subtotal",
        "VAT 15%",
        "Total due",
        "Payment terms",
        "Net 30",
        "Bill to",
        "Ship to",
        "Supplier",
        "PO number",
        "Amount in words",
        "with effect from the date hereof",
        "owing to a difference in the balance",
        "اشتراك Microsoft 365 بمبلغ 250,000 دينار",
        "الفاتورة INV-2231 صدرت بتاريخ 12/03/2025",
        "شحنة DHL رقم 4471 وصلت في 12/03/2025",
        "أرسل التقرير إلى البريد finance@example.com قبل 12/03/2025",
        "تم شراء حبر Canon وجهاز Dell Latitude للمكتب",
        "نرفق لكم فاتورة بمبلغ ١٬٢٥٠٬٠٠٠ دينار عن شهر آذار",
        "مدة العقد ١٢ شهرا تبدأ من ٠١/٠٢/٢٠٢٥",
    ];
    let f = reasons(&ocr_doc(&lines));
    assert!(f.is_empty(), "{f:?}");
}
