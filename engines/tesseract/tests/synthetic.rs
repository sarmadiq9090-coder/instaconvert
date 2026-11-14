//! Tesseract on synthetic crops (rendered with the Indic reader's tools, scan-degraded), through
//! the `model::Engine` trait, against known truth. The traineddata: the pinned tessdata_best files
//! when they are in a model folder (e.g. `INSTACONVERT_MODELS_DIR`), else the distribution's
//! tessdata (`INSTACONVERT_TESSDATA_TEST_DIR`, default /usr/share/tesseract-ocr/5/tessdata) handed
//! over as bytes. Skips (passes) when the library or the files are not here. Synthetic data only.

use std::path::PathBuf;
use std::time::Instant;

use ab_glyph::FontVec;
use engine_indic_digits::indic_string;
use engine_indic_digits::render::{Rng, degrade, rand_string, render};
use engine_tesseract::{Reader, TessEngine, Usage};
use model::{CellJob, Digits, Engine, Gray, Hints, PageInput, Read, Role, Slot};
use ocr_common::Crop;

fn tessdata(lang: &str) -> Option<Vec<u8>> {
    let dir = std::env::var_os("INSTACONVERT_TESSDATA_TEST_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/usr/share/tesseract-ocr/5/tessdata"));
    std::fs::read(dir.join(format!("{lang}.traineddata"))).ok()
}

/// `(eng, ara)` readers, leaked so engines on them live for the test.
fn readers() -> Option<(&'static Reader, &'static Reader)> {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        if std::env::var_os("OMP_THREAD_LIMIT").is_none() {
            // SAFETY: before the library (and its OpenMP) loads, under a `Once`: the other tests
            // wait here, and nothing else in this test binary reads the environment from C.
            unsafe { std::env::set_var("OMP_THREAD_LIMIT", "1") };
        }
    });
    if let Err(e) = engine_tesseract::capi::api() {
        eprintln!("skip: {e}");
        return None;
    }
    if engine_tesseract::ENG.available() && engine_tesseract::ARA.available() {
        eprintln!("tessdata: pinned tessdata_best 4.1.0");
        return Some((&engine_tesseract::ENG, &engine_tesseract::ARA));
    }
    let (Some(eng), Some(ara)) = (tessdata("eng"), tessdata("ara")) else {
        eprintln!("skip: no eng/ara traineddata");
        return None;
    };
    let leak = |r: Reader| -> &'static Reader { Box::leak(Box::new(r)) };
    eprintln!("tessdata: the distribution's files");
    Some((leak(Reader::from_bytes(eng, "eng", "tesseract5-eng@test")), leak(Reader::from_bytes(ara, "ara", "tesseract5-ara@test"))))
}

/// CPU seconds used by this process so far (Linux; every thread, OpenMP's included).
fn cpu_s() -> Option<f64> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    let f: Vec<&str> = stat.rsplit_once(") ")?.1.split(' ').collect();
    Some((f.get(11)?.parse::<f64>().ok()? + f.get(12)?.parse::<f64>().ok()?) / 100.0)
}

fn font(rel: &str) -> Option<FontVec> {
    let dir = std::env::var("INSTACONVERT_FONT_DIR").unwrap_or_else(|_| "/usr/share/fonts/truetype".into());
    FontVec::try_from_vec(std::fs::read(format!("{}/{rel}", dir.trim_end_matches(['/', '\\']))).ok()?).ok()
}

/// Tight to the ink plus 3 px of original pixels, as the pipeline cuts a cell.
fn tight(img: &image::GrayImage) -> Option<Crop> {
    let (w, h) = img.dimensions();
    let ink: Vec<(u32, u32)> = img.enumerate_pixels().filter(|p| p.2.0[0] < 128).map(|p| (p.0, p.1)).collect();
    let (x0, x1) = (ink.iter().map(|p| p.0).min()?.saturating_sub(3), (ink.iter().map(|p| p.0).max()? + 4).min(w));
    let (y0, y1) = (ink.iter().map(|p| p.1).min()?.saturating_sub(3), (ink.iter().map(|p| p.1).max()? + 4).min(h));
    let c = image::imageops::crop_imm(img, x0, y0, x1 - x0, y1 - y0).to_image();
    Some(Crop { w: c.width(), h: c.height(), px: c.into_raw() })
}

