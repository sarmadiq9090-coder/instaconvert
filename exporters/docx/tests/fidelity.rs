//! Word fidelity for text pages (synthetic layouts): paragraphs, headings, RTL and mixed runs,
//! lists and tables, read back from the .docx (zip + XML).

use std::io::Read;
use std::process::Command;

use model::build::{doc, table};
use model::{Block, BlockAlign, BlockKind, Document, ExportOpts, Exporter, Lang, Page, Role, Shape, Word};

// ------------------------------------------------------------------ a small XML reader

#[derive(Debug, Clone)]
enum Node {
    El(El),
    Text(String),
}

#[derive(Debug, Clone)]
struct El {
    name: String,
    attrs: Vec<(String, String)>,
    kids: Vec<Node>,
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// Parses the XML the exporter writes (no comments, no CDATA), failing on anything malformed.
fn parse(xml: &str) -> El {
    let mut s = xml.trim_start();
    if s.starts_with("<?xml") {
        s = &s[s.find("?>").expect("declaration") + 2..];
    }
    let mut stack: Vec<El> = vec![El { name: "#root".into(), attrs: vec![], kids: vec![] }];
    while !s.is_empty() {
        let lt = s.find('<').unwrap_or(s.len());
        if lt > 0 {
            let t = &s[..lt];
            assert!(!t.contains('>') && !t.contains('&') || t.contains(';'), "bad text {t:?}");
            stack.last_mut().unwrap().kids.push(Node::Text(unescape(t)));
            s = &s[lt..];
            continue;
        }
        let gt = s.find('>').expect("unclosed tag");
        let tag = &s[1..gt];
        s = &s[gt + 1..];
        if let Some(name) = tag.strip_prefix('/') {
            let el = stack.pop().unwrap();
            assert_eq!(el.name, name, "mismatched close tag");
            stack.last_mut().unwrap().kids.push(Node::El(el));
            continue;
        }
        let (tag, empty) = match tag.strip_suffix('/') {
            Some(t) => (t, true),
            None => (tag, false),
        };
        let name_end = tag.find(char::is_whitespace).unwrap_or(tag.len());
        let mut el = El { name: tag[..name_end].to_string(), attrs: vec![], kids: vec![] };
        let mut rest = tag[name_end..].trim();
        while !rest.is_empty() {
            let eq = rest.find("=\"").expect("attribute");
            let close = rest[eq + 2..].find('"').expect("attribute value") + eq + 2;
            el.attrs.push((rest[..eq].trim().to_string(), unescape(&rest[eq + 2..close])));
            rest = rest[close + 1..].trim_start();
        }
        if empty {
            stack.last_mut().unwrap().kids.push(Node::El(el));
        } else {
            stack.push(el);
        }
    }
    assert_eq!(stack.len(), 1, "unclosed elements");
    let root = stack.pop().unwrap();
    root.kids.into_iter().find_map(|n| if let Node::El(e) = n { Some(e) } else { None }).expect("a root element")
}

impl El {
    fn els(&self) -> impl Iterator<Item = &El> {
        self.kids.iter().filter_map(|n| if let Node::El(e) = n { Some(e) } else { None })
    }
    fn child(&self, name: &str) -> Option<&El> {
        self.els().find(|e| e.name == name)
    }
    fn all<'a>(&'a self, name: &str, out: &mut Vec<&'a El>) {
        for e in self.els() {
            if e.name == name {
                out.push(e);
            }
            e.all(name, out);
        }
    }
    fn find(&self, name: &str) -> Vec<&El> {
        let mut v = Vec::new();
        self.all(name, &mut v);
        v
    }
    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
    /// The text of every `w:t` below.
    fn text(&self) -> String {
        self.find("w:t").iter().flat_map(|t| &t.kids).filter_map(|n| if let Node::Text(s) = n { Some(s.as_str()) } else { None }).collect()
    }
    fn style(&self) -> Option<&str> {
        self.child("w:pPr")?.child("w:pStyle")?.attr("w:val")
    }
}

// ------------------------------------------------------------------ synthetic pages

