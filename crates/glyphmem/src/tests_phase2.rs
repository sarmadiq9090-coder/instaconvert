//! Phase-2 tests: R2 (settle only to A's exact text, never a third value), R3 (τ_d, local
//! quorum, share, margin; pending never votes), R5 (page competence), the rules' validity, and
//! the combined kNN's agreement with IndicB's own vote.
//!
//! The crops are synthetic blobs whose IndicB features this file reads back; font templates and
//! memory exemplars are placed at chosen squared distances from those features, so each rule is
//! tested at its own threshold.

use engine_indic_digits::Templates;
use engine_indic_digits::render::Rng;
use ocr_common::Crop;

use crate::phase2::{MIN_COMPETENCE_GLYPHS, near, vote};
use crate::row::{D, Feat, SHAPE};
use crate::tests::{Shape2, balance, blobs, cell, lesson, ocr};
use crate::*;

fn feat(s: Shape2) -> Feat {
    let f = glyph_features(&blobs(&[s]));
    assert_eq!(f.len(), 1);
    f[0]
}

/// `f` moved so that its squared distance to `f` is `d2`; `k` picks the coordinate, so copies
/// with different `k` are distinct rows.
fn at(f: &Feat, d2: f32, k: usize) -> Feat {
    let mut g = *f;
    g[SHAPE + k % 4] += d2.sqrt();
    g
}

fn rows(t: &mut Templates, f: &Feat, d2: f32, label: u8, n: usize) {
    for k in 0..n {
        t.push(at(f, d2, k), label);
    }
}

/// IndicB-like font templates: Bar = 1, Block = 2, Ring = 0 exactly; the Ell glyph is read as 7
/// (5 rows at squared distance `ell7`).
fn font(ell7: f32) -> Templates {
    let mut t = Templates::default();
    rows(&mut t, &feat(Shape2::Bar), 0.0, 1, 5);
    rows(&mut t, &feat(Shape2::Block), 0.0, 2, 5);
    rows(&mut t, &feat(Shape2::Ring), 0.0, 0, 5);
    rows(&mut t, &feat(Shape2::Ell), ell7, 7, 5);
    t
}

/// A memory that knows the Ell glyph as 4: `n` rows at squared distance `d`.
fn memory(d: f32, n: usize) -> Templates {
    let mut t = Templates::default();
    rows(&mut t, &feat(Shape2::Ell), d, 4, n);
    t
}

/// The cell under test: Bar, Ell, Block. A reads ١٤٢; B0 (the fonts) reads ١٧٢.
fn cell_crop() -> Crop {
    blobs(&[Shape2::Bar, Shape2::Ell, Shape2::Block])
}
const A: &str = "١٤٢";
const B0: &str = "١٧٢";

fn rules() -> Rules {
    Rules::arabic_indic()
}

fn tau_d() -> f32 {
    rules().tau_d
}

#[test]
fn the_test_shapes_are_far_apart_and_position_free() {
    let shapes = [Shape2::Bar, Shape2::Block, Shape2::Ring, Shape2::Ell];
    for (i, a) in shapes.iter().enumerate() {
        for b in &shapes[i + 1..] {
            let d: f32 = feat(*a).iter().zip(feat(*b).iter()).map(|(x, y)| (x - y) * (x - y)).sum();
            assert!(d > 4.0 * tau_d(), "{a:?}/{b:?}: {d}");
        }
    }
    // A glyph's features do not depend on its neighbours in the cell.
    assert_eq!(glyph_features(&cell_crop()), vec![feat(Shape2::Bar), feat(Shape2::Ell), feat(Shape2::Block)]);
    assert_eq!(engine_indic_digits::read_knn(&font(20.0), &cell_crop()).raw, B0);
}

