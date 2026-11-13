//! Unit tests: the trust rule, every limit, poisoning cases, the file format and its strict
//! reader, canonical order, the size cap, `Templates` conversion and the suggest-only read.

use std::path::PathBuf;

use engine_indic_digits::render::Rng;
use engine_indic_digits::{Templates, VOC};
use model::{Money, Shape};
use ocr_common::Crop;

use crate::memory::{Class, NCLASS};
use crate::row::{D, Feat, Row, SHAPE, dequantize, quantize};
use crate::*;

// ------------------------------------------------------------------ helpers

fn class_of(ch: char) -> u8 {
    VOC.iter().position(|v| *v == ch).unwrap() as u8
}

/// A synthetic "font": one random base shape per class (classes are far apart, squared
/// distance ≈ 65), so tests control exactly which glyphs are near each other.
fn base(font: u64, label: u8) -> Feat {
    let mut r = Rng::new(font * 1_000 + u64::from(label));
    let mut f = [0f32; D];
    for v in &mut f[..SHAPE] {
        *v = r.f();
    }
    f[SHAPE..].copy_from_slice(&[3.0, 1.5, 0.0, 1.5]);
    f
}

/// A printed instance of `base`: tiny noise, well inside NEAR_DUPLICATE of its base.
fn instance(font: u64, label: u8, seed: u64) -> Feat {
    let mut f = base(font, label);
    let mut r = Rng::new(seed.wrapping_mul(7_919).wrapping_add(13));
    for v in &mut f[..SHAPE] {
        *v = (*v + r.uniform(-0.01, 0.01)).clamp(0.0, 1.0);
    }
    f
}

/// A shape far from everything else (its own random base).
fn unique(seed: u64) -> Feat {
    base(1_000_000 + seed, 0)
}

fn glyphs(g: Vec<(Feat, u8)>) -> CellGlyphs {
    CellGlyphs { glyphs: g }
}

fn ocr() -> Source {
    Source::Ocr { reads_agree: true, strict_format: true, ever_error_flagged: false }
}

fn cell(script: Script, source: Source, g: Vec<(Feat, u8)>) -> CellLesson {
    CellLesson { script, source, glyphs: glyphs(g) }
}

fn indic(g: Vec<(Feat, u8)>) -> CellLesson {
    cell(Script::ArabicIndic, ocr(), g)
}

fn zero() -> Option<Money> {
    Some(Money { minor: 0, scale: 2 })
}

fn balance(cells: Vec<CellLesson>) -> TableLesson {
    TableLesson { shape: Shape::Balance, difference: zero(), every_row_checked: true, opening_and_closing: true, cells }
}

fn key(n: u64) -> DocKey {
    let mut k = [0u8; 8];
    k.copy_from_slice(&(n.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1).to_le_bytes());
    k[0] = n as u8; // distinct tags for small n
    DocKey(k)
}

fn lesson(n: u64, tables: Vec<TableLesson>) -> Lesson {
    Lesson { key: key(n), open_flags: 0, tables }
}

/// A one-table document whose cells each hold one glyph of `font`.
fn doc(n: u64, font: u64, labels: &str, seed: u64) -> Lesson {
    let cells = labels.chars().enumerate().map(|(i, ch)| indic(vec![(instance(font, class_of(ch), seed * 100 + i as u64), class_of(ch))])).collect();
    lesson(n, vec![balance(cells)])
}

/// Not a real MAC: a deterministic 32-byte digest so tests can seal, verify and tamper.
fn toy_mac(b: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    for lane in 0..4u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ lane;
        for &x in b {
            h = (h ^ u64::from(x)).wrapping_mul(0x0100_0000_01b3);
        }
        out[lane as usize * 8..lane as usize * 8 + 8].copy_from_slice(&h.to_le_bytes());
    }
    out
}

fn seal(m: &Memory) -> Vec<u8> {
    m.seal(toy_mac)
}

fn open(b: &[u8]) -> Result<Memory, Rejected> {
    Memory::open(b, |body, mac| toy_mac(body) == *mac)
}

/// Seal an arbitrary body (for crafted, correctly MACed but bad files).
fn seal_body(body: &[u8]) -> Vec<u8> {
    let mut out = body.to_vec();
    out.pop();
    out.extend_from_slice(b",\"mac\":\"");
    out.extend(toy_mac(body).iter().flat_map(|b| format!("{b:02x}").into_bytes()));
    out.extend_from_slice(b"\"}");
    out
}

fn edit_body(m: &Memory, f: impl FnOnce(&mut serde_json::Value)) -> Vec<u8> {
    let mut v: serde_json::Value = serde_json::from_slice(&m.body()).unwrap();
    f(&mut v);
    seal_body(&serde_json::to_vec(&v).unwrap())
}

fn class(m: &Memory, s: Script, ch: char) -> &Class {
    &m.classes[s.idx()][usize::from(class_of(ch))]
}

/// Two documents of one font teaching "0123": all four classes active.
fn confirmed() -> Memory {
    let mut m = Memory::new();
    m.learn(&doc(1, 7, "0123", 1), None).unwrap();
    m.learn(&doc(2, 7, "0123", 2), None).unwrap();
    m
}

// ------------------------------------------------------------------ trust rule