fn part(bytes: &[u8], name: &str) -> String {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut s = String::new();
    z.by_name(name).unwrap_or_else(|_| panic!("{name} missing")).read_to_string(&mut s).unwrap();
    s
}

fn names(bytes: &[u8]) -> Vec<String> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    (0..z.len()).map(|i| z.by_index(i).unwrap().name().unwrap().to_string()).collect()
}

fn export(d: &Document, lang: Lang) -> Vec<u8> {
    let mut out = Vec::new();
    exporter_docx::Docx.export(d, &ExportOpts { lang, review: false, images: None }, &mut out).unwrap();
    out
}

/// A block, and word boxes `h` pixels tall for its printed lines (the text height signal).
fn block(text: &str, bbox: [u32; 4], h: u32, words: &mut Vec<Word>) -> Block {
    let lines: Vec<&str> = text.split('\n').collect();
    let step = bbox[3] / u32::try_from(lines.len()).unwrap();
    for (li, l) in lines.iter().enumerate() {
        let y = bbox[1] + step * u32::try_from(li).unwrap() + step.saturating_sub(h) / 2;
        for (wi, w) in l.split_whitespace().enumerate() {
            words.push(Word { text: w.into(), bbox: [bbox[0] + 10 + 80 * u32::try_from(wi).unwrap(), y, 70, h], fix: None });
        }
    }
    Block { page: 0, kind: BlockKind::Paragraph, text: text.into(), bbox: Some(bbox), align: BlockAlign::Start, table: None, crop_ref: None }
}

/// An Arabic report page: a title, body text, a section heading, an English paragraph with Arabic
/// and a negative amount, a bullet list, a numbered list, a table and a closing line.
fn report() -> Document {
    let tb =
        table("t0", Shape::NoTotal, &[("details", Role::Details), ("amount", Role::Amount)], &[&["رسوم الخدمة", "1,250"], &["Stationery قرطاسية", "-300"]]);
    let mut d = doc(vec![tb]);
    let mut w = Vec::new();
    let mut tbl = Block {
        page: 0,
        kind: BlockKind::Table,
        text: String::new(),
        bbox: Some([100, 700, 1040, 120]),
        align: BlockAlign::Start,
        table: None,
        crop_ref: None,
    };
    tbl.table = Some("t0".into());
    let mut blocks = vec![
        block("التقرير السنوي ٢٠٢٦", [300, 100, 640, 60], 44, &mut w),
        block("يعرض هذا التقرير نتائج السنة المالية\nويبين الإيرادات والمصروفات بالتفصيل\nمع ملاحظات اللجنة.", [100, 200, 1040, 90], 22, &mut w),
        block("الخلفية", [900, 330, 240, 34], 30, &mut w),
        block("The company شركة النور paid\n-1,250.00 USD in 2026.", [100, 380, 1040, 60], 22, &mut w),
        block("• بند أول\n• بند ثان\nيكمل البند الثاني", [100, 470, 1040, 90], 22, &mut w),
        block("1. First item\n2. Second item\n4. Fourth item", [100, 580, 1040, 90], 22, &mut w),
    ];
    blocks.push(tbl);
    blocks.push(block("ختامًا نشكركم على تعاونكم.", [100, 850, 1040, 30], 22, &mut w));
    d.blocks = blocks;
    d.pages = vec![Page { i: 0, dpi: 150, width: 1240, height: 1754, words: w, ..Default::default() }];
    d
}

fn body(bytes: &[u8]) -> El {
    let root = parse(&part(bytes, "word/document.xml"));
    root.child("w:body").unwrap().clone()
}

/// The body paragraph whose text starts with `start`.
fn para<'a>(body: &'a El, start: &str) -> &'a El {
    body.find("w:p").into_iter().find(|p| p.text().starts_with(start)).unwrap_or_else(|| panic!("no paragraph starts with {start:?}"))
}

fn runs(p: &El) -> Vec<(bool, String)> {
    p.find("w:r").iter().map(|r| (r.child("w:rPr").is_some_and(|x| x.child("w:rtl").is_some()), r.text())).collect()
}

