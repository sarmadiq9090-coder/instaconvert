//! Method 3, "the page teaches itself" (owner-approved 2026-11-04).
//!
//! Numeric cells that both readers agree on, with a valid strict format and no open flag of
//! any severity, become glyph templates for their page. Each cell whose two readers disagree
//! is read again with those templates. The third read is not stored on the cell:
//! `Cell::reads` feeds the checks (agreement, totals), so keeping it there would raise flags
//! from it alone on the next re-validation. It never changes a value and never adds or
//! removes a flag: when it matches reader B against the value in effect (reader A), the
//! cell's open disagreement flag gets B's reading as a typed suggestion, for the user to
//! accept or not.
//!
//! High-accuracy mode ([`apply_accurate`]) also reads every other numeric cell, with the
//! templates of the rest of its page. Still no value changes and no flag goes away, but here a
//! flag can be added: when the page's own digits, unanimously, read a cell as something else
//! than the value in effect, two agreeing readers may share the same mistake.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use engine_indic_digits::Templates;
use engine_indic_digits::harvest::{TAG, can_read, can_read_without, read_alone, taught_templates, third_read};
use image::GrayImage;
use model::{CellRef, Document, Flag, Read, Role, Severity};
use numparse::digit_value;
use ocr_common::Crop;
use rayon::prelude::*;

/// Who suggested, and the reading the suggestion replaces (a changed cell drops it).
pub(crate) const SUGGESTED_BY: &str = "suggested_by";
pub(crate) const SUGGESTED_AGAINST: &str = "suggested_against";

/// A third read below this vote share is not used for a suggestion.
pub const MIN_SHARE: f32 = 0.8;

/// A third read raises a flag only when every neighbour of every glyph voted for it. Calibrated
/// on the synthetic calib split (ocr_gate, quick, 2026-11-06): at 1.0 it had a say on 905 of 1022
/// cells and flagged none of them; 0.8 had a say on 21 more and flagged 2.
pub const AUDIT_SHARE: f32 = 1.0;

fn crop(img: &GrayImage, b: [u32; 4]) -> Option<Crop> {
    let g = model::Gray { w: img.width(), h: img.height(), px: img.as_raw() };
    ocr_common::crop(&g, b)
}

/// Digits and separators in Western form, for comparing reads across scripts.
fn canon(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match (digit_value(c), c) {
            (Some((d, _)), _) => char::from(b'0' + d),
            (None, '\u{066C}') => ',',
            (None, '\u{066B}') => '.',
            (None, c) => c,
        })
        .collect()
}

fn numeric(role: Role) -> bool {
    role.is_money() || matches!(role, Role::Serial | Role::Date)
}

/// Statistics of one run (for the gate's before/after report).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct HarvestStats {
    pub pages_with_templates: u32,
    pub third_reads: u32,
    pub suggestions: u32,
    /// High accuracy only: cells that got a third read beyond the disagreements, those where
    /// it was sure enough to have a say (it could have raised a flag), and the flags it raised.
    pub audited: u32,
    pub audit_votes: u32,
    pub audit_flags: u32,
    pub ms: u64,
}

/// The flag a third read may answer: an open disagreement between the two readers.
fn is_target(f: &Flag) -> bool {
    f.is_open() && f.check == "agreement" && f.reason == "agr_disagree" && f.severity == Severity::Error
}

/// Put `(cell, raw)` suggestions on their cells' disagreement flags, typed so Accept works.
/// A reading that does not parse strictly is not offered. Returns how many were attached.
fn attach(doc: &mut Document, suggest: &[(String, String)]) -> u32 {
    let mut n = 0;
    for (key, raw) in suggest {
        let Some(f) = doc.flags.iter().position(|f| is_target(f) && f.suggestion.is_none() && f.cell.as_deref() == Some(key)) else { continue };
        let Some(cref) = doc.flags[f].cell_ref() else { continue };
        let Some(typed) = crate::validate::typed_suggestion(doc, &cref, raw) else { continue };
        let against = doc.cell(&cref).map(|x| x.raw.clone()).unwrap_or_default();
        let flag = &mut doc.flags[f];
        flag.suggestion = Some(raw.clone());
        flag.args.extend(typed);
        flag.args.insert(SUGGESTED_BY.into(), TAG.into());
        flag.args.insert(SUGGESTED_AGAINST.into(), against);
        n += 1;
    }
    n
}