#[test]
fn only_reconciled_running_balance_tables_teach() {
    let cells = || vec![indic(vec![(instance(7, 3, 1), 3)])];
    let mut no_target = balance(cells());
    no_target.difference = None;
    let mut off = balance(cells());
    off.difference = Some(Money { minor: 100, scale: 2 });
    let mut unchecked = balance(cells());
    unchecked.every_row_checked = false;
    let mut open_or_close = balance(cells());
    open_or_close.opening_and_closing = false;
    let cases = [
        (TableLesson { shape: Shape::TotalsOnly, ..balance(cells()) }, Refusal::NotRunningBalance),
        (TableLesson { shape: Shape::NoTotal, ..balance(cells()) }, Refusal::NotRunningBalance),
        (no_target, Refusal::NotReconciled),
        (off, Refusal::NotReconciled),
        (unchecked, Refusal::RowsNotAllChecked),
        (open_or_close, Refusal::NoOpeningOrClosing),
    ];
    for (i, (t, why)) in cases.into_iter().enumerate() {
        let mut m = Memory::new();
        let r = m.learn(&lesson(i as u64, vec![t]), None).unwrap();
        assert_eq!(r.refused.get(&why), Some(&1), "{why:?}");
        assert_eq!((r.pending, r.activated), (0, 0));
        assert_eq!(m, Memory::new(), "{why:?}: memory unchanged, document not recorded");
    }
    let mut m = Memory::new();
    assert_eq!(m.learn(&lesson(9, vec![balance(cells())]), None).unwrap().pending, 1, "the reconciled table does teach");
}

#[test]
fn compensating_errors_in_totals_only_tables_never_teach() {
    // Poisoning (b): two opposite misreads cancel in a sum, so a totals-only table that
    // "reconciles" says nothing about single glyphs.
    let mut m = Memory::new();
    for n in 0..10 {
        let mut d = doc(n, 7, "0123456789", n);
        d.tables[0].shape = Shape::TotalsOnly;
        m.learn(&d, None).unwrap();
    }
    assert!(m.is_empty());
}

#[test]
fn a_document_with_open_flags_teaches_nothing() {
    let mut m = Memory::new();
    let mut d = doc(1, 7, "0123", 1);
    d.open_flags = 1;
    assert_eq!(m.learn(&d, None), Err(DocRefusal::OpenFlags));
    assert_eq!(m, Memory::new());
    d.open_flags = 0;
    assert_eq!(m.learn(&d, None).unwrap().pending, 4, "once the flags are resolved it may teach");
}

#[test]
fn which_cells_may_teach() {
    let g = |s| vec![(instance(7, 3, s), 3)];
    let cases: Vec<(Source, Option<Refusal>)> = vec![
        (ocr(), None),
        (Source::Typed, None),
        (Source::Accepted { suggested_by: "page-templates@v1".into() }, None),
        (Source::Accepted { suggested_by: "balance".into() }, None),
        (Source::TextLayer, Some(Refusal::TextLayer)),
        (Source::Ocr { reads_agree: false, strict_format: true, ever_error_flagged: false }, Some(Refusal::ReadsDisagree)),
        (Source::Ocr { reads_agree: true, strict_format: false, ever_error_flagged: false }, Some(Refusal::BadFormat)),
        (Source::Ocr { reads_agree: true, strict_format: true, ever_error_flagged: true }, Some(Refusal::EverFlagged)),
        (Source::Accepted { suggested_by: TAG.into() }, Some(Refusal::MemorySuggestion)),
        (Source::Accepted { suggested_by: "pc-memory@v2".into() }, Some(Refusal::MemorySuggestion)),
        (Source::Accepted { suggested_by: " ".into() }, Some(Refusal::UnknownSuggestion)),
    ];
    for (i, (src, want)) in cases.into_iter().enumerate() {
        let mut m = Memory::new();
        let r = m.learn(&lesson(i as u64, vec![balance(vec![cell(Script::ArabicIndic, src.clone(), g(i as u64))])]), None).unwrap();
        match want {
            None => assert_eq!(r.pending, 1, "{src:?} teaches"),
            Some(why) => {
                assert_eq!(r.refused.get(&why), Some(&1), "{src:?}");
                assert!(m.is_empty(), "{src:?}");
            }
        }
    }
}

#[test]
fn a_typed_value_in_a_reconciled_table_teaches_even_against_the_fonts() {
    // Font templates that unanimously call this shape a 3.
    let mut font = Templates::default();
    for s in 0..6 {
        font.push(instance(7, 3, s), 3);
    }
    let shape = instance(7, 3, 99);
    let mut m = Memory::new();
    let r = m.learn(&lesson(1, vec![balance(vec![indic(vec![(shape, 8)])])]), Some(&font)).unwrap();
    assert_eq!(r.refused.get(&Refusal::FontContradicts), Some(&1), "an OCR label the fonts contradict 5/5 is not stored");
    assert!(m.is_empty());
    let r = m.learn(&lesson(2, vec![balance(vec![cell(Script::ArabicIndic, Source::Typed, vec![(shape, 8)])])]), Some(&font)).unwrap();
    assert_eq!(r.pending, 1, "the user's own typing is trusted over the fonts");
    // Western glyphs are not judged by the (Arabic-Indic) font templates.
    let r = m.learn(&lesson(3, vec![balance(vec![cell(Script::Western, ocr(), vec![(shape, 8)])])]), Some(&font)).unwrap();
    assert_eq!(r.pending, 1);
}

#[test]
fn cell_glyphs_follow_indic_b_one_to_one_rule() {
    let two = blobs(&[Shape2::Bar, Shape2::Block]);
    let g = CellGlyphs::from_crop(&two, "١٢").unwrap();
    assert_eq!(g.glyphs.iter().map(|x| x.1).collect::<Vec<_>>(), vec![1, 2], "Arabic-Indic text maps to Western labels");
    assert_eq!(CellGlyphs::from_crop(&two, " 1 2 ").unwrap(), g, "whitespace is ignored, either script");
    assert!(CellGlyphs::from_crop(&two, "1").is_none(), "fewer labels than glyphs");
    assert!(CellGlyphs::from_crop(&two, "123").is_none(), "more labels than glyphs");
    assert!(CellGlyphs::from_crop(&two, "1x").is_none(), "outside the vocabulary");
    assert!(CellGlyphs::from_crop(&two, "").is_none());
    assert!(CellGlyphs::from_crop(&Crop { w: 40, h: 40, px: vec![255; 1600] }, "1").is_none(), "no ink");
}

