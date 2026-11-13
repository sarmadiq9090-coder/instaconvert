//! Unit tests: the trust rule (with R7), table fingerprints and rescans, every limit, poisoning
//! cases, the file format and its strict reader, the counters, canonical order, the size cap,
//! the calibration table, `Templates` conversion and the suggest-only read. Phase 2 (R2, R3, R5)
//! is in `tests_phase2.rs`.

use std::path::PathBuf;

use engine_indic_digits::render::Rng;
use engine_indic_digits::{Templates, VOC};
use model::{Money, Shape};
use ocr_common::Crop;

use crate::NCLASS;
use crate::memory::Class;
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

pub(crate) fn ocr() -> Source {
    Source::Ocr { a_equals_b0: true, a_equals_recorded_b: true, b_reader: engine_indic_digits::KNN_TAG.into(), strict_format: true, ever_error_flagged: false }
}

pub(crate) fn cell(script: Script, source: Source, g: Vec<(Feat, u8)>) -> CellLesson {
    CellLesson { script, source, glyphs: glyphs(g) }
}

fn indic(g: Vec<(Feat, u8)>) -> CellLesson {
    cell(Script::ArabicIndic, ocr(), g)
}

fn zero() -> Option<Money> {
    Some(Money { minor: 0, scale: 2 })
}

/// A reconciled running-balance table. Its key is set by [`lesson`].
pub(crate) fn balance(cells: Vec<CellLesson>) -> TableLesson {
    TableLesson { key: TableKey([0; 8]), shape: Shape::Balance, difference: zero(), every_row_checked: true, opening_and_closing: true, cells }
}

/// A stand-in for the caller's keyed fingerprint: distinct for distinct `n`.
fn key(n: u64) -> TableKey {
    TableKey((n.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x5555).to_le_bytes())
}