/// Digits of a reading, in Western form.
fn digits_of(s: &str) -> String {
    s.chars().filter_map(digit_value).map(|(d, _)| char::from(b'0' + d)).collect()
}

/// Whether a third read has a say on the value in effect: it is unanimous, it has seen the glyphs
/// of the value elsewhere on the page (or it could not have agreed), and it found as many glyphs
/// (or it split or merged some, which says nothing about the digits).
fn has_a_say(third: &Read, value: &str, could_agree: bool) -> bool {
    third.p_min >= AUDIT_SHARE && could_agree && canon(&third.raw).chars().count() == canon(value).chars().count()
}

/// Third-read every numeric cell not in review (those need no second reason to look at them),
/// each without the glyphs it taught. Returns how many were read, how many it had a say on, and
/// the flags to raise.
fn audit_cells(
    doc: &Document,
    images: &[GrayImage],
    templates: &BTreeMap<u32, Templates>,
    flagged: &BTreeSet<String>,
    own: &(dyn Fn(&str) -> Range<usize> + Sync),
) -> (u32, u32, Vec<Flag>) {
    let mut todo = Vec::new();
    for t in &doc.tables {
        for r in &t.rows {
            for (c, col) in r.cells.iter().zip(&t.columns) {
                let at = CellRef::new(&t.id, &r.id, &c.col);
                let key = format!("{}/{}/{}", t.id, r.id, c.col);
                if numeric(col.role) && !flagged.contains(&key) && c.fix.is_none() && !c.raw.trim().is_empty() {
                    todo.push((key, at, c));
                }
            }
        }
    }
    // Per cell it could read: whether it had a say, and the flag if that went against the value.
    let reads: Vec<Option<(bool, Option<Flag>)>> = todo
        .par_iter()
        .map(|(key, at, c)| {
            let cr = c.crop_ref.as_ref()?;
            let (tm, img) = (templates.get(&cr.page)?, images.get(cr.page as usize)?);
            let k = crop(img, cr.bbox)?;
            let skip = own(key);
            let indic = c.raw.chars().any(|ch| ('\u{0660}'..='\u{0669}').contains(&ch));
            let third = read_alone(tm, &k, indic, skip.clone());
            let could_agree = can_read_without(tm, &canon(&c.raw), skip);
            let say = has_a_say(&third, &c.raw, could_agree);
            let against = say && digits_of(&third.raw) != digits_of(&c.raw);
            let flag = against.then(|| Flag::new("pipeline", "pipe_third_read").at(at).crop(c.crop_ref.as_ref()).arg("a", &c.raw).arg("b", &third.raw));
            Some((say, flag))
        })
        .collect();
    let (audited, votes) = (reads.iter().flatten().count() as u32, reads.iter().flatten().filter(|r| r.0).count() as u32);
    (audited, votes, reads.into_iter().flatten().filter_map(|r| r.1).collect())
}

/// Pipeline flags added after the checks: the next free `p` ids, and a fresh summary.
fn add_flags(doc: &mut Document, found: Vec<Flag>) {
    let first = doc.flags.iter().filter_map(|f| f.id.strip_prefix('p')?.parse::<u64>().ok()).max().map_or(0, |m| m + 1);
    for (id, mut f) in (first..).zip(found) {
        f.id = format!("p{id}");
        doc.flags.push(f);
    }
    model::recompute_summary(doc);
}