// ------------------------------------------------------------------ quorum and quotas

#[test]
fn a_single_document_never_activates_anything() {
    let mut m = Memory::new();
    let r = m.learn(&doc(1, 7, "0123456789", 1), None).unwrap();
    assert_eq!((r.pending, r.activated), (10, 0));
    assert_eq!(m.active_len(), 0);
    assert!(m.templates(Script::ArabicIndic).is_none(), "pending exemplars never vote");
    assert!(m.recall().is_empty());
}

#[test]
fn a_second_different_document_confirms() {
    let m = confirmed();
    assert_eq!((m.active_len(), m.pending_len()), (8, 0), "both sides of each near-duplicate become active");
    let t = m.templates(Script::ArabicIndic).unwrap();
    assert_eq!(t.len(), 8);
    assert_eq!(t.y.iter().filter(|y| **y == 2).count(), 2);
    assert!(m.templates(Script::Western).is_none());
    // A third document of the same font adds nothing new.
    let mut m = m;
    let r = m.learn(&doc(3, 7, "0123", 3), None).unwrap();
    assert_eq!(r.refused.get(&Refusal::Redundant), Some(&4));
    assert_eq!(m.len(), 8);
}

#[test]
fn documents_sharing_a_tag_cannot_confirm_each_other() {
    let mut m = Memory::new();
    m.learn(&doc(1, 7, "0123", 1), None).unwrap();
    let mut d = doc(2, 7, "0123", 2);
    d.key.0[0] = key(1).0[0];
    assert_ne!(d.key, key(1));
    m.learn(&d, None).unwrap();
    assert_eq!((m.active_len(), m.pending_len()), (0, 8));
}

#[test]
fn different_shapes_with_the_same_label_do_not_confirm() {
    let mut m = Memory::new();
    m.learn(&doc(1, 7, "0123", 1), None).unwrap();
    m.learn(&doc(2, 8, "0123", 2), None).unwrap(); // another font: far shapes
    assert_eq!((m.active_len(), m.pending_len()), (0, 8));
}

#[test]
fn a_document_learned_twice_is_refused() {
    // Poisoning (c): one document repeated 50 times.
    let mut m = Memory::new();
    m.learn(&doc(1, 7, "0123456789", 1), None).unwrap();
    let after_first = m.clone();
    for i in 0..50 {
        // Same file (same key); its pixels could even differ a little between conversions.
        let mut d = doc(1, 7, "0123456789", 2 + i);
        d.key = key(1);
        assert_eq!(m.learn(&d, None), Err(DocRefusal::Duplicate));
    }
    assert_eq!(m, after_first);
    assert_eq!(m.active_len(), 0, "nothing activated");
}

#[test]
fn at_most_four_per_class_and_thirty_two_per_document() {
    let mut m = Memory::new();
    let threes: Vec<CellLesson> = (0..10).map(|i| indic(vec![(unique(i), 3)])).collect();
    let r = m.learn(&lesson(1, vec![balance(threes)]), None).unwrap();
    assert_eq!(r.pending, 4);
    assert_eq!(r.refused.get(&Refusal::OverQuota), Some(&6));
    assert_eq!(class(&m, Script::ArabicIndic, '3').pending.len(), 4);

    // Every class of both scripts, 6 distinct glyphs each: 168 offered, 32 kept.
    let mut m = Memory::new();
    let mut cells = Vec::new();
    for s in Script::ALL {
        for l in 0..NCLASS as u8 {
            for k in 0..6u64 {
                cells.push(cell(s, ocr(), vec![(unique(1_000 * s.idx() as u64 + 10 * u64::from(l) + k), l)]));
            }
        }
    }
    let r = m.learn(&lesson(2, vec![balance(cells)]), None).unwrap();
    assert_eq!(r.pending, PER_DOCUMENT);
    assert_eq!(r.refused.get(&Refusal::OverQuota), Some(&(2 * NCLASS * 6 - PER_DOCUMENT)));
    assert!(m.classes.iter().flatten().all(|c| c.pending.len() <= PER_CLASS_PER_DOCUMENT));
    // Round-robin: the first rounds reach every class before any class gets a fourth.
    let mut per: Vec<usize> = m.classes.iter().flatten().map(|c| c.pending.len()).collect();
    per.sort_unstable();
    assert_eq!((per[0], per[per.len() - 1]), (1, 2));
    // Identical glyphs within one document count once.
    let mut m = Memory::new();
    let same: Vec<CellLesson> = (0..10).map(|_| indic(vec![(base(7, 5), 5)])).collect();
    assert_eq!(m.learn(&lesson(3, vec![balance(same)]), None).unwrap().pending, 1);
}

#[test]
fn class_lists_are_bounded_by_evicting_the_closest_pair() {
    let mut m = Memory::new();
    for n in 0..40u64 {
        let cells = (0..4).map(|i| indic(vec![(unique(n * 4 + i), 3)])).collect();
        m.learn(&lesson(n, vec![balance(cells)]), None).unwrap();
    }
    assert_eq!(class(&m, Script::ArabicIndic, '3').pending.len(), MAX_PENDING_PER_CLASS);

    // evict_closest keeps the spread: of a tight cluster and far points, the cluster thins first.
    let mut rows: Vec<Row> = (0..6).map(|i| quantize(&instance(7, 1, i))).chain((0..4).map(|i| quantize(&unique(500 + i)))).collect();
    rows.sort_unstable();
    let far: Vec<Row> = (0..4).map(|i| quantize(&unique(500 + i))).collect();
    crate::memory::evict_closest(&mut rows, 5, |r| r);
    assert_eq!(rows.len(), 5);
    assert!(far.iter().all(|f| rows.contains(f)), "all four far exemplars survive");
}