#[test]
fn with_an_empty_memory_the_combined_vote_is_indic_b_s_own() {
    // The same K, distance formula and tie rule as `Templates::classify`.
    let mut r = Rng::new(3);
    let mut t = Templates::default();
    let mut rand = || {
        let mut f = [0f32; D];
        for v in &mut f[..SHAPE] {
            *v = r.f();
        }
        f
    };
    for i in 0..300 {
        t.push(rand(), (i % 14) as u8);
    }
    // Duplicated rows force ties.
    for i in 0..20 {
        let f = t.x[i];
        t.push(f, ((i + 3) % 14) as u8);
    }
    let empty = Templates::default();
    for i in 0..200 {
        let f = if i < 20 { t.x[i] } else { rand() };
        let (p, share, _) = t.classify(&f);
        let n = near(&t, &empty, &f);
        assert_eq!(vote(&n.best), (p, share), "probe {i}");
        assert!(n.best.iter().all(|b| !b.2));
        // Templates split between the two sets vote as the concatenation.
        let part = |r: std::ops::Range<usize>| Templates { x: t.x[r.clone()].to_vec(), norms: t.norms[r.clone()].to_vec(), y: t.y[r].to_vec(), used: 0 };
        assert_eq!(vote(&near(&part(0..150), &part(150..t.len()), &f).best), (p, share), "split probe {i}");
    }
}

// ------------------------------------------------------------------ R2

#[test]
fn memory_settles_a_disagreement_to_a_s_exact_text() {
    let (f, m) = (font(20.0), memory(0.5, 5));
    let s = settle(&rules(), &f, &m, &cell_crop(), A, B0).expect("settled");
    assert_eq!(s.read.raw, A);
    assert_eq!(s.read.reader, MEM_READ_TAG);
    assert!(s.read.alts.is_empty(), "never an alternative value");
    assert_eq!(s.changed, 1);
    assert!(s.read.p_min >= crate::phase2::MIN_SHARE);
    assert!(MEM_READ_TAG.contains(MEM_READ_MARK), "a settled read is recognised as a memory read (R7)");
}

#[test]
fn memory_never_creates_a_third_value() {
    let f = font(20.0);
    // The memory reads the Ell as 9, A says 4: B_mem would be a third value. Discarded.
    let mut nine = Templates::default();
    rows(&mut nine, &feat(Shape2::Ell), 0.5, 9, 5);
    assert_eq!(
        engine_indic_digits::read_knn(
            &{
                let mut both = f.clone();
                for (x, y) in nine.x.iter().zip(&nine.y) {
                    both.push(*x, *y);
                }
                both
            },
            &cell_crop()
        )
        .raw,
        "١٩٢",
        "the memory does change the glyph"
    );
    assert!(settle(&rules(), &f, &nine, &cell_crop(), A, B0).is_none());
    // A differs from B_mem somewhere the memory did not touch: no partial agreement.
    let m = memory(0.5, 5);
    assert!(settle(&rules(), &f, &m, &cell_crop(), "١٤٣", B0).is_none());
    // Character for character, separators included: other scripts, extra or missing glyphs.
    for a in ["142", "١٤٢٫", "١٤", "١٤٢ ", "", "١٫٤٢"] {
        assert!(settle(&rules(), &f, &m, &cell_crop(), a, B0).is_none(), "{a:?}");
    }
}

#[test]
fn memory_acts_only_on_an_open_disagreement_with_b0() {
    let (f, m) = (font(20.0), memory(0.5, 5));
    // A = B: nothing to settle (the memory never touches an agreement).
    assert!(settle(&rules(), &f, &m, &cell_crop(), B0, B0).is_none());
    // The worker's B is not what the parent's fonts read: different font lists, no action.
    assert!(settle(&rules(), &f, &m, &cell_crop(), A, "١٨٢").is_none());
    // Without fonts or without memory nothing is read.
    assert!(settle(&rules(), &Templates::default(), &m, &cell_crop(), A, B0).is_none());
    assert!(settle(&rules(), &f, &Templates::default(), &cell_crop(), A, B0).is_none());
    assert!(settle(&rules(), &f, &m, &Crop { w: 40, h: 40, px: vec![255; 1600] }, A, B0).is_none(), "no ink");
}

// ------------------------------------------------------------------ R3