/// Crops stacked into one page image (white between them), with a cell job per crop.
fn page(crops: &[Crop], role: Role) -> (Vec<u8>, u32, u32, Vec<CellJob>) {
    let w = crops.iter().map(|c| c.w).max().unwrap_or(1) + 20;
    let h: u32 = crops.iter().map(|c| c.h + 10).sum::<u32>() + 10;
    let mut px = vec![255u8; (w * h) as usize];
    let (mut y, mut jobs) = (10, Vec::new());
    for (i, c) in crops.iter().enumerate() {
        for r in 0..c.h {
            let d = ((y + r) * w + 10) as usize;
            px[d..d + c.w as usize].copy_from_slice(&c.px[(r * c.w) as usize..((r + 1) * c.w) as usize]);
        }
        jobs.push(CellJob { idx: i, bbox: [10, y, c.w, c.h], role });
        y += c.h + 10;
    }
    (px, w, h, jobs)
}

fn run(e: &dyn Engine, crops: &[Crop], role: Role, digits: Digits) -> Result<Vec<Read>, String> {
    let (px, w, h, jobs) = page(crops, role);
    let input = PageInput { page: 0, dpi: 300, image: Some(Gray { w, h, px: &px }), chars: &[], cells: &jobs };
    let mut sink: Vec<(usize, Read)> = Vec::new();
    e.read(&input, &Hints { digits }, &mut sink)?;
    sink.sort_by_key(|x| x.0);
    Ok(sink.into_iter().map(|x| x.1).collect())
}

fn engine(r: (&'static Reader, &'static Reader), numbers: bool) -> TessEngine<'static> {
    TessEngine { id: "tesseract-test", slot: Slot::NumB, numbers, western: r.0, arabic: r.1 }
}

const SAMPLES: &[&str] = &["1,234.50", "16,035.25", "14/11/2024", "673,000.00", "35.13", "7", "-12,500", "10,146,821.12", "(2,400.00)", "0.75"];

#[test]
fn western_numbers_against_truth() {
    let Some(r) = readers() else { return };
    let e = engine(r, true);
    // Held-out fonts: none of them is a template or training font of the other readers.
    let fonts: Vec<FontVec> =
        ["dejavu/DejaVuSans.ttf", "liberation/LiberationSerif-Regular.ttf", "liberation/LiberationSans-Bold.ttf"].iter().filter_map(|f| font(f)).collect();
    if fonts.is_empty() {
        eprintln!("skip: no fonts");
        return;
    }
    let mut rng = Rng::new(53);
    let mut truth: Vec<String> = SAMPLES.iter().map(|s| s.to_string()).collect();
    truth.extend((0..30).map(|_| rand_string(&mut rng)));
    for (degraded, need) in [(false, 0.95), (true, 0.85)] {
        let mut crops = Vec::new();
        for (i, s) in truth.iter().enumerate() {
            let img = render(&fonts[i % fonts.len()], [28.0, 36.0, 44.0][i % 3], s);
            let img = if degraded { degrade(&img, &mut rng) } else { img };
            crops.push(tight(&img).unwrap());
        }
        let _ = run(&e, &crops[..1], Role::Amount, Digits::Western);
        let (t, c0) = (Instant::now(), cpu_s());
        let reads = run(&e, &crops, Role::Amount, Digits::Western).unwrap();
        let ms = t.elapsed().as_secs_f64() * 1000.0 / crops.len() as f64;
        let cpu = cpu_s().zip(c0).map_or(f64::NAN, |(a, b)| (a - b) * 1000.0 / crops.len() as f64);
        let ok = reads.iter().zip(&truth).filter(|(r, s)| r.raw == **s).count();
        for (r, s) in reads.iter().zip(&truth).filter(|(r, s)| r.raw != **s) {
            eprintln!("  miss {s:?} -> {:?} p={:.2} alts={:?}", r.raw, r.p_min, r.alts);
        }
        let api = engine_tesseract::capi::api().unwrap();
        eprintln!(
            "western degraded={degraded}: {ok}/{} exact, {ms:.1} ms/cell wall, {cpu:.1} ms/cell CPU (Tesseract {}, OpenMP: {}, OMP_THREAD_LIMIT={:?})",
            truth.len(),
            api.version(),
            api.openmp,
            std::env::var("OMP_THREAD_LIMIT").ok()
        );
        assert!(ok as f64 >= need * truth.len() as f64, "{ok}/{}", truth.len());
        for r in &reads {
            assert!(r.raw.chars().all(|c| "0123456789,./-() ".contains(c)), "only the whitelist: {:?}", r.raw);
            assert!((0.0..=1.0).contains(&r.p_min));
            assert_eq!(r.reader, e.western.tag);
        }
        // A right read is confident; misses are what the ensemble vote is for.
        let right: Vec<f32> = reads.iter().zip(&truth).filter(|(r, s)| r.raw == **s).map(|(r, _)| r.p_min).collect();
        assert!(right.iter().sum::<f32>() / right.len() as f32 > 0.8);
    }
}