// ------------------------------------------------------------------ tests

#[test]
fn a_paragraph_is_one_word_paragraph_with_no_line_breaks() {
    let out = export(&report(), Lang::Ar);
    let b = body(&out);
    assert!(b.find("w:br").is_empty() && b.find("w:cr").is_empty(), "no hard line breaks");
    let p = para(&b, "يعرض هذا التقرير");
    assert_eq!(p.text(), "يعرض هذا التقرير نتائج السنة المالية ويبين الإيرادات والمصروفات بالتفصيل مع ملاحظات اللجنة.");
    // Its printed lines are not paragraphs of their own.
    assert!(b.find("w:p").iter().all(|q| !q.text().starts_with("ويبين")));
    // Every word of every block is in the file.
    let all = b.text();
    for blk in &report().blocks {
        for w in blk.text.split_whitespace().filter(|w| *w != "•") {
            assert!(all.contains(w), "{w:?} dropped");
        }
    }
}

#[test]
fn headings_follow_the_text_size() {
    let out = export(&report(), Lang::Ar);
    let b = body(&out);
    assert_eq!(para(&b, "التقرير السنوي").style(), Some("Heading1"), "the largest text");
    assert_eq!(para(&b, "الخلفية").style(), Some("Heading2"), "taller than the body, smaller than the title");
    assert_eq!(para(&b, "يعرض").style(), None, "body text");
    assert_eq!(para(&b, "ختامًا").style(), None, "a closing sentence is not a heading");
    // The styles exist, with outline levels for the navigation pane.
    let styles = parse(&part(&out, "word/styles.xml"));
    for (id, lvl) in [("Heading1", "0"), ("Heading2", "1")] {
        let st = styles.find("w:style").into_iter().find(|s| s.attr("w:styleId") == Some(id)).unwrap_or_else(|| panic!("{id}"));
        assert_eq!(st.child("w:pPr").and_then(|p| p.child("w:outlineLvl")).and_then(|o| o.attr("w:val")), Some(lvl));
    }
    let lang = styles.find("w:lang");
    assert_eq!(lang[0].attr("w:bidi"), Some("ar-SA"), "complex-script text is Arabic by default");
}

/// With no word boxes: a short line set apart by a wider gap above, before body text.
#[test]
fn headings_from_gaps_when_there_is_no_size() {
    let mut d = doc(vec![]);
    let at = |text: &str, bbox: [u32; 4]| Block {
        page: 0,
        kind: BlockKind::Paragraph,
        text: text.into(),
        bbox: Some(bbox),
        align: BlockAlign::Start,
        table: None,
        crop_ref: None,
    };
    d.blocks = vec![
        at("This agreement sets out the terms\nagreed between the two parties\nfor the year 2026.", [100, 100, 1000, 90]),
        at("Scope of work", [100, 260, 300, 30]),
        at("The supplier delivers the goods\nlisted in the annex below\nwithin thirty days.", [100, 300, 1000, 90]),
        at("Thank you.", [100, 470, 300, 30]),
        at("Signed copies are kept\nby both parties\nfor five years.", [100, 510, 1000, 90]),
    ];
    d.pages = vec![Page { i: 0, dpi: 150, width: 1240, height: 1754, ..Default::default() }];
    let b = body(&export(&d, Lang::En));
    assert_eq!(para(&b, "Scope of work").style(), Some("Heading1"));
    assert_eq!(para(&b, "Thank you.").style(), None, "it ends a sentence");
    assert_eq!(para(&b, "This agreement").style(), None);
}