#[test]
fn a_changed_glyph_must_be_within_tau_d_of_the_memory() {
    let td = tau_d();
    assert_eq!(td, 9.68);
    let f = font(60.0);
    assert!(settle(&rules(), &f, &memory(td * 0.95, 5), &cell_crop(), A, B0).is_some(), "just inside");
    assert!(settle(&rules(), &f, &memory(td * 1.05, 5), &cell_crop(), A, B0).is_none(), "just outside");
    // Ablation (council S4): no τ_d.
    let free = Rules { tau_d: f32::INFINITY, ..rules() };
    assert!(settle(&free, &f, &memory(td * 1.05, 5), &cell_crop(), A, B0).is_some());
}

#[test]
fn a_changed_glyph_needs_two_memory_neighbours_within_tau_d() {
    // Fonts: two 4-rows close by, three 7-rows a bit farther, so B0 reads 7 (3 of 5).
    let ell = feat(Shape2::Ell);
    let mut f = font(15.0);
    rows(&mut f, &ell, 1.0, 4, 2);
    assert_eq!(engine_indic_digits::read_knn(&f, &cell_crop()).raw, B0);
    // Memory: one 4 inside τ_d, one outside. Combined: mem 4, font 4, font 4, mem 4, font 7:
    // share 0.8, margin fine, but only one memory neighbour within τ_d.
    let mut m = Templates::default();
    m.push(at(&ell, 0.5, 0), 4);
    m.push(at(&ell, 12.0, 1), 4);
    let n = near(&f, &m, &ell);
    assert_eq!(vote(&n.best), (4, 0.8));
    assert!(settle(&rules(), &f, &m, &cell_crop(), A, B0).is_none(), "local quorum");
    assert!(settle(&Rules { min_memory_neighbours: 1, ..rules() }, &f, &m, &cell_crop(), A, B0).is_some(), "ablation");
    // The second memory 4 inside τ_d: quorum met.
    let mut m2 = Templates::default();
    m2.push(at(&ell, 0.5, 0), 4);
    m2.push(at(&ell, 9.0, 1), 4);
    assert!(settle(&rules(), &f, &m2, &cell_crop(), A, B0).is_some());
}

#[test]
fn a_changed_glyph_needs_a_vote_share_of_at_least_0_8() {
    let f = font(15.0);
    // 3 memory 4s + 2 font 7s: share 0.6.
    assert!(settle(&rules(), &f, &memory(0.5, 3), &cell_crop(), A, B0).is_none());
    assert!(settle(&Rules { min_share: 0.6, ..rules() }, &f, &memory(0.5, 3), &cell_crop(), A, B0).is_some(), "ablation");
    // 4 memory 4s: share 0.8.
    assert!(settle(&rules(), &f, &memory(0.5, 4), &cell_crop(), A, B0).is_some());
}

#[test]
fn a_changed_glyph_needs_a_margin_over_every_other_class() {
    let mu = rules().mu;
    assert_eq!(mu, 2.0);
    // Memory 4s at 4.0: any other class must be at least 8.0 away.
    assert!(settle(&rules(), &font(7.5), &memory(4.0, 5), &cell_crop(), A, B0).is_none(), "font 7s too close");
    assert!(settle(&rules(), &font(8.5), &memory(4.0, 5), &cell_crop(), A, B0).is_some());
    // The other class may be a memory exemplar too.
    let mut m = memory(4.0, 5);
    m.push(at(&feat(Shape2::Ell), 6.0, 2), 9);
    assert_eq!(vote(&near(&font(40.0), &m, &feat(Shape2::Ell)).best).0, 4);
    assert!(settle(&rules(), &font(40.0), &m, &cell_crop(), A, B0).is_none(), "a memory 9 within the margin");
    // Always strictly farther, whatever μ: a 9 exactly as near as the 4s.
    let mut tie = Templates::default();
    for _ in 0..5 {
        tie.push(at(&feat(Shape2::Ell), 4.0, 0), 4);
    }
    tie.push(at(&feat(Shape2::Ell), 4.0, 0), 9);
    assert!(settle(&Rules { mu: 0.0, ..rules() }, &font(40.0), &tie, &cell_crop(), A, B0).is_none());
}