// ------------------------------------------------------------------ conflicts and pausing

#[test]
fn a_near_duplicate_with_another_label_removes_both() {
    let mut m = confirmed();
    let before = m.active_len();
    let liar = lesson(3, vec![balance(vec![indic(vec![(instance(7, 3, 77), 8)])])]); // a 3-shape called 8
    let r = m.learn(&liar, None).unwrap();
    assert_eq!(r.conflicts, 2, "it sits near both active 3s");
    assert_eq!(r.removed, 2);
    assert_eq!(r.refused.get(&Refusal::Conflict), Some(&1));
    assert!(class(&m, Script::ArabicIndic, '3').active.is_empty());
    assert!(class(&m, Script::ArabicIndic, '8').active.is_empty() && class(&m, Script::ArabicIndic, '8').pending.is_empty());
    assert_eq!(m.active_len(), before - 2);
    assert_eq!(m.conflicts, 2);

    // Pending exemplars are removed the same way.
    let mut m = Memory::new();
    m.learn(&doc(1, 7, "3", 1), None).unwrap();
    let r = m.learn(&lesson(2, vec![balance(vec![indic(vec![(instance(7, 3, 5), 8)])])]), None).unwrap();
    assert_eq!((r.conflicts, r.removed), (1, 1));
    assert!(m.is_empty());
}

#[test]
fn look_alike_glyphs_with_two_labels_in_one_document_are_dropped() {
    let mut m = Memory::new();
    let d = lesson(1, vec![balance(vec![indic(vec![(instance(7, 3, 1), 3)]), indic(vec![(instance(7, 3, 2), 8)]), indic(vec![(instance(7, 5, 3), 5)])])]);
    let r = m.learn(&d, None).unwrap();
    assert_eq!(r.refused.get(&Refusal::InconsistentInDocument), Some(&2));
    assert_eq!(r.pending, 1);
    assert_eq!(m.conflicts, 0, "nothing stored was contradicted");
}

#[test]
fn eight_conflicts_pause_the_memory_until_forget() {
    let mut m = Memory::new();
    let mut n = 0;
    while !m.is_paused() {
        // Honest pending 3s, then a document calling the same shape 9.
        n += 1;
        m.learn(&lesson(2 * n, vec![balance(vec![indic(vec![(instance(n, 3, 0), 3)])])]), None).unwrap();
        let r = m.learn(&lesson(2 * n + 1, vec![balance(vec![indic(vec![(instance(n, 3, 1), 9)])])]), None).unwrap();
        assert_eq!(r.paused, m.conflicts == PAUSE_AFTER_CONFLICTS);
        assert!(n <= 8);
    }
    assert_eq!(m.conflicts, PAUSE_AFTER_CONFLICTS);
    assert_eq!(m.learn(&doc(99, 7, "0123", 1), None), Err(DocRefusal::Paused));
    // Paused: the stored exemplars stay, but nothing answers.
    let mut paused = confirmed();
    paused.conflicts = PAUSE_AFTER_CONFLICTS;
    assert!(paused.templates(Script::ArabicIndic).is_none());
    assert!(paused.recall().is_empty());
    assert!(paused.stats().paused);
    let reopened = open(&seal(&paused)).unwrap();
    assert!(reopened.is_paused(), "the pause survives a save");
    // Forget = a fresh memory.
    assert_eq!(seal(&Memory::new()), seal(&Memory::default()));
}

#[test]
fn crafted_reconciled_but_wrong_statements_stay_bounded() {
    // Poisoning (a): ten statements whose 3-shapes both readers and the arithmetic call 8.
    let mut m = Memory::new();
    for n in 0..10u64 {
        let cells = (0..20).map(|i| indic(vec![(instance(7, 3, n * 100 + i), 8)])).collect();
        let r = m.learn(&lesson(n, vec![balance(cells)]), None).unwrap();
        assert!(r.pending + r.activated <= 2 * PER_CLASS_PER_DOCUMENT, "{r:?}");
        assert!(r.pending <= PER_CLASS_PER_DOCUMENT);
    }
    let poisoned = class(&m, Script::ArabicIndic, '8').active.len();
    assert!(poisoned > 0 && poisoned <= 10 * PER_CLASS_PER_DOCUMENT, "harm is bounded by the quota: {poisoned}");
    // The harm is a suggestion, never a value: the API only reads. Honest documents then
    // quarantine it.
    let mut honest = 100;
    while !m.is_paused() && class(&m, Script::ArabicIndic, '8').active.len() + class(&m, Script::ArabicIndic, '8').pending.len() > 0 {
        let cells = (0..4).map(|i| indic(vec![(instance(7, 3, honest * 10 + i), 3)])).collect();
        m.learn(&lesson(honest, vec![balance(cells)]), None).unwrap();
        honest += 1;
        assert!(honest < 200);
    }
    assert!(m.is_paused(), "a poisoned memory meets conflicts and pauses itself (conflicts = {})", m.conflicts);
    assert!(m.recall().is_empty());
}

// ------------------------------------------------------------------ canonical order and format