/// Add third reads and suggestions to `doc` (after `revalidate`). `images[page]` are the
/// page images the crops refer to.
pub fn apply(doc: &mut Document, images: &[GrayImage]) -> HarvestStats {
    run(doc, images, false)
}

/// [`apply`], and a third read of every other numeric cell its page has templates for.
pub fn apply_accurate(doc: &mut Document, images: &[GrayImage]) -> HarvestStats {
    run(doc, images, true)
}

fn run(doc: &mut Document, images: &[GrayImage], audit: bool) -> HarvestStats {
    let t0 = std::time::Instant::now();
    let mut st = HarvestStats::default();
    // Any open flag, error or warning, keeps a cell out of the templates.
    let flagged: BTreeSet<String> = doc.flags.iter().filter(|f| f.is_open()).filter_map(|f| f.cell.clone()).collect();
    // Templates per page from accepted cells.
    let mut per_page: BTreeMap<u32, Vec<(Crop, String)>> = BTreeMap::new();
    // Which teaching cell is which: its page and position there.
    let mut teacher: BTreeMap<String, (u32, usize)> = BTreeMap::new();
    for t in &doc.tables {
        for r in &t.rows {
            for (c, col) in r.cells.iter().zip(&t.columns) {
                let key = format!("{}/{}/{}", t.id, r.id, c.col);
                if !numeric(col.role) || flagged.contains(&key) || c.reads.len() < 2 || c.value.is_none() || c.fix.is_some() {
                    continue;
                }
                if c.reads[0].raw != c.reads[1].raw || c.raw.trim().is_empty() {
                    continue;
                }
                if let Some(cr) = &c.crop_ref
                    && let Some(img) = images.get(cr.page as usize)
                    && let Some(k) = crop(img, cr.bbox)
                {
                    let cells = per_page.entry(cr.page).or_default();
                    teacher.insert(key, (cr.page, cells.len()));
                    cells.push((k, c.raw.clone()));
                }
            }
        }
    }
    let mut templates: BTreeMap<u32, Templates> = BTreeMap::new();
    let mut taught: BTreeMap<u32, Vec<Range<usize>>> = BTreeMap::new();
    for (p, cells) in &per_page {
        if let Some((t, rows)) = taught_templates(cells.iter().map(|(c, s)| (c, s.as_str()))) {
            templates.insert(*p, t);
            taught.insert(*p, rows);
        }
    }
    st.pages_with_templates = templates.len() as u32;
    // Only a disagreement between the readers can be settled by a third read.
    let disagree: BTreeSet<String> = doc.flags.iter().filter(|f| is_target(f)).filter_map(|f| f.cell.clone()).collect();
    let mut suggest: Vec<(String, String)> = Vec::new();
    for t in &doc.tables {
        for r in &t.rows {
            for (c, col) in r.cells.iter().zip(&t.columns) {
                let key = format!("{}/{}/{}", t.id, r.id, c.col);
                if !numeric(col.role) || !disagree.contains(&key) || c.fix.is_some() {
                    continue;
                }
                let Some(cr) = c.crop_ref.clone() else { continue };
                let (Some(tm), Some(img)) = (templates.get(&cr.page), images.get(cr.page as usize)) else { continue };
                let Some(k) = crop(img, cr.bbox) else { continue };
                let indic = c.raw.chars().chain(c.reads.iter().flat_map(|x| x.raw.chars())).any(|ch| ('\u{0660}'..='\u{0669}').contains(&ch));
                let third: Read = third_read(tm, &k, indic);
                st.third_reads += 1;
                // Two of three: the third read sides with B against the value in effect. It
                // must have been able to side with A: a digit reader B always misreads never
                // reaches the templates (those cells disagree), so the third read would echo
                // B on every cell holding that digit.
                if third.p_min >= MIN_SHARE
                    && can_read(tm, &canon(&c.raw))
                    && !third.raw.is_empty()
                    && let Some(b) = c.reads.get(1)
                    && canon(&third.raw) == canon(&b.raw)
                    && canon(&third.raw) != canon(&c.raw)
                {
                    suggest.push((key, b.raw.clone()));
                }
            }
        }
    }
    st.suggestions = attach(doc, &suggest);
    if audit {
        let own = |key: &str| teacher.get(key).and_then(|(p, i)| taught.get(p)?.get(*i).cloned()).unwrap_or(0..0);
        let (audited, votes, found) = audit_cells(doc, images, &templates, &flagged, &own);
        st.audited = audited;
        st.audit_votes = votes;
        st.audit_flags = found.len() as u32;
        add_flags(doc, found);
    }
    st.ms = t0.elapsed().as_millis() as u64;
    st
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::build::{doc, table};
    use model::{Decision, Shape, Value};

    extern crate check_agreement;
    extern crate check_numbers;

    fn rd(reader: &str, raw: &str) -> Read {
        Read { reader: reader.into(), raw: raw.into(), p_min: 0.99, alts: vec![] }
    }

    /// One flagged cell: A read 350, B read 250, and an unrelated warning on the same cell.
    fn disagreeing() -> (Document, String) {
        let mut t = table("t0", Shape::NoTotal, &[("a", Role::Amount)], &[&["1,000"], &["350"]]);
        t.rows[0].cells[0].reads = vec![rd("A", "1,000"), rd("B", "1,000")];
        t.rows[1].cells[0].reads = vec![rd("A", "350"), rd("B", "250")];
        let mut d = doc(vec![t]);
        crate::revalidate(&mut d);
        let key = "t0/r1/a".to_string();
        assert!(d.flags.iter().any(|f| f.reason == "agr_disagree" && f.cell.as_deref() == Some(key.as_str())));
        d.flags.push(Flag::new("outliers", "unrelated_warning").at(&CellRef::new("t0", "r1", "a")).warn());
        d.flags.last_mut().unwrap().id = "w0".into();
        (d, key)
    }

    #[test]
    fn a_suggestion_goes_on_the_disagreement_only_and_can_be_accepted() {
        let (mut d, key) = disagreeing();
        assert_eq!(attach(&mut d, &[(key.clone(), "250".into())]), 1);
        let w = d.flags.iter().find(|f| f.id == "w0").unwrap();
        assert!(w.suggestion.is_none(), "not on unrelated warnings");
        let id = d.flags.iter().find(|f| f.reason == "agr_disagree").unwrap().id.clone();
        model::apply_decision(&mut d, &id, Decision::Accept).expect("typed, so Accept works");
        let c = d.cell(&CellRef::new("t0", "r1", "a")).unwrap();
        let fix = c.fix.as_ref().unwrap();
        assert_eq!(fix.raw, "250");
        assert!(matches!(&fix.value, Value::Money { minor, scale: 0 } if minor == "250"));
        assert_eq!(c.raw, "350", "the original stays");
    }

    #[test]
    fn an_unparsable_reading_is_not_offered() {
        let (mut d, key) = disagreeing();
        assert_eq!(attach(&mut d, &[(key, "12,3,4".into())]), 0);
        assert!(d.flags.iter().all(|f| f.suggestion.is_none()));
    }

    #[test]
    fn never_changes_values_or_flags() {
        let mut t = table("t0", Shape::NoTotal, &[("a", Role::Amount)], &[&["1,000"], &["2,000"]]);
        for r in &mut t.rows {
            let raw = r.cells[0].raw.clone();
            r.cells[0].reads =
                vec![Read { reader: "A".into(), raw: raw.clone(), p_min: 0.99, alts: vec![] }, Read { reader: "B".into(), raw, p_min: 0.99, alts: vec![] }];
            r.cells[0].crop_ref = Some(model::CropRef { page: 0, bbox: [0, 0, 10, 10], sha256: None });
        }
        let mut d = doc(vec![t]);
        crate::revalidate(&mut d);
        let before = d.clone();
        // A blank page: no templates can be learned, so nothing may change.
        let st = apply(&mut d, &[GrayImage::from_pixel(50, 50, image::Luma([255]))]);
        assert_eq!(st.pages_with_templates, 0);
        assert_eq!(d, before);
    }

    /// One row per entry: `(printed glyphs, reader A, reader B)`. A glyph is a shape the
    /// templates can tell apart: `1` a thin bar, `2` a wide block.
    fn page(rows: &[(&str, &str, &str)]) -> (Document, GrayImage) {
        const H: u32 = 50;
        let mut img = GrayImage::from_pixel(200, H * rows.len() as u32 + H, image::Luma([255]));
        let raws: Vec<[&str; 1]> = rows.iter().map(|r| [r.1]).collect();
        let cells: Vec<&[&str]> = raws.iter().map(|r| r.as_slice()).collect();
        let mut t = table("t0", Shape::NoTotal, &[("a", Role::Amount)], &cells);
        for (i, (printed, a, b)) in rows.iter().enumerate() {
            let y0 = i as u32 * H;
            for (g, ch) in printed.chars().enumerate() {
                let (x0, w) = (10 + g as u32 * 40, if ch == '1' { 5 } else { 25 });
                for y in y0 + 10..y0 + 40 {
                    for x in x0..x0 + w {
                        img.put_pixel(x, y, image::Luma([0]));
                    }
                }
            }
            let c = &mut t.rows[i].cells[0];
            c.reads = vec![rd("A", a), rd("B", b)];
            c.crop_ref = Some(model::CropRef { page: 0, bbox: [2, y0 + 2, 190, H - 4], sha256: None });
        }
        let mut d = doc(vec![t]);
        crate::revalidate(&mut d);
        (d, img)
    }

    const CLEAN: (&str, &str, &str) = ("11", "11", "11");

    fn suggestion(d: &Document) -> Option<&str> {
        d.flags.iter().find(|f| f.reason == "agr_disagree")?.suggestion.as_deref()
    }

    #[test]
    fn a_cell_with_any_open_flag_teaches_nothing() {
        let rows = [CLEAN; engine_indic_digits::harvest::MIN_CELLS];
        let (mut d, img) = page(&rows);
        assert_eq!(apply(&mut d, std::slice::from_ref(&img)).pages_with_templates, 1, "enough clean cells");
        // A warning on one cell leaves one cell too few.
        let (mut d, img) = page(&rows);
        d.flags.push(Flag::new("outliers", "unrelated_warning").at(&CellRef::new("t0", "r0", "a")).warn());
        assert_eq!(apply(&mut d, std::slice::from_ref(&img)).pages_with_templates, 0);
    }

    #[test]
    fn the_third_read_can_suggest_but_stays_out_of_the_cell() {
        // Templates for both shapes. The last cell prints thin bars: A read 22, B read 11.
        let (mut d, img) = page(&[CLEAN, CLEAN, CLEAN, CLEAN, CLEAN, CLEAN, CLEAN, ("22", "22", "22"), ("11", "22", "11")]);
        let flags = d.flags.len();
        let st = apply(&mut d, std::slice::from_ref(&img));
        assert_eq!((st.pages_with_templates, st.third_reads, st.suggestions), (1, 1, 1));
        assert_eq!(suggestion(&d), Some("11"));
        assert_eq!(d.flags.len(), flags, "no flag added or removed");
        let c = d.cell(&CellRef::new("t0", "r8", "a")).unwrap();
        assert_eq!(c.reads.len(), 2, "not in Cell::reads: {:?}", c.reads);
        assert_eq!(c.raw, "22", "never applied");
    }

    #[test]
    fn a_third_read_that_could_not_side_with_a_is_no_vote() {
        // Reader B sees every 2 as a 1, so no 2 ever reaches the templates: the third read can
        // only echo B, whatever is printed.
        let (mut d, img) = page(&[CLEAN, CLEAN, CLEAN, CLEAN, CLEAN, CLEAN, CLEAN, CLEAN, ("11", "22", "11")]);
        let st = apply(&mut d, std::slice::from_ref(&img));
        assert_eq!((st.third_reads, st.suggestions), (1, 0));
        assert_eq!(suggestion(&d), None);
    }

    /// Twelve clean cells of each shape, and one last row.
    fn audited(last: (&'static str, &'static str, &'static str)) -> (Document, GrayImage) {
        let mut rows = vec![CLEAN; 12];
        rows.extend([("22", "22", "22"); 12]);
        rows.push(last);
        page(&rows)
    }

    fn third_read_flags(d: &Document) -> Vec<&str> {
        d.flags.iter().filter(|f| f.reason == "pipe_third_read").filter_map(|f| f.cell.as_deref()).collect()
    }

    #[test]
    fn readers_agreeing_on_the_wrong_digits_are_flagged_and_the_value_stays() {
        // Thin bars are printed; both readers say 22.
        let (mut d, img) = audited(("11", "22", "22"));
        let n = d.flags.len();
        let st = apply_accurate(&mut d, std::slice::from_ref(&img));
        assert_eq!((st.audited, st.audit_flags), (25, 1), "{:?}", d.flags);
        assert_eq!(third_read_flags(&d), ["t0/r24/a"]);
        assert_eq!(d.flags.len(), n + 1);
        let f = d.flags.last().unwrap();
        assert_eq!((f.args["a"].as_str(), f.args["b"].as_str()), ("22", "11"));
        assert!(f.is_open() && f.severity == Severity::Error);
        assert_eq!(d.cell(&CellRef::new("t0", "r24", "a")).unwrap().raw, "22", "never applied");
        // Its flag survives the checks.
        crate::revalidate(&mut d);
        assert_eq!(third_read_flags(&d), ["t0/r24/a"]);
    }

    #[test]
    fn the_default_mode_never_adds_a_flag() {
        let (mut d, img) = audited(("11", "22", "22"));
        let before = d.clone();
        let st = apply(&mut d, std::slice::from_ref(&img));
        assert_eq!((st.audited, st.audit_flags), (0, 0));
        assert_eq!(d, before);
    }

    #[test]
    fn clean_cells_do_not_flag_themselves_or_each_other() {
        let (mut d, img) = audited(("22", "22", "22"));
        let st = apply_accurate(&mut d, std::slice::from_ref(&img));
        assert_eq!((st.audited, st.audit_flags), (25, 0), "{:?}", third_read_flags(&d));
    }

    #[test]
    fn a_digit_seen_nowhere_else_on_the_page_gets_no_vote() {
        // 2 is printed in this cell alone: without its own glyphs nothing could read it, and the
        // nearest templates would all answer 1.
        let mut rows = vec![CLEAN; 12];
        rows.push(("22", "22", "22"));
        let (mut d, img) = page(&rows);
        let st = apply_accurate(&mut d, std::slice::from_ref(&img));
        assert_eq!((st.audited, st.audit_flags), (13, 0), "{:?}", third_read_flags(&d));
    }

    #[test]
    fn a_page_too_small_to_teach_gets_no_third_read() {
        let (mut d, img) = page(&[CLEAN, CLEAN]);
        let st = apply_accurate(&mut d, std::slice::from_ref(&img));
        assert_eq!((st.pages_with_templates, st.audited, st.audit_flags), (0, 0, 0));
    }

    #[test]
    fn a_fixed_cell_gets_no_third_read() {
        let (mut d, img) = page(&[CLEAN, CLEAN, CLEAN, CLEAN, CLEAN, CLEAN, CLEAN, ("22", "22", "22"), ("11", "22", "11")]);
        model::user_edit(&mut d, "t0/r8/a", "33".into(), Value::Money { minor: "33".into(), scale: 0 }).unwrap();
        let st = apply(&mut d, std::slice::from_ref(&img));
        assert_eq!((st.third_reads, st.suggestions), (0, 0));
    }
}