#[test]
fn every_changed_glyph_is_gated_and_one_failure_keeps_b0() {
    // Two Ell glyphs, both read 7 by the fonts and 4 by the memory: ١٤٤.
    let crop = blobs(&[Shape2::Bar, Shape2::Ell, Shape2::Ell]);
    let f = font(20.0);
    let b0 = engine_indic_digits::read_knn(&f, &crop).raw;
    assert_eq!(b0, "١٧٧");
    let s = settle(&rules(), &f, &memory(0.5, 5), &crop, "١٤٤", &b0).unwrap();
    assert_eq!(s.changed, 2);
    // A says ١٤٧: B_mem (١٤٤) is not A's text. Nothing.
    assert!(settle(&rules(), &f, &memory(0.5, 5), &crop, "١٤٧", &b0).is_none());
}

#[test]
fn invalid_rules_settle_nothing() {
    let (f, m) = (font(20.0), memory(0.5, 5));
    for r in [
        Rules { tau_d: f32::NAN, ..rules() },
        Rules { tau_d: -1.0, ..rules() },
        Rules { mu: f32::NAN, ..rules() },
        Rules { mu: -1.0, ..rules() },
        Rules { min_share: f32::NAN, ..rules() },
    ] {
        assert!(settle(&r, &f, &m, &cell_crop(), A, B0).is_none(), "{r:?}");
        assert!(!competence(&r, &m, std::iter::empty()).passed);
    }
    assert_eq!(Rules::default(), rules());
}

// ------------------------------------------------------------------ pending never votes; real memory

/// Memory learned from reviewed documents (not hand-placed rows).
fn learned(docs: &[(&Crop, &str)]) -> Memory {
    let mut m = Memory::new();
    for (n, (crop, text)) in docs.iter().enumerate() {
        let g = CellGlyphs::from_crop(crop, text).unwrap();
        m.learn(&lesson(n as u64, vec![balance(vec![cell(Script::ArabicIndic, ocr(), g.glyphs)])]), None).unwrap();
    }
    m
}

#[test]
fn a_real_memory_settles_only_with_active_exemplars() {
    let ell = blobs(&[Shape2::Ell]);
    // Fonts: two 4-rows close by and the 7-rows farther, so B0 reads 7 (3 of 5), as in the
    // quorum test; two active memory 4s then tip the vote to 4 with share 0.8.
    let mut f = font(15.0);
    rows(&mut f, &feat(Shape2::Ell), 1.0, 4, 2);
    assert_eq!(engine_indic_digits::read_knn(&f, &cell_crop()).raw, B0);
    // One reviewed statement: pending only, never votes.
    let one = learned(&[(&ell, "٤")]);
    assert_eq!((one.active_len(), one.pending_len()), (0, 1));
    assert!(one.templates(Script::ArabicIndic).is_none());
    // A second, different statement confirms: two active 4s at ~0.
    let two = learned(&[(&ell, "٤"), (&ell, "4")]);
    assert_eq!(two.active_len(), 2);
    let m = two.templates(Script::ArabicIndic).unwrap();
    let s = settle(&rules(), &f, &m, &cell_crop(), A, B0).unwrap();
    assert_eq!(s.read.raw, A);
    // Paused: no templates, so nothing.
    let mut paused = two.clone();
    paused.conflicts = PAUSE_AFTER_CONFLICTS;
    assert!(paused.templates(Script::ArabicIndic).is_none());
}

// ------------------------------------------------------------------ R5

/// The page's A = B0 cells: `n` cells of Bar, Block, Ring printed ١٢٠.
fn agreed(n: usize) -> Vec<(Crop, String)> {
    (0..n).map(|_| (blobs(&[Shape2::Bar, Shape2::Block, Shape2::Ring]), "١٢٠".to_string())).collect()
}