/// Two documents with overlapping and distinct glyphs, a conflict and a within-document clash.
fn pair() -> (Lesson, Lesson) {
    let a = lesson(
        1,
        vec![balance(vec![
            indic(vec![(instance(7, 1, 1), 1), (instance(7, 2, 2), 2)]),
            indic(vec![(instance(7, 4, 3), 4)]),
            indic(vec![(instance(7, 6, 4), 6)]),
            cell(Script::Western, ocr(), vec![(instance(9, 5, 5), 5)]),
        ])],
    );
    let b = lesson(
        2,
        vec![balance(vec![
            indic(vec![(instance(7, 1, 11), 1)]),
            indic(vec![(instance(7, 4, 12), 7)]), // conflicts with a's 4
            cell(Script::ArabicIndic, Source::Typed, vec![(instance(7, 9, 13), 9)]),
            cell(Script::Western, ocr(), vec![(instance(9, 5, 14), 5), (instance(9, 0, 15), 0)]),
        ])],
    );
    (a, b)
}

#[test]
fn learning_order_leaves_no_trace() {
    let (a, b) = pair();
    let mut ab = Memory::new();
    ab.learn(&a, None).unwrap();
    ab.learn(&b, None).unwrap();
    let mut ba = Memory::new();
    ba.learn(&b, None).unwrap();
    ba.learn(&a, None).unwrap();
    assert!(ab.active_len() > 0 && ab.pending_len() > 0 && ab.conflicts > 0, "the case exercises every path");
    assert_eq!(seal(&ab), seal(&ba), "byte-identical files");
    // Shuffling cells and glyphs inside a document changes nothing either.
    let mut a2 = a.clone();
    a2.tables[0].cells.reverse();
    a2.tables[0].cells[3].glyphs.glyphs.reverse();
    let (mut x, mut y) = (Memory::new(), Memory::new());
    x.learn(&a, None).unwrap();
    y.learn(&a2, None).unwrap();
    assert_eq!(seal(&x), seal(&y));
}

#[test]
fn round_trip() {
    let (a, b) = pair();
    let mut m = Memory::new();
    m.learn(&a, None).unwrap();
    m.learn(&b, None).unwrap();
    let bytes = seal(&m);
    let back = open(&bytes).unwrap();
    assert_eq!(back, m);
    assert_eq!(seal(&back), bytes);
    assert_eq!(open(&seal(&Memory::new())).unwrap(), Memory::new());
    // The MAC covers exactly the body, i.e. the file without its `mac` field.
    let body = m.body();
    assert_eq!(&bytes[..body.len() - 1], &body[..body.len() - 1]);
    assert!(std::str::from_utf8(&bytes).unwrap().starts_with("{\"schema\":\"instaconvert/glyphmem@1\",\"feat\":\"cc-s20-geo4@1\",\"gen\":2,"));
}

#[test]
fn the_file_holds_no_identifiers() {
    let (a, b) = pair();
    let mut m = Memory::new();
    m.learn(&a, None).unwrap();
    m.learn(&b, None).unwrap();
    let v: serde_json::Value = serde_json::from_slice(&seal(&m)).unwrap();
    let mut keys = Vec::new();
    fn walk(prefix: &str, v: &serde_json::Value, keys: &mut Vec<String>) {
        match v {
            serde_json::Value::Object(o) => {
                for (k, x) in o {
                    // Class names are the digit vocabulary, nothing else.
                    let k = if prefix.ends_with(".classes") {
                        assert!(k.chars().count() == 1 && VOC.contains(&k.chars().next().unwrap()), "class key {k:?}");
                        "*"
                    } else {
                        k.as_str()
                    };
                    let p = format!("{prefix}.{k}");
                    keys.push(p.clone());
                    walk(&p, x, keys);
                }
            }
            serde_json::Value::String(s) => match prefix {
                ".schema" => assert_eq!(s, SCHEMA),
                ".feat" => assert_eq!(s, FEAT_VERSION),
                ".mac" => assert!(s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit())),
                _ => assert!(s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'+' || c == b'/' || c == b'='), "{prefix}: not base64"),
            },
            serde_json::Value::Number(_) => assert!([".gen", ".conflicts"].contains(&prefix), "{prefix}"),
            other => panic!("{prefix}: unexpected {other}"),
        }
    }
    walk("", &v, &mut keys);
    keys.sort();
    keys.dedup();
    let want: Vec<&str> = include_str!("../tests/glyphmem-v1.keys").lines().filter(|l| !l.is_empty()).collect();
    assert_eq!(keys, want, "the key set is frozen: a new key needs tests/glyphmem-v1.keys and a privacy review");
}

#[test]
fn tampering_is_refused() {
    // Poisoning (d).
    let m = confirmed();
    let good = seal(&m);
    assert!(open(&good).is_ok());
    let mut flipped = good.clone();
    let i = flipped.len() / 2;
    flipped[i] ^= 1;
    assert_eq!(open(&flipped).unwrap_err(), Rejected::BadMac);
    assert_eq!(Memory::open(&good, |_, _| false).unwrap_err(), Rejected::BadMac);
    assert_eq!(open(&good[..good.len() - 1]).unwrap_err(), Rejected::NoMac);
    assert_eq!(open(b"").unwrap_err(), Rejected::NoMac);
    assert_eq!(open(&m.body()).unwrap_err(), Rejected::NoMac, "an unsealed body");
    let upper = String::from_utf8(good.clone()).unwrap();
    let pos = upper.rfind("\"mac\":\"").unwrap() + 7;
    let upper = format!("{}{}", &upper[..pos], upper[pos..].to_uppercase());
    assert_eq!(open(upper.as_bytes()).unwrap_err(), Rejected::NoMac, "the mac is lowercase hex");
}