#[test]
fn rtl_paragraphs_and_mixed_runs() {
    let b = body(&export(&report(), Lang::Ar));
    // An Arabic paragraph: w:bidi, every Arabic run w:rtl with the Arabic language.
    let p = para(&b, "يعرض");
    let bidi = p.child("w:pPr").unwrap().child("w:bidi").unwrap();
    assert_eq!(bidi.attr("w:val"), None);
    for r in p.find("w:r") {
        let rpr = r.child("w:rPr").unwrap();
        assert!(rpr.child("w:rtl").is_some(), "{}", r.text());
        assert_eq!(rpr.child("w:lang").and_then(|l| l.attr("w:bidi")), Some("ar-SA"));
    }
    // The title's Arabic-Indic year is a number: never right-to-left.
    assert!(runs(para(&b, "التقرير")).contains(&(false, "٢٠٢٦".into())));
    // An English paragraph with Arabic in it: left-to-right, the Arabic words a right-to-left run,
    // the amount one left-to-right run with its sign.
    let p = para(&b, "The company");
    assert_eq!(p.child("w:pPr").unwrap().child("w:bidi").unwrap().attr("w:val"), Some("0"));
    let r = runs(p);
    assert!(r.contains(&(true, "شركة النور".into())), "{r:?}");
    assert!(r.contains(&(false, "-1,250.00".into())) || r.iter().any(|(rtl, t)| !rtl && t.contains("-1,250.00 USD")), "{r:?}");
    assert!(r.iter().all(|(rtl, t)| !rtl || t.chars().all(|c| !c.is_ascii_alphanumeric())), "no Latin or digits in RTL runs: {r:?}");
}