fn refs(v: &[(Crop, String)]) -> impl Iterator<Item = (&Crop, &str)> {
    v.iter().map(|(c, t)| (c, t.as_str()))
}

/// A memory that knows Bar, Block and Ring (0.2 away, 3 rows each) and the Ell as 4.
fn page_memory() -> Templates {
    let mut m = memory(0.5, 5);
    rows(&mut m, &feat(Shape2::Bar), 0.2, 1, 3);
    rows(&mut m, &feat(Shape2::Block), 0.2, 2, 3);
    rows(&mut m, &feat(Shape2::Ring), 0.2, 0, 3);
    m
}

#[test]
fn competence_needs_eight_glyphs_with_a_say_and_no_contradiction() {
    assert_eq!(MIN_COMPETENCE_GLYPHS, 8);
    let m = page_memory();
    let c = competence(&rules(), &m, refs(&agreed(3)));
    assert_eq!(c, Competence { say: 9, contradicted: 0, passed: true });
    let c = competence(&rules(), &m, refs(&agreed(2)));
    assert_eq!((c.say, c.passed), (6, false), "too few glyphs to judge the memory on");
    // One contradicted glyph anywhere on the page: off for the page.
    let mut cells = agreed(5);
    cells[4].1 = "١٢٣".into(); // the ring agreed as 3, the memory reads 0
    let c = competence(&rules(), &m, refs(&cells));
    assert_eq!((c.say, c.contradicted, c.passed), (15, 1, false));
    // Separators and whitespace are labels like any other; Western-printed text maps the same.
    let c = competence(&rules(), &m, [(&agreed(1)[0].0, " 1 2 0 ")].into_iter().chain(refs(&agreed(2))));
    assert!(c.passed);
}

#[test]
fn glyphs_the_memory_has_not_seen_give_no_say() {
    // A new font: the page's glyphs are all farther than τ_d from the memory.
    let mut far = Templates::default();
    rows(&mut far, &feat(Shape2::Bar), tau_d() * 1.5, 1, 3);
    rows(&mut far, &feat(Shape2::Block), tau_d() * 1.5, 2, 3);
    rows(&mut far, &feat(Shape2::Ring), tau_d() * 1.5, 0, 3);
    let c = competence(&rules(), &far, refs(&agreed(10)));
    assert_eq!((c.say, c.contradicted, c.passed), (0, 0, false));
    // Cells whose glyphs do not match their text one-to-one are skipped, not judged.
    let bad = vec![(blobs(&[Shape2::Bar, Shape2::Block]), "١٢٠".to_string()), (blobs(&[Shape2::Bar]), "x".to_string())];
    assert_eq!(competence(&rules(), &page_memory(), refs(&bad)).say, 0);
    assert_eq!(competence(&rules(), &Templates::default(), refs(&agreed(10))), Competence::default(), "empty memory");
}

#[test]
fn a_page_settles_only_after_passing_competence() {
    let f = font(20.0);
    let m = page_memory();
    let good = agreed(3);
    let page = Page::new(&f, &m, refs(&good));
    assert!(page.competence().passed);
    assert_eq!(page.settle(&cell_crop(), A, B0).unwrap().read.raw, A);
    // Same memory and cell, but a page where the memory contradicts an agreed cell.
    let mut bad = agreed(3);
    bad[0].1 = "١٢٣".into();
    let page = Page::new(&f, &m, refs(&bad));
    assert!(!page.competence().passed);
    assert!(settle(&rules(), &f, &m, &cell_crop(), A, B0).is_some(), "the cell alone would settle");
    assert!(page.settle(&cell_crop(), A, B0).is_none(), "R5 keeps the memory off for the page");
    // A page with no agreed cells (a short statement) gets no memory.
    assert!(Page::new(&f, &m, std::iter::empty()).settle(&cell_crop(), A, B0).is_none());
    // Ablation: the rules travel with the page.
    let lax = Rules { min_competence_glyphs: 0, ..rules() };
    assert!(Page::with_rules(lax, &f, &m, std::iter::empty()).settle(&cell_crop(), A, B0).is_some());
}