#[test]
fn indic_numbers_are_refused_by_a_model_that_cannot_print_them() {
    let Some(r) = readers() else { return };
    let e = engine(r, true);
    let Some(f) = font("dejavu/DejaVuSans.ttf") else { return };
    let crops: Vec<Crop> = SAMPLES.iter().map(|s| tight(&render(&f, 40.0, &indic_string(s))).unwrap()).collect();
    if r.1.reads_indic() {
        // A model with ٠-٩ (e.g. a future fine-tune): its reads keep the Arabic-Indic script.
        let reads = run(&e, &crops, Role::Amount, Digits::Indic).unwrap();
        let ok = reads.iter().zip(SAMPLES).filter(|(r, s)| r.raw == indic_string(s)).count();
        eprintln!("indic: {ok}/{} exact", SAMPLES.len());
        assert!(reads.iter().all(|r| !r.raw.chars().any(|c| c.is_ascii_digit())), "no Western digits in an Indic read");
        return;
    }
    // tessdata 4.1.0 ara: refused, nothing pushed.
    let (px, w, h, jobs) = page(&crops, Role::Amount);
    let input = PageInput { page: 0, dpi: 300, image: Some(Gray { w, h, px: &px }), chars: &[], cells: &jobs };
    let mut sink: Vec<(usize, Read)> = Vec::new();
    assert!(e.read(&input, &Hints { digits: Digits::Indic }, &mut sink).is_err());
    assert!(sink.is_empty());
    // Why: asked anyway, without the whitelist, it answers with other characters.
    let wrong = crops.iter().zip(SAMPLES).filter(|(c, s)| r.1.read(Some(c), Usage::Text, Digits::Indic, 300).raw != indic_string(s)).count();
    eprintln!("ara asked for Arabic-Indic numbers anyway: {wrong}/{} wrong", SAMPLES.len());
    assert!(wrong * 2 > SAMPLES.len());
}

#[test]
fn an_arabic_line_comes_back_in_logical_order() {
    let Some(r) = readers() else { return };
    let e = engine(r, false);
    let Some(f) = font("noto/NotoNaskhArabic-Regular.ttf") else { return };
    // Letters that never join to the next one, so isolated glyphs are their true forms; drawn
    // as a right-to-left line is seen: leftmost first (visual order).
    let typed = "دار ورد 125";
    let visual = "125 درو راد";
    let reads = run(&e, &[tight(&render(&f, 44.0, visual)).unwrap()], Role::Details, Digits::Western).unwrap();
    eprintln!("arabic line: {:?} p={:.2}", reads[0].raw, reads[0].p_min);
    assert_eq!(reads[0].raw, typed);
    assert!(!reads[0].raw.chars().any(|c| matches!(c, '\u{200E}' | '\u{200F}')));
}