#[test]
fn bad_content_is_refused_even_with_a_valid_mac() {
    let m = confirmed();
    let reject = |b: Vec<u8>| open(&b).unwrap_err();
    assert_eq!(reject(edit_body(&m, |v| v["feat"] = "cc-s24-geo4@2".into())), Rejected::WrongFeat);
    assert_eq!(reject(edit_body(&m, |v| v["schema"] = "instaconvert/glyphmem@2".into())), Rejected::WrongSchema);
    for (what, b) in [
        ("top-level field", edit_body(&m, |v| v["cell"] = "t0/r1/amount".into())),
        ("class field", edit_body(&m, |v| v["scripts"]["arabic-indic"]["classes"]["3"]["doc"] = "x".into())),
        ("script", edit_body(&m, |v| v["scripts"]["latin"] = serde_json::json!({"classes": {}}))),
        ("missing field", edit_body(&m, |v| drop(v.as_object_mut().unwrap().remove("seen")))),
        ("type", edit_body(&m, |v| v["gen"] = "2".into())),
    ] {
        assert!(matches!(reject(b), Rejected::Malformed(_)), "{what}");
    }
    let cls = |f: fn(&mut serde_json::Value)| edit_body(&m, |v| f(&mut v["scripts"]["arabic-indic"]["classes"]["3"]));
    assert_eq!(reject(cls(|c| c["active"] = "AAAA".into())), Rejected::BadData("row length"));
    assert_eq!(reject(cls(|c| c["active"] = "A".into())), Rejected::BadData("base64"));
    assert_eq!(reject(cls(|c| c["pending_docs"] = "AQ==".into())), Rejected::BadData("pending_docs"));
    assert_eq!(
        reject(edit_body(&m, |v| v["scripts"]["western"]["classes"]["x"] = v["scripts"]["arabic-indic"]["classes"]["3"].clone())),
        Rejected::BadData("class")
    );
    assert_eq!(reject(edit_body(&m, |v| v["seen"] = "AAAA".into())), Rejected::BadData("seen"));
    let too_many = crate::b64::encode(&vec![0u8; (MAX_ACTIVE_PER_CLASS + 1) * ROW_BYTES]);
    assert_eq!(reject(edit_body(&m, |v| v["scripts"]["arabic-indic"]["classes"]["3"]["active"] = too_many.into())), Rejected::BadData("class size"));
}

#[test]
fn only_the_canonical_text_is_accepted() {
    let m = confirmed();
    let body = String::from_utf8(m.body()).unwrap();
    let reject = |s: String| open(&seal_body(s.as_bytes())).unwrap_err();
    assert_eq!(reject(body.replacen(",", ", ", 1)), Rejected::NotCanonical, "whitespace");
    assert!(matches!(reject(body.replacen("\"gen\":2", "\"gen\":2.0", 1)), Rejected::Malformed(_)), "a float counter");
    // Fields in another order.
    let mut v: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&body).unwrap();
    let schema = v.remove("schema").unwrap();
    v.insert("schema".into(), schema);
    assert_eq!(reject(serde_json::to_string(&v).unwrap()), Rejected::NotCanonical);
    // Rows out of order.
    let c = &m.classes[0][3];
    assert_ne!(c.active[0], c.active[1]);
    let swapped = crate::b64::encode(&c.active.iter().rev().flatten().copied().collect::<Vec<u8>>());
    assert_eq!(reject(body.replacen(&crate::b64::encode(&c.active.concat()), &swapped, 1)), Rejected::NotCanonical);
    // An empty class entry, a duplicate fingerprint.
    let empty = edit_body(&m, |v| v["scripts"]["western"]["classes"]["7"] = serde_json::json!({"active": "", "pending": "", "pending_docs": ""}));
    assert_eq!(open(&empty).unwrap_err(), Rejected::NotCanonical);
    let first = &m.seen.iter().next().unwrap()[..];
    let dup = crate::b64::encode(&[first, first].concat());
    assert_eq!(open(&edit_body(&m, |v| v["seen"] = dup.into())).unwrap_err(), Rejected::NotCanonical);
}

#[test]
fn the_file_stays_under_its_cap_when_full() {
    // Poisoning (e): a flood up to every limit.
    let mut m = Memory::new();
    let mut r = Rng::new(5);
    let mut row = || {
        let mut f = [0f32; D];
        for v in &mut f[..SHAPE] {
            *v = r.f();
        }
        quantize(&f)
    };
    for s in 0..2 {
        for c in 0..NCLASS {
            let mut active: Vec<Row> = (0..MAX_ACTIVE_PER_CLASS).map(|_| row()).collect();
            active.sort_unstable();
            m.classes[s][c].active = active;
        }
    }
    let mut pending: Vec<(Row, u8)> = (0..MAX_EXEMPLARS - m.active_len()).map(|i| (row(), i as u8)).collect();
    pending.sort_unstable();
    m.classes[0][0].pending = pending;
    m.seen = (0..MAX_SEEN as u64).map(|i| key(i).0).collect();
    m.generation = u64::MAX;
    m.conflicts = PAUSE_AFTER_CONFLICTS - 1;
    assert_eq!(m.len(), MAX_EXEMPLARS);
    let bytes = seal(&m);
    assert!(bytes.len() <= MAX_FILE_BYTES, "{} bytes", bytes.len());
    assert_eq!(open(&bytes).unwrap(), m);
    // One more exemplar than allowed is refused on read…
    let mut over = m.clone();
    over.classes[1][1].pending.push((row(), 0));
    assert_eq!(open(&seal(&over)).unwrap_err(), Rejected::BadData("exemplar count"));
    // …and learning keeps every limit.
    let t = std::time::Instant::now();
    for n in 0..3u64 {
        let cells = (0..PER_DOCUMENT as u64).map(|i| cell(Script::Western, ocr(), vec![(unique(9_000 + n * 100 + i), (i % NCLASS as u64) as u8)])).collect();
        m.learn(&lesson(1_000 + n, vec![balance(cells)]), None).unwrap();
        assert!(m.len() <= MAX_EXEMPLARS);
        assert!(m.seen.len() <= MAX_SEEN);
        assert!(m.classes.iter().flatten().all(|c| c.active.len() <= MAX_ACTIVE_PER_CLASS && c.pending.len() <= MAX_PENDING_PER_CLASS));
    }
    assert!(m.seen.contains(&key(1_002).0), "the newest fingerprint is kept");
    assert!(seal(&m).len() <= MAX_FILE_BYTES);
    eprintln!("3 lessons into a full memory: {:?}", t.elapsed());
    // Oversize bytes are refused before anything else.
    assert_eq!(open(&vec![b' '; MAX_FILE_BYTES + 1]).unwrap_err(), Rejected::TooLarge);
}