// ------------------------------------------------------------------ rendered fonts (skipped without them)

/// Real font templates (B0) and a memory taught by reviewed statements in a held-out font: the
/// memory may settle a cell to A's text when A is right, and must never settle it when A is
/// wrong (that would be a new shared error, the one thing phase 2 must not create).
#[test]
fn rendered_memory_never_agrees_with_a_wrong_reader_a() {
    use ab_glyph::FontVec;
    let fonts = engine_indic_digits::template_fonts();
    let held =
        ["/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "C:\\Windows\\Fonts\\DejaVuSans.ttf"].into_iter().find(|p| std::path::Path::new(p).is_file());
    let (false, Some(held)) = (fonts.is_empty(), held) else {
        eprintln!("SKIPPED rendered_memory_never_agrees_with_a_wrong_reader_a: fonts missing");
        return;
    };
    // Fewer strings than the product (2,500) keep this test quick in the debug profile.
    let font = Templates::build(&fonts, 50, 7);
    let dv = FontVec::try_from_vec(std::fs::read(held).unwrap()).unwrap();
    let crop = |size: f32, text: &str| {
        let img = engine_indic_digits::render::render(&dv, size, &engine_indic_digits::indic_string(text));
        Crop { w: img.width(), h: img.height(), px: img.into_raw() }
    };
    let taught = ["1,234.50", "5,678.90", "9,012.34", "2,468.13", "7,531.86", "3,021.45", "8,642.97", "6,170.28"];
    let mut m = Memory::new();
    let mut n = 0;
    for size in [30.0, 32.0, 34.0] {
        for text in taught.iter().chain(taught.iter()) {
            let g = CellGlyphs::from_crop(&crop(size, text), text).unwrap();
            m.learn(&lesson(n, vec![balance(vec![cell(Script::ArabicIndic, ocr(), g.glyphs)])]), None).unwrap();
            n += 1;
        }
    }
    let mem = m.templates(Script::ArabicIndic).unwrap();
    let probes = ["4,321.09", "1,111.11", "0.50", "7,777.70", "90,815.62", "3,333.33", "56,402.18", "8,080.08"];
    let (mut settled, mut checked) = (0, 0);
    for size in [31.0, 32.0, 33.0] {
        let agreed: Vec<(Crop, String)> = taught.iter().map(|t| (crop(size, t), engine_indic_digits::indic_string(t))).collect();
        let page = Page::new(&font, &mem, agreed.iter().map(|(c, t)| (c, t.as_str())));
        for text in probes {
            let c = crop(size, text);
            let truth = engine_indic_digits::indic_string(text);
            let b0 = engine_indic_digits::read_knn(&font, &c).raw;
            if b0 != truth
                && let Some(s) = page.settle(&c, &truth, &b0)
            {
                assert_eq!(s.read.raw, truth);
                settled += 1;
            }
            // Every wrong A that differs from the truth in one character (one size: debug-profile time).
            if size != 32.0 || probes[4..].contains(&text) {
                continue;
            }
            let chars: Vec<char> = truth.chars().collect();
            for i in 0..chars.len() {
                for alt in "٠١٢٣٤٥٦٧٨٩٬٫".chars().filter(|a| *a != chars[i]) {
                    let mut wrong = chars.clone();
                    wrong[i] = alt;
                    let wrong: String = wrong.into_iter().collect();
                    if wrong != b0 {
                        assert!(
                            settle(&Rules::arabic_indic(), &font, &mem, &c, &wrong, &b0).is_none(),
                            "{text}@{size}: settled to a wrong A {wrong} (B0 {b0})"
                        );
                        checked += 1;
                    }
                }
            }
        }
        eprintln!("size {size}: competence {:?}", page.competence());
    }
    eprintln!("rendered phase 2: {settled} cells settled to the true A; {checked} wrong-A cases, none settled");
    assert!(checked > 250, "{checked}");
}