#[test]
fn bullet_lists_are_word_lists_and_numbers_stay_as_read() {
    let out = export(&report(), Lang::Ar);
    let b = body(&out);
    let numbered = |p: &El| p.child("w:pPr").and_then(|x| x.child("w:numPr")).and_then(|n| n.child("w:numId")).and_then(|i| i.attr("w:val")).map(String::from);
    let first = para(&b, "بند أول");
    let second = para(&b, "بند ثان");
    assert_eq!(first.text(), "بند أول", "the bullet is the list's glyph, not text");
    assert_eq!(second.text(), "بند ثان يكمل البند الثاني", "a line with no marker continues the item");
    assert_eq!((numbered(first), numbered(second)), (Some("1".into()), Some("1".into())));
    assert_eq!(first.style(), Some("ListParagraph"));
    let numbering = parse(&part(&out, "word/numbering.xml"));
    let lvl = &numbering.find("w:lvl")[0];
    assert_eq!(lvl.child("w:numFmt").and_then(|x| x.attr("w:val")), Some("bullet"));
    assert_eq!(lvl.child("w:lvlText").and_then(|x| x.attr("w:val")), Some("•"));
    // Numbered items keep the printed numbers ("4" stays 4), with a hanging indent.
    for (start, want) in [("1. ", "1. First item"), ("2. ", "2. Second item"), ("4. ", "4. Fourth item")] {
        let p = para(&b, start);
        assert_eq!(p.text(), want);
        assert_eq!(p.style(), Some("ListParagraph"));
        assert!(numbered(p).is_none(), "Word would renumber it");
        assert!(p.child("w:pPr").unwrap().child("w:ind").and_then(|i| i.attr("w:hanging")).is_some());
    }
    let rels = part(&out, "word/_rels/document.xml.rels");
    assert!(rels.contains(r#"Target="numbering.xml""#) && part(&out, "[Content_Types].xml").contains("/word/numbering.xml"));
}

#[test]
fn tables_stay_word_tables_in_place() {
    let b = body(&export(&report(), Lang::Ar));
    // Body order: … the numbered list, the table, the closing line.
    let kids: Vec<&El> = b.els().collect();
    let idx = |pred: &dyn Fn(&El) -> bool| kids.iter().position(|e| pred(e)).unwrap();
    let last_item = idx(&|e: &El| e.name == "w:p" && e.text().starts_with("4. "));
    let tbl = idx(&|e: &El| e.name == "w:tbl");
    let closing = idx(&|e: &El| e.name == "w:p" && e.text().starts_with("ختامًا"));
    assert!(last_item < tbl && tbl < closing, "{last_item} {tbl} {closing}");
    let t = kids[tbl];
    assert!(t.child("w:tblPr").unwrap().child("w:bidiVisual").is_some(), "an Arabic table reads right to left");
    let rows = t.find("w:tr");
    assert_eq!(rows.len(), 3, "header and two rows");
    assert!(rows[0].child("w:trPr").and_then(|p| p.child("w:tblHeader")).is_some());
    let cells: Vec<String> = rows[2].find("w:tc").iter().map(|c| c.text()).collect();
    assert_eq!(cells, ["Stationery قرطاسية", "-300"]);
    // A negative amount is a left-to-right paragraph (its sign stays in front), set at the
    // Arabic text's side.
    let neg = rows[2].find("w:p").into_iter().find(|p| p.text() == "-300").unwrap();
    let ppr = neg.child("w:pPr").unwrap();
    assert_eq!(ppr.child("w:bidi").and_then(|x| x.attr("w:val")), Some("0"));
    assert_eq!(ppr.child("w:jc").and_then(|x| x.attr("w:val")), Some("end"));
    assert!(rows.iter().flat_map(|r| r.find("w:tc")).all(|c| !c.find("w:p").is_empty()), "every cell holds a paragraph");
}

/// The contract: no Word fields and no external relationships, in any part; every part parses.
#[test]
fn no_fields_no_external_relationships() {
    let mut d = report();
    // Text that looks like a field or a link stays text.
    d.blocks[1].text.push_str("\n=HYPERLINK(\"http://example.invalid\") { PAGE }");
    let out = export(&d, Lang::Ar);
    let field = ["fld", "Simple"].concat(); // spelled apart: xtask lint bans the word outside tests/docx.rs
    for name in names(&out) {
        let s = part(&out, &name);
        parse(&s);
        for bad in [field.as_str(), "w:fldChar", "w:instrText", "w:hyperlink", "TargetMode", "w:altChunk", "w:subDoc"] {
            assert!(!s.contains(bad), "{bad} in {name}");
        }
        if name.ends_with(".rels") {
            for rel in parse(&s).find("Relationship") {
                let target = rel.attr("Target").unwrap();
                assert!(!target.contains(':') && !target.starts_with('/') && !target.contains(".."), "{target} in {name}");
            }
        }
    }
    assert!(body(&out).text().contains("=HYPERLINK(\"http://example.invalid\") { PAGE }"));
}

/// python-docx reads the styles and lists back (skipped when it is not installed).
#[test]
fn python_docx_reads_the_structure() {
    // IC_TEST_OUT=<dir> keeps the file for a visual check.
    let keep = std::env::var_os("IC_TEST_OUT").map(std::path::PathBuf::from);
    let dir = keep.clone().unwrap_or_else(|| std::env::temp_dir().join(format!("ic-docx-fid-{}", std::process::id())));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("report.docx");
    std::fs::write(&p, export(&report(), Lang::Ar)).unwrap();
    let py = "import sys,docx\nd=docx.Document(sys.argv[1])\nfor q in d.paragraphs[:3]: print(q.style.name+'|'+q.text)\nprint(len(d.tables))";
    match Command::new("python3").args(["-I", "-X", "utf8", "-c", py]).arg(&p).output() {
        Ok(o) if o.status.success() => {
            let got = String::from_utf8_lossy(&o.stdout);
            let lines: Vec<&str> = got.lines().collect();
            assert_eq!(lines[0], "Heading 1|التقرير السنوي ٢٠٢٦");
            assert!(lines[1].starts_with("Normal|يعرض هذا التقرير"), "{got}");
            assert_eq!(lines[2], "Heading 2|الخلفية");
            assert_eq!(lines[3], "1");
        }
        Ok(o) if String::from_utf8_lossy(&o.stderr).contains("No module named") => eprintln!("python-docx missing: skipped"),
        Ok(o) if String::from_utf8_lossy(&o.stderr).contains("Python was not found") => eprintln!("python3 missing: skipped"),
        Ok(o) => panic!("python-docx: {}", String::from_utf8_lossy(&o.stderr)),
        Err(_) => eprintln!("python3 missing: skipped"),
    }
    if keep.is_none() {
        let _ = std::fs::remove_dir_all(&dir);
    }
}