#[test]
fn stats_show_counts_only() {
    let mut m = confirmed();
    m.learn(&lesson(5, vec![balance(vec![cell(Script::Western, ocr(), vec![(instance(9, 7, 1), 7)])])]), None).unwrap();
    let s = m.stats();
    assert_eq!((s.active, s.pending, s.documents, s.conflicts, s.paused), (8, 1, 3, 0, false));
    assert_eq!(s.classes.len(), 5);
    assert!(s.classes.iter().any(|c| c.script == Script::ArabicIndic && c.glyph == '٣' && c.active == 2));
    assert!(s.classes.iter().any(|c| c.script == Script::Western && c.glyph == '7' && c.pending == 1));
    let json = serde_json::to_string(&s).unwrap();
    assert!(json.contains("\"script\":\"arabic-indic\""), "{json}");
}

// ------------------------------------------------------------------ recall and suggest

#[derive(Clone, Copy)]
enum Shape2 {
    Bar,
    Block,
    Ring,
    Ell,
}

/// A crop with one glyph per shape, left to right, on white.
fn blobs(shapes: &[Shape2]) -> Crop {
    let (cell_w, h) = (40u32, 50u32);
    let w = cell_w * shapes.len() as u32 + 20;
    let mut px = vec![255u8; (w * h) as usize];
    for (k, s) in shapes.iter().enumerate() {
        let x0 = 10 + cell_w * k as u32;
        for y in 10..40u32 {
            for x in 0..30u32 {
                let ink = match s {
                    Shape2::Bar => x < 6,
                    Shape2::Block => x < 26,
                    Shape2::Ring => x < 26 && (!(5..21).contains(&x) || !(15..35).contains(&y)),
                    Shape2::Ell => x < 6 || (y >= 34 && x < 26),
                };
                if ink {
                    px[((y * w) + x0 + x) as usize] = 0;
                }
            }
        }
    }
    Crop { w, h, px }
}

fn crop_doc(n: u64, crop: &Crop, text: &str) -> Lesson {
    lesson(n, vec![balance(vec![cell(Script::ArabicIndic, ocr(), CellGlyphs::from_crop(crop, text).unwrap().glyphs)])])
}

#[test]
fn suggest_reads_from_active_exemplars_only_and_never_far_glyphs() {
    let taught = blobs(&[Shape2::Bar, Shape2::Block, Shape2::Ring]);
    let mut m = Memory::new();
    m.learn(&crop_doc(1, &taught, "١٢٠"), None).unwrap();
    assert!(m.recall().suggest(Script::ArabicIndic, &taught).is_none(), "pending only: no vote");
    m.learn(&crop_doc(2, &taught, "120"), None).unwrap();
    let recall = m.recall();
    let s = recall.suggest(Script::ArabicIndic, &blobs(&[Shape2::Ring, Shape2::Bar, Shape2::Block])).unwrap();
    assert_eq!(s.raw, "٠١٢");
    assert!(s.distance <= VOTE_DISTANCE && s.p_min > 0.0);
    let read = s.read();
    assert_eq!((read.reader.as_str(), read.raw.as_str()), (TAG, "٠١٢"));
    assert!(read.alts.is_empty());
    // An unseen shape anywhere in the cell: no suggestion at all.
    assert!(recall.suggest(Script::ArabicIndic, &blobs(&[Shape2::Bar, Shape2::Ell])).is_none());
    assert!(recall.suggest(Script::ArabicIndic, &Crop { w: 40, h: 40, px: vec![255; 1600] }).is_none(), "no ink");
    assert!(recall.suggest(Script::Western, &taught).is_none(), "the other script has its own memory");
    let t = recall.templates(Script::ArabicIndic).unwrap();
    assert!(suggest(t, Script::ArabicIndic, &taught, 0.05).is_some_and(|s| s.distance < 0.05), "the taught crop itself is at (quantization) distance ~0");
    assert!(suggest(t, Script::ArabicIndic, &blobs(&[Shape2::Ell]), 0.05).is_none());
    assert!(suggest(t, Script::ArabicIndic, &blobs(&[Shape2::Ell]), f32::NAN).is_none());
    assert!(suggest(t, Script::ArabicIndic, &blobs(&[Shape2::Ell]), -1.0).is_none());
    assert_eq!(suggest(t, Script::Western, &taught, VOTE_DISTANCE).unwrap().raw, "120", "Western output for Western script");
}

#[test]
fn templates_are_the_active_rows_dequantized() {
    let m = confirmed();
    let t = m.templates(Script::ArabicIndic).unwrap();
    let mut want: Vec<(u8, Row)> = Vec::new();
    for (l, c) in m.classes[0].iter().enumerate() {
        want.extend(c.active.iter().map(|r| (l as u8, *r)));
    }
    assert_eq!(t.len(), want.len());
    for (i, (l, r)) in want.iter().enumerate() {
        assert_eq!(t.y[i], *l);
        assert_eq!(t.x[i], dequantize(r));
        assert_eq!(t.norms[i], t.x[i].iter().map(|v| v * v).sum::<f32>());
    }
    assert_eq!(t.used, 0);
}