/// Document `n`: table `i` gets the fingerprint `key(16 n + i)` (a distinct statement each).
pub(crate) fn lesson(n: u64, mut tables: Vec<TableLesson>) -> Lesson {
    for (i, t) in tables.iter_mut().enumerate() {
        t.key = key(16 * n + i as u64);
    }
    Lesson { open_flags: 0, tables }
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

/// [`ocr`] with some fields changed: (a = b0, a = recorded b, b reader, strict format, ever flagged).
fn with(f: impl FnOnce(&mut (bool, bool, String, bool, bool))) -> Source {
    let mut s = (true, true, engine_indic_digits::KNN_TAG.to_string(), true, false);
    f(&mut s);
    Source::Ocr { a_equals_b0: s.0, a_equals_recorded_b: s.1, b_reader: s.2, strict_format: s.3, ever_error_flagged: s.4 }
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
        (with(|s| s.0 = false), Some(Refusal::ReadsDisagree)),
        (with(|s| s.1 = false), Some(Refusal::ReadsDisagree)),
        (with(|s| (s.0, s.1) = (false, false)), Some(Refusal::ReadsDisagree)),
        (with(|s| s.3 = false), Some(Refusal::BadFormat)),
        (with(|s| s.4 = true), Some(Refusal::EverFlagged)),
        // R7: a B read the memory settled never teaches, even when A agrees with it.
        (with(|s| s.2 = MEM_READ_TAG.into()), Some(Refusal::MemoryRead)),
        (with(|s| s.2 = "indic-knn+pcmem@2".into()), Some(Refusal::MemoryRead)),
        (with(|s| s.2 = String::new()), Some(Refusal::UnknownReader)),
        (Source::Accepted { suggested_by: TAG.into() }, Some(Refusal::MemorySuggestion)),
        (Source::Accepted { suggested_by: "pc-memory@v2".into() }, Some(Refusal::MemorySuggestion)),
        (Source::Accepted { suggested_by: MEM_READ_TAG.into() }, Some(Refusal::MemorySuggestion)),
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
    // An accepted (non-memory) suggestion is judged by the fonts: the one place M4 still guards.
    let accepted = Source::Accepted { suggested_by: "page-templates@v1".into() };
    let r = m.learn(&lesson(3, vec![balance(vec![cell(Script::ArabicIndic, accepted, vec![(instance(7, 3, 98), 8)])])]), Some(&font)).unwrap();
    assert_eq!(r.refused.get(&Refusal::FontContradicts), Some(&1));
}

#[test]
fn western_glyphs_are_never_learned() {
    // Council C.1/C.3: Western learning is off; its object in the file stays empty.
    assert!(!calibration(Script::Western).learning);
    let mut m = Memory::new();
    for (n, src) in [ocr(), Source::Typed, Source::Accepted { suggested_by: "balance".into() }].into_iter().enumerate() {
        let r = m.learn(&lesson(n as u64, vec![balance(vec![cell(Script::Western, src, vec![(instance(9, 5, n as u64), 5)])])]), None).unwrap();
        assert_eq!(r.refused.get(&Refusal::ScriptNotLearned), Some(&1));
    }
    assert!(m.is_empty());
    assert!(m.seen.is_empty(), "nothing kept, so no fingerprint either");
    assert!(m.recall().templates(Script::Western).is_none());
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
fn fifty_rescans_of_one_statement_activate_nothing() {
    // Council C.2 / S6: a rescan has new pixels (new bytes) but the same reviewed values, so the
    // same content fingerprint; it is refused and cannot confirm its own pending exemplars.
    let mut m = Memory::new();
    m.learn(&doc(1, 7, "0123456789", 1), None).unwrap();
    let after_first = m.clone();
    for i in 0..50 {
        let mut d = doc(100 + i, 7, "0123456789", 2 + i); // new noise every time
        d.tables[0].key = key(16);
        assert_eq!(m.learn(&d, None), Err(DocRefusal::Duplicate));
    }
    assert_eq!(m, after_first);
    assert_eq!(m.active_len(), 0, "nothing activated");
    // A different statement in the same font does confirm.
    m.learn(&doc(2, 7, "0123456789", 77), None).unwrap();
    assert_eq!(m.active_len(), 20);
}

#[test]
fn duplicates_are_refused_per_table() {
    let mut m = Memory::new();
    m.learn(&doc(1, 7, "0123", 1), None).unwrap();
    // A document with the old statement re-scanned and a new one: only the new table teaches,
    // and the rescan's glyphs are counted as duplicates.
    let mut d = lesson(5, vec![balance(doc(0, 7, "0123", 2).tables.remove(0).cells), balance(doc(0, 7, "45", 3).tables.remove(0).cells)]);
    d.tables[0].key = key(16);
    let r = m.learn(&d, None).unwrap();
    assert_eq!(r.refused.get(&Refusal::Duplicate), Some(&4));
    assert_eq!((r.activated, r.pending), (0, 2), "the rescan confirmed nothing");
    assert!(m.seen.contains(&key(16 * 5 + 1).0));
    // Tables that could never teach do not make a document "new": a learned statement plus a
    // totals-only table is still a duplicate.
    let mut again = doc(9, 7, "0123", 4);
    again.tables[0].key = key(16);
    again.tables.push(TableLesson { shape: Shape::TotalsOnly, ..balance(vec![]) });
    assert_eq!(m.learn(&again, None), Err(DocRefusal::Duplicate));
    // A document with no teaching table at all is not a duplicate: it just teaches nothing.
    let totals = lesson(10, vec![TableLesson { shape: Shape::TotalsOnly, ..balance(vec![]) }]);
    assert_eq!(m.learn(&totals, None).unwrap().pending, 0);
}

#[test]
fn two_tables_of_one_document_cannot_confirm_each_other() {
    // Confirmation needs a later learn call: within one document, matches are only made against
    // what the memory held before it.
    let mut m = Memory::new();
    let d = lesson(1, vec![balance(doc(0, 7, "0123", 1).tables.remove(0).cells), balance(doc(0, 7, "0123", 2).tables.remove(0).cells)]);
    let r = m.learn(&d, None).unwrap();
    assert_eq!((r.activated, m.active_len()), (0, 0));
    assert_eq!(m.seen.len(), 2);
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
    // Poisoning (c): one document repeated 50 times, same bytes.
    let mut m = Memory::new();
    m.learn(&doc(1, 7, "0123456789", 1), None).unwrap();
    let after_first = m.clone();
    for _ in 0..50 {
        assert_eq!(m.learn(&doc(1, 7, "0123456789", 1), None), Err(DocRefusal::Duplicate));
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

    // Every class, 6 distinct glyphs each: 84 offered, 32 kept.
    let mut m = Memory::new();
    let mut cells = Vec::new();
    for l in 0..NCLASS as u8 {
        for k in 0..6u64 {
            cells.push(indic(vec![(unique(10 * u64::from(l) + k), l)]));
        }
    }
    let r = m.learn(&lesson(2, vec![balance(cells)]), None).unwrap();
    assert_eq!(r.pending, PER_DOCUMENT);
    assert_eq!(r.refused.get(&Refusal::OverQuota), Some(&(NCLASS * 6 - PER_DOCUMENT)));
    assert!(m.classes.iter().flatten().all(|c| c.pending.len() <= PER_CLASS_PER_DOCUMENT));
    // Round-robin: the first rounds reach every class before any class gets a third.
    let per: Vec<usize> = m.classes[0].iter().map(|c| c.pending.len()).collect();
    assert_eq!((per.iter().min(), per.iter().max()), (Some(&2), Some(&3)));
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
            indic(vec![(instance(7, 5, 5), 5)]),
        ])],
    );
    let b = lesson(
        2,
        vec![balance(vec![
            indic(vec![(instance(7, 1, 11), 1)]),
            indic(vec![(instance(7, 4, 12), 7)]), // conflicts with a's 4
            cell(Script::ArabicIndic, Source::Typed, vec![(instance(7, 9, 13), 9)]),
            indic(vec![(instance(7, 5, 14), 5), (instance(7, 0, 15), 0)]),
            cell(Script::Western, ocr(), vec![(instance(9, 5, 14), 5)]),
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
    m.record_shadow(&Shadow { would_resolve: 3, would_resolve_overturned: 1, competence_pass: 2, competence_fail: 5 });
    m.record_overturn();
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
            serde_json::Value::Number(_) => assert!([".gen", ".conflicts", ".overturns"].contains(&prefix) || prefix.starts_with(".shadow."), "{prefix}"),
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
    assert!(matches!(reject(cls(|c| c["pending_docs"] = "".into())), Rejected::Malformed(_)), "the dropped field is now unknown");
    assert_eq!(
        reject(edit_body(&m, |v| v["scripts"]["arabic-indic"]["classes"]["x"] = v["scripts"]["arabic-indic"]["classes"]["3"].clone())),
        Rejected::BadData("class")
    );
    assert_eq!(
        reject(edit_body(&m, |v| v["scripts"]["western"]["classes"]["3"] = v["scripts"]["arabic-indic"]["classes"]["3"].clone())),
        Rejected::BadData("script not learned"),
        "Western exemplars in a file: refused while Western learning is off"
    );
    for (what, b) in [
        ("missing shadow", edit_body(&m, |v| drop(v.as_object_mut().unwrap().remove("shadow")))),
        ("missing overturns", edit_body(&m, |v| drop(v.as_object_mut().unwrap().remove("overturns")))),
        ("shadow field", edit_body(&m, |v| v["shadow"]["cells"] = 1.into())),
        ("negative counter", edit_body(&m, |v| v["shadow"]["would_resolve"] = (-1).into())),
    ] {
        assert!(matches!(reject(b), Rejected::Malformed(_)), "{what}");
    }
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
    let empty = edit_body(&m, |v| v["scripts"]["arabic-indic"]["classes"]["7"] = serde_json::json!({"active": "", "pending": ""}));
    assert_eq!(open(&empty).unwrap_err(), Rejected::NotCanonical);
    let first = &m.seen.iter().next().unwrap()[..];
    let dup = crate::b64::encode(&[first, first].concat());
    assert_eq!(open(&edit_body(&m, |v| v["seen"] = dup.into())).unwrap_err(), Rejected::NotCanonical);
}

/// The largest memory the format allows: every class full, every counter at its maximum,
/// `seen` full.
fn worst_case() -> Memory {
    let mut m = Memory::new();
    let mut r = Rng::new(5);
    let mut row = || {
        let mut f = [0f32; D];
        for v in &mut f[..SHAPE] {
            *v = r.f();
        }
        quantize(&f)
    };
    for c in 0..NCLASS {
        let mut active: Vec<Row> = (0..MAX_ACTIVE_PER_CLASS).map(|_| row()).collect();
        let mut pending: Vec<Row> = (0..MAX_PENDING_PER_CLASS).map(|_| row()).collect();
        active.sort_unstable();
        pending.sort_unstable();
        m.classes[0][c] = Class { active, pending };
    }
    m.seen = (0..MAX_SEEN as u64).map(|i| key(i).0).collect();
    m.generation = u64::MAX;
    m.conflicts = u32::MAX;
    m.overturns = u64::MAX;
    m.shadow = Shadow { would_resolve: u64::MAX, would_resolve_overturned: u64::MAX, competence_pass: u64::MAX, competence_fail: u64::MAX };
    m
}

#[test]
fn the_worst_case_file_is_exactly_the_computed_size_and_under_3_mib() {
    let m = worst_case();
    assert_eq!(m.len(), MAX_EXEMPLARS);
    let bytes = seal(&m);
    assert_eq!(bytes.len(), WORST_CASE_SEALED_BYTES, "the compile-time bound is the real worst case");
    assert!(bytes.len() <= MAX_SEALED_BYTES && MAX_SEALED_BYTES == 3 * 1024 * 1024, "{} bytes", bytes.len());
    eprintln!("worst-case sealed file: {} bytes ({:.3} MiB)", bytes.len(), bytes.len() as f64 / 1_048_576.0);
    assert_eq!(open(&bytes).unwrap(), m);
}

#[test]
fn the_file_stays_under_its_cap_when_full() {
    // Poisoning (e): a flood up to every limit.
    let mut m = worst_case();
    m.conflicts = PAUSE_AFTER_CONFLICTS - 1;
    // One more exemplar than a class allows is refused on read…
    let mut over = m.clone();
    over.classes[0][1].pending.push(quantize(&unique(1)));
    over.classes[0][1].pending.sort_unstable();
    assert_eq!(open(&seal(&over)).unwrap_err(), Rejected::BadData("class size"));
    // …so is a seen ring over its cap…
    let mut over = m.clone();
    over.seen.insert([0xff; 8]);
    assert_eq!(open(&seal(&over)).unwrap_err(), Rejected::BadData("seen"));
    // …and learning keeps every limit, in bounded time.
    let mut worst = std::time::Duration::ZERO;
    for n in 0..3u64 {
        let cells = (0..PER_DOCUMENT as u64).map(|i| indic(vec![(unique(9_000 + n * 100 + i), (i % NCLASS as u64) as u8)])).collect();
        let t = std::time::Instant::now();
        m.learn(&lesson(1_000 + n, vec![balance(cells)]), None).unwrap();
        worst = worst.max(t.elapsed());
        assert!(m.len() <= MAX_EXEMPLARS);
        assert!(m.seen.len() <= MAX_SEEN);
        assert!(m.classes.iter().flatten().all(|c| c.active.len() <= MAX_ACTIVE_PER_CLASS && c.pending.len() <= MAX_PENDING_PER_CLASS));
    }
    assert!(m.seen.contains(&key(16 * 1_002).0), "the newest fingerprint is kept");
    assert!(seal(&m).len() <= WORST_CASE_SEALED_BYTES);
    eprintln!("worst learn into a full memory: {worst:?}");
    // Oversize bytes are refused before anything else.
    assert_eq!(open(&vec![b' '; MAX_FILE_BYTES + 1]).unwrap_err(), Rejected::TooLarge);
}

#[test]
fn stats_show_counts_only() {
    let mut m = confirmed();
    m.learn(&lesson(5, vec![balance(vec![indic(vec![(instance(9, 7, 1), 7)])])]), None).unwrap();
    m.record_shadow(&Shadow { would_resolve: 4, would_resolve_overturned: 0, competence_pass: 3, competence_fail: 1 });
    let s = m.stats();
    assert_eq!((s.active, s.pending, s.tables, s.conflicts, s.paused, s.overturns, s.phase2), (8, 1, 3, 0, false, 0, PHASE2));
    assert_eq!((s.shadow.would_resolve, s.shadow.competence_pass, s.shadow.competence_fail), (4, 3, 1));
    assert_eq!(s.classes.len(), 5);
    assert!(s.classes.iter().any(|c| c.script == Script::ArabicIndic && c.glyph == '٣' && c.active == 2));
    assert!(s.classes.iter().any(|c| c.script == Script::ArabicIndic && c.glyph == '٧' && c.pending == 1));
    let json = serde_json::to_string(&s).unwrap();
    assert!(json.contains("\"script\":\"arabic-indic\""), "{json}");
}

// ------------------------------------------------------------------ recall and suggest

#[derive(Clone, Copy, Debug)]
pub(crate) enum Shape2 {
    Bar,
    Block,
    Ring,
    Ell,
}

/// A crop with one glyph per shape, left to right, on white.
pub(crate) fn blobs(shapes: &[Shape2]) -> Crop {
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
    assert!(s.distance <= calibration(Script::ArabicIndic).vote_distance() && s.p_min > 0.0);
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
    assert_eq!(suggest(t, Script::Western, &taught, 1.0).unwrap().raw, "120", "Western output for Western script");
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
    // Statements printed at a few sizes: each glyph shape recurs across statements, so every
    // class gets enough active exemplars for a K = 5 vote. (Two per class, as one font size
    // gives, never outvote the neighbouring classes; the read then abstains.)
    let mut n = 0;
    for size in [30.0, 32.0, 34.0] {
        for text in taught.iter().chain(taught.iter()) {
            let g = CellGlyphs::from_crop(&crop(&dv, size, text), text).unwrap();
            m.learn(&lesson(n, vec![balance(vec![cell(Script::ArabicIndic, ocr(), g.glyphs)])]), None).unwrap();
            n += 1;
        }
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

// ------------------------------------------------------------------ table fingerprints

fn amt(minor: i128, scale: u8) -> Option<Money> {
    Some(Money { minor, scale })
}

fn statement() -> TableContent {
    TableContent {
        shape: Shape::Balance,
        exponent: 3,
        opening: amt(1_000_000, 3),
        closing: amt(1_250_500, 3),
        rows: vec![[None, amt(250_500, 3), amt(1_250_500, 3)]],
    }
}

#[test]
fn the_fingerprint_message_is_pinned() {
    let m = statement().message().unwrap();
    let hex: String = m.iter().map(|b| format!("{b:02x}")).collect();
    // "glyphmem-fp@1" ‖ shape 0 ‖ exponent 3 ‖ 1, opening ‖ 1, closing ‖ 1 row (u64) ‖ no debit ‖ 1, credit ‖ 1, balance
    // (amounts as i128 LE in minor units). Computed independently; changing it changes every key.
    let want = [
        "676c7970686d656d2d6670403100030140420f0000000000000000000000000001c41413000000000000000000000000",
        "000100000000000000000184d2030000000000000000000000000001c4141300000000000000000000000000",
    ]
    .concat();
    assert_eq!(hex, want);
    assert_eq!(m.len(), 13 + 2 + 17 + 17 + 8 + 1 + 17 + 17);
    assert!(m.starts_with(teach::FINGERPRINT_DOMAIN));
}

#[test]
fn the_same_reviewed_values_give_the_same_message_and_any_change_another() {
    let base = statement();
    // A rescan or another DPI gives the same reviewed values; trailing zeros of another scale too.
    let mut rescaled = base.clone();
    rescaled.opening = amt(1_000, 0);
    rescaled.rows[0][1] = amt(25_050, 2);
    assert_eq!(rescaled.message(), base.message());
    let changed: Vec<(&str, TableContent)> = vec![
        ("shape", TableContent { shape: Shape::TotalsOnly, ..base.clone() }),
        (
            "exponent",
            TableContent {
                exponent: 2,
                opening: amt(100_000, 2),
                closing: amt(125_050, 2),
                rows: vec![[None, amt(25_050, 2), amt(125_050, 2)]],
                ..base.clone()
            },
        ),
        ("opening", TableContent { opening: amt(1_000_001, 3), ..base.clone() }),
        ("no opening", TableContent { opening: None, ..base.clone() }),
        ("zero opening", TableContent { opening: amt(0, 3), ..base.clone() }),
        ("closing", TableContent { closing: amt(1_250_501, 3), ..base.clone() }),
        ("debit for credit", TableContent { rows: vec![[amt(250_500, 3), None, amt(1_250_500, 3)]], ..base.clone() }),
        ("one more row", TableContent { rows: vec![base.rows[0], [None, None, amt(1_250_500, 3)]], ..base.clone() }),
        ("no rows", TableContent { rows: vec![], ..base.clone() }),
        ("negative", TableContent { closing: amt(-1_250_500, 3), ..base.clone() }),
    ];
    let mut all = vec![base.message().unwrap()];
    for (what, c) in changed {
        let m = c.message().unwrap();
        assert!(!all.contains(&m), "{what}: collides");
        all.push(m);
    }
    // Two rows swapped are another statement.
    let two = TableContent { rows: vec![[amt(1, 3), None, amt(2, 3)], [None, amt(3, 3), amt(4, 3)]], ..base.clone() };
    let mut swapped = two.clone();
    swapped.rows.reverse();
    assert_ne!(two.message(), swapped.message());
}

#[test]
fn amounts_that_do_not_fit_the_exponent_cannot_be_fingerprinted() {
    let mut c = statement();
    c.rows[0][0] = amt(12_345, 4); // 1.2345 at exponent 3
    assert_eq!(c.message(), None);
    c.rows[0][0] = amt(i128::MAX, 0); // overflows at exponent 3
    assert_eq!(c.message(), None);
    c.rows[0][0] = amt(1, 255);
    assert_eq!(c.message(), None);
    c.rows[0][0] = amt(12_340, 4);
    assert!(c.message().is_some());
}

#[test]
fn a_table_key_is_the_first_eight_bytes_of_the_mac() {
    let mac: [u8; 32] = std::array::from_fn(|i| i as u8);
    assert_eq!(TableKey::from_mac(&mac), TableKey([0, 1, 2, 3, 4, 5, 6, 7]));
}

#[test]
fn seen_keeps_at_most_512_table_fingerprints() {
    let mut m = Memory::new();
    for n in 0..(MAX_SEEN as u64 + 40) {
        m.learn(&lesson(n, vec![balance(vec![indic(vec![(unique(n), 3)])])]), None).unwrap();
        assert!(m.seen.len() <= MAX_SEEN);
        assert!(m.seen.contains(&key(16 * n).0), "the newest table is always kept");
    }
    assert_eq!(m.seen.len(), MAX_SEEN);
    assert_eq!(open(&seal(&m)).unwrap(), m);
}

// ------------------------------------------------------------------ counters

#[test]
fn shadow_and_overturn_counters_round_trip_and_saturate() {
    let mut m = confirmed();
    let gen0 = m.generation;
    m.record_shadow(&Shadow::default());
    assert_eq!(m.generation, gen0, "nothing to record: no write");
    let d = Shadow { would_resolve: 5, would_resolve_overturned: 1, competence_pass: 2, competence_fail: 7 };
    m.record_shadow(&d);
    m.record_shadow(&d);
    assert_eq!(m.shadow(), Shadow { would_resolve: 10, would_resolve_overturned: 2, competence_pass: 4, competence_fail: 14 });
    assert_eq!(m.generation, gen0 + 2);
    let back = open(&seal(&m)).unwrap();
    assert_eq!(back.shadow(), m.shadow());
    m.shadow.would_resolve = u64::MAX - 1;
    m.record_shadow(&d);
    assert_eq!(m.shadow.would_resolve, u64::MAX);
    m.overturns = u64::MAX;
    m.record_overturn();
    assert_eq!(m.overturns(), u64::MAX);
    // Forget zeroes everything.
    assert_eq!(Memory::new().shadow(), Shadow::default());
    assert_eq!(Memory::new().overturns(), 0);
}

#[test]
fn the_first_overturn_turns_phase_2_off_until_forget() {
    let mut m = confirmed();
    assert!(m.phase2_live_with(true));
    assert!(!m.phase2_live_with(false), "the PHASE2 const is the global switch");
    assert_eq!(m.phase2_live(), PHASE2);
    m.record_overturn();
    assert!(!m.phase2_live_with(true), "R9b");
    assert!(!open(&seal(&m)).unwrap().phase2_live_with(true), "the overturn survives a save");
    // Learning and shadow counts go on.
    assert!(m.learn(&doc(50, 7, "456", 1), None).is_ok());
    m.record_shadow(&Shadow { competence_fail: 1, ..Shadow::default() });
    assert!(m.templates(Script::ArabicIndic).is_some(), "shadow mode still has templates");
    // A paused memory is never live.
    let mut p = confirmed();
    p.conflicts = PAUSE_AFTER_CONFLICTS;
    assert!(!p.phase2_live_with(true));
    assert!(Memory::new().phase2_live_with(true), "Forget = a fresh memory");
}

// ------------------------------------------------------------------ calibration

#[test]
fn calibration_table_follows_the_council_rules() {
    for (i, c) in CALIBRATION.iter().enumerate() {
        assert_eq!(c.script.idx(), i);
        assert!(c.near_duplicate > 0.0 && c.same_p99 > 0.0 && c.other_p01 > 0.0 && c.mu >= 1.0);
        // τ_d = min(p99 same, 0.5 × p01 other).
        assert_eq!(c.vote_distance(), c.same_p99.min(0.5 * c.other_p01));
        // τ_q sits inside the gap between classes.
        assert!(c.near_duplicate <= 0.5 * c.other_p01 && c.near_duplicate < c.vote_distance());
        // A script learns only if its calibration separates the classes (council F5).
        if c.learning {
            assert!(c.same_p99 < c.other_p01, "{:?}", c.script);
        }
    }
    let indic = calibration(Script::ArabicIndic);
    assert_eq!((indic.near_duplicate, indic.vote_distance(), indic.mu), (0.326, 9.68, 2.0));
    let west = calibration(Script::Western);
    assert_eq!((west.near_duplicate, west.same_p99, west.other_p01), (2.67, 25.0, 24.9));
    assert!(!west.learning, "Western does not separate: 25.0 ≥ 24.9");
}

/// The constants must match what the calibration run wrote (`bench/memory/calib.json`).
#[test]
fn calibration_matches_bench_memory_calib_json() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../bench/memory/calib.json");
    let Ok(text) = std::fs::read_to_string(&path) else {
        assert!(std::env::var_os("GLYPHMEM_REQUIRE_CALIB").is_none(), "GLYPHMEM_REQUIRE_CALIB is set but {} is missing", path.display());
        eprintln!("SKIPPED calibration_matches_bench_memory_calib_json: {} not present yet", path.display());
        return;
    };
    let v: serde_json::Value = serde_json::from_str(&text).expect("calib.json is JSON");
    let v = v.get("calibration").unwrap_or(&v);
    // The table holds the file's values rounded to 3 significant digits.
    let close = |a: f32, b: f64| (f64::from(a) - b).abs() <= 0.005 * b.abs() + 1e-9;
    for c in &CALIBRATION {
        let name = match c.script {
            Script::ArabicIndic => "arabic_indic",
            Script::Western => "western",
        };
        let s = &v[name];
        let num = |x: &serde_json::Value, what: &str| x.as_f64().unwrap_or_else(|| panic!("calib.json: {name}.{what} missing"));
        let tau_q = num(&s["tau_q"], "tau_q");
        let p99 = num(&s["same_p10_p50_p90_p99"][3], "same_p10_p50_p90_p99[3]");
        let p01 = num(&s["other_p01_p10_p50"][0], "other_p01_p10_p50[0]");
        let mu = s.get("mu").map_or(2.0, |m| num(m, "mu"));
        assert!(close(c.near_duplicate, tau_q), "{name}: τ_q {} vs calib.json {tau_q}", c.near_duplicate);
        assert!(close(c.same_p99, p99), "{name}: p99 same {} vs calib.json {p99}", c.same_p99);
        assert!(close(c.other_p01, p01), "{name}: p01 other {} vs calib.json {p01}", c.other_p01);
        assert!(close(c.vote_distance(), p99.min(0.5 * p01)), "{name}: τ_d");
        assert!(close(c.mu, mu), "{name}: μ {} vs calib.json {mu}", c.mu);
    }
}

#[test]
fn suggest_abstains_when_the_vote_names_a_far_class() {
    // Two 5s right at the glyph, three 4s far away: the kNN vote says 4, but no 4 is within τ_d.
    let probe = blobs(&[Shape2::Ell]);
    let f = glyph_features(&probe)[0];
    let mut t = Templates::default();
    for k in 0..2 {
        let mut g = f;
        g[SHAPE + k] += 0.01;
        t.push(g, 5);
    }
    for k in 0..3 {
        let mut g = f;
        g[SHAPE + k] += 7.5; // 56.25 away
        t.push(g, 4);
    }
    assert_eq!(t.classify(&f).0, 4);
    let tau = calibration(Script::ArabicIndic).vote_distance();
    assert!(suggest(&t, Script::ArabicIndic, &probe, tau).is_none());
    assert_eq!(suggest(&t, Script::ArabicIndic, &probe, 60.0).unwrap().raw, "٤", "only a far cut-off lets the vote through");
}