#[test]
fn arabic_lines_against_truth() {
    let Some(r) = readers() else { return };
    let e = engine(r, false);
    let Some(f) = font("noto/NotoNaskhArabic-Regular.ttf") else { return };
    // Words of letters that never join the next one (isolated glyphs are their true forms).
    const WORDS: &[&str] = &["دار", "ورد", "زاد", "دور", "رد", "زر", "وادر", "ذرا"];
    let mut rng = Rng::new(7);
    let mut typed = Vec::new();
    for _ in 0..20 {
        let n = rng.range(2, 4) as usize;
        let mut w: Vec<String> = (0..n).map(|_| WORDS[rng.range(0, WORDS.len() as i64 - 1) as usize].to_string()).collect();
        w.push(rng.range(1, 9999).to_string());
        typed.push(w.join(" "));
    }
    // Drawn right to left: words in reverse order, each word's letters reversed, the number as is.
    let visual = |t: &str| {
        t.split(' ').rev().map(|w| if w.chars().all(|c| c.is_ascii_digit()) { w.to_string() } else { w.chars().rev().collect() }).collect::<Vec<_>>().join(" ")
    };
    let crops: Vec<Crop> = typed.iter().map(|t| tight(&render(&f, 40.0, &visual(t))).unwrap()).collect();
    let _ = run(&e, &crops[..1], Role::Details, Digits::Western);
    let (t, c0) = (Instant::now(), cpu_s());
    let reads = run(&e, &crops, Role::Details, Digits::Western).unwrap();
    let ms = t.elapsed().as_secs_f64() * 1000.0 / crops.len() as f64;
    let cpu = cpu_s().zip(c0).map_or(f64::NAN, |(a, b)| (a - b) * 1000.0 / crops.len() as f64);
    let ok = reads.iter().zip(&typed).filter(|(r, t)| r.raw == **t).count();
    for (r, t) in reads.iter().zip(&typed).filter(|(r, t)| r.raw != **t) {
        eprintln!("  miss {t:?} -> {:?}", r.raw);
    }
    eprintln!("arabic lines: {ok}/{} exact, {ms:.1} ms/line wall, {cpu:.1} ms/line CPU", typed.len());
    assert!(ok * 10 >= typed.len() * 8, "{ok}/{}", typed.len());
}

#[test]
fn dates_and_spaced_numbers_keep_their_spaces() {
    let Some(r) = readers() else { return };
    let e = engine(r, true);
    let fonts: Vec<FontVec> = ["dejavu/DejaVuSans.ttf", "liberation/LiberationSerif-Regular.ttf"].iter().filter_map(|f| font(f)).collect();
    if fonts.is_empty() {
        eprintln!("skip: no fonts");
        return;
    }
    for (role, truth) in [(Role::Date, &["02 Sep 2024", "14 Nov 2025", "1 Jan 2024", "31 Dec 2023"][..]), (Role::Amount, &["1 250.00", "12 500"][..])] {
        let crops: Vec<Crop> = fonts.iter().flat_map(|f| truth.iter().map(move |s| tight(&render(f, 40.0, s)).unwrap())).collect();
        let want: Vec<&str> = fonts.iter().flat_map(|_| truth.iter().copied()).collect();
        let reads = run(&e, &crops, role, Digits::Western).unwrap();
        for (r, s) in reads.iter().zip(&want) {
            eprintln!("{role:?} {s:?} -> {:?}", r.raw);
            if role == Role::Date {
                assert_eq!(r.raw, *s);
            } else {
                // A narrow group space may close up ("1250.00"): the same amount, which is what
                // the agreement check compares for money.
                assert_eq!(r.raw.replace(' ', ""), s.replace(' ', ""));
            }
        }
    }
}