/// IndicB's features changed? Then FEAT_VERSION must change too (stored rows would no longer be
/// comparable). This pins the features of a fixed synthetic crop.
#[test]
fn feat_version_tracks_indic_b_features() {
    let f = glyph_features(&blobs(&[Shape2::Bar, Shape2::Block, Shape2::Ring, Shape2::Ell]));
    assert_eq!(f.len(), 4);
    let bytes: Vec<u8> = f.iter().flat_map(quantize).collect();
    let digest = toy_mac(&bytes);
    assert_eq!(
        digest[..8],
        PINNED_FEATURES,
        "IndicB's components()/feats() changed: bump FEAT_VERSION (old files are then dropped) and re-pin {:?}",
        &digest[..8]
    );
}

const PINNED_FEATURES: [u8; 8] = [169, 124, 113, 140, 100, 25, 13, 124];

// ------------------------------------------------------------------ real fonts (skipped without them)

fn font_file(name: &str) -> Option<PathBuf> {
    ["/usr/share/fonts/truetype/dejavu", "/usr/share/fonts/truetype/noto", "C:\\Windows\\Fonts"]
        .iter()
        .map(|d| PathBuf::from(d).join(name))
        .find(|p| p.is_file())
}

/// Quantizing exemplars must leave font-template kNN results unchanged on ≥ 99.9 % of glyphs.
#[test]
fn quantization_keeps_knn_results() {
    let fonts = engine_indic_digits::template_fonts();
    let held = ["DejaVuSans.ttf", "DejaVuSans-Bold.ttf"].iter().filter_map(|f| font_file(f)).collect::<Vec<_>>();
    if fonts.is_empty() || held.is_empty() {
        eprintln!("SKIPPED quantization_keeps_knn_results: no template or held-out fonts on this machine");
        return;
    }
    let t = Templates::build(&fonts, 150, 7);
    let mut q = Templates::default();
    for (x, y) in t.x.iter().zip(&t.y) {
        q.push(dequantize(&quantize(x)), *y);
    }
    let probe = Templates::build(&held, 120, 11);
    let same = probe.x.iter().filter(|f| t.classify(f).0 == q.classify(&dequantize(&quantize(f))).0).count();
    let share = same as f64 / probe.len() as f64;
    eprintln!("quantization parity: {same}/{} = {share:.5} ({} templates)", probe.len(), t.len());
    assert!(probe.len() > 500);
    assert!(share >= 0.999, "{share}");
}

/// Rendered digits: statements in one font teach the memory; every suggestion it then makes,
/// in that font or another, is right. With the provisional τ_q/τ_d few glyphs are confirmed and
/// most cells get no suggestion: coverage is the step-0 spike's question, not this test's.
#[test]
fn rendered_digits_end_to_end() {
    use ab_glyph::FontVec;
    let (Some(dv), Some(other)) = (font_file("DejaVuSans.ttf"), font_file("NotoKufiArabic-Bold.ttf")) else {
        eprintln!("SKIPPED rendered_digits_end_to_end: fonts missing");
        return;
    };
    let load = |p: &PathBuf| FontVec::try_from_vec(std::fs::read(p).unwrap()).unwrap();
    let (dv, other) = (load(&dv), load(&other));
    let crop = |f: &FontVec, size: f32, text: &str| {
        let img = engine_indic_digits::render::render(f, size, &engine_indic_digits::indic_string(text));
        Crop { w: img.width(), h: img.height(), px: img.into_raw() }
    };
    let taught = ["1,234.50", "5,678.90", "9,012.34", "2,468.13", "7,531.86", "3,021.45", "8,642.97", "6,170.28"];
    let mut m = Memory::new();
    // The last statement repeats the first one's balance, so every glyph of it is confirmed.
    for (n, text) in taught.iter().chain([&taught[0]]).enumerate() {
        let g = CellGlyphs::from_crop(&crop(&dv, 32.0, text), text).unwrap();
        m.learn(&lesson(n as u64, vec![balance(vec![cell(Script::ArabicIndic, ocr(), g.glyphs)])]), None).unwrap();
    }
    assert!(m.active_len() >= 10, "{:?}", m.stats());
    let recall = m.recall();
    // A number made only of digits the memory has confirmed.
    let known: String = ('0'..='9').filter(|d| !class(&m, Script::ArabicIndic, *d).active.is_empty()).collect();
    assert!(known.len() >= 2, "{known}");
    let (mut right, mut none) = (0, 0);
    let probes = taught.iter().map(|t| (&dv, 32.0, t.to_string())).chain([(&dv, 32.0, known.clone()), (&dv, 32.0, known.chars().rev().collect())]);
    for (f, size, text) in probes.chain(["4,321.09", "1,111.11", "0.50", known.as_str()].map(|t| (&other, 40.0, t.to_string()))) {
        match recall.suggest(Script::ArabicIndic, &crop(f, size, &text)) {
            Some(s) => {
                assert_eq!(s.raw, engine_indic_digits::indic_string(&text), "a wrong suggestion");
                right += 1;
            }
            None => none += 1,
        }
    }
    eprintln!("rendered: known {known}, {:?}; {right} right suggestions, {none} cells without one", m.stats());
    let first = recall.suggest(Script::ArabicIndic, &crop(&dv, 32.0, taught[0])).unwrap();
    assert_eq!(first.raw, engine_indic_digits::indic_string(taught[0]));
    assert!(right > 0);
}
