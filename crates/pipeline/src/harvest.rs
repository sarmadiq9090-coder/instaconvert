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

use std::collections::{BTreeMap, BTreeSet, HashMap};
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

pub(crate) fn crop(img: &GrayImage, b: [u32; 4]) -> Option<Crop> {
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

pub(crate) fn numeric(role: Role) -> bool {
    role.is_money() || matches!(role, Role::Serial | Role::Date)
}

/// Statistics of one run (for the gate's before/after report).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct HarvestStats {
    pub pages_with_templates: u32,
    pub third_reads: u32,
    pub suggestions: u32,
    /// Pages over [`KEEP_BYTES`]: their disagreements stay flagged, without a suggestion.
    pub pages_skipped: u32,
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

/// Third-read one page's numeric cells not in review (those need no second reason to look at them),
/// each without the glyphs it taught. Returns how many were read, how many it had a say on, and
/// the flags to raise with their place in the document.
fn audit_cells(
    todo: &[Audited<'_>],
    page: u32,
    pixels: &dyn PagePixels,
    tm: &Templates,
    own: &(dyn Fn(&str) -> Range<usize> + Sync),
) -> (u32, u32, Vec<(usize, Flag)>) {
    // Per cell it could read: whether it had a say, and the flag if that went against the value.
    let reads: Vec<Option<(bool, Option<(usize, Flag)>)>> = todo
        .par_iter()
        .map(|a| {
            let c = a.cell;
            let k = pixels.cell(page, a.bbox)?;
            let skip = own(&a.key);
            let indic = c.raw.chars().any(|ch| ('\u{0660}'..='\u{0669}').contains(&ch));
            let third = read_alone(tm, &k, indic, skip.clone());
            let could_agree = can_read_without(tm, &canon(&c.raw), skip);
            let say = has_a_say(&third, &c.raw, could_agree);
            let against = say && digits_of(&third.raw) != digits_of(&c.raw);
            let flag =
                against.then(|| (a.seq, Flag::new("pipeline", "pipe_third_read").at(&a.at).crop(c.crop_ref.as_ref()).arg("a", &c.raw).arg("b", &third.raw)));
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

/// Where the harvest gets a cell's pixels from.
pub(crate) trait PagePixels: Sync {
    fn cell(&self, page: u32, bbox: [u32; 4]) -> Option<Crop>;
    /// The harvest has finished this page.
    fn done(&mut self, _page: u32) {}
    /// Pages whose pixels were not kept.
    fn skipped(&self) -> &[u32] {
        &[]
    }
}

impl PagePixels for &[GrayImage] {
    fn cell(&self, page: u32, bbox: [u32; 4]) -> Option<Crop> {
        crop(self.get(page as usize)?, bbox)
    }
}

/// At most this many bytes of cell pixels kept for the harvest, however long the document is.
pub const KEEP_BYTES: usize = 768 * 1024 * 1024;

/// The number cells of the pages that may need a third read, kept after their page images are gone.
/// Over [`KEEP_BYTES`] a page's cells are not kept: its disagreements stay flagged as they are,
/// they only get no suggestion (and in high accuracy the page says it was not read again).
#[derive(Default)]
pub(crate) struct KeptCrops {
    pages: HashMap<u32, HashMap<[u32; 4], Crop>>,
    bytes: usize,
    skipped: Vec<u32>,
}

impl KeptCrops {
    pub(crate) fn add(&mut self, page: u32, crops: HashMap<[u32; 4], Crop>) {
        let bytes: usize = crops.values().map(|c| c.px.len()).sum();
        if self.bytes + bytes > KEEP_BYTES {
            self.skipped.push(page);
            return;
        }
        self.bytes += bytes;
        self.pages.insert(page, crops);
    }
}

impl PagePixels for KeptCrops {
    fn cell(&self, page: u32, bbox: [u32; 4]) -> Option<Crop> {
        self.pages.get(&page)?.get(&bbox).cloned()
    }
    fn done(&mut self, page: u32) {
        self.pages.remove(&page);
    }
    fn skipped(&self) -> &[u32] {
        &self.skipped
    }
}

/// Add third reads and suggestions to `doc` (after `revalidate`). `images[page]` are the
/// page images the crops refer to.
pub fn apply(doc: &mut Document, images: &[GrayImage]) -> HarvestStats {
    apply_from(doc, &mut { images }, false)
}

/// [`apply`], and a third read of every other numeric cell its page has templates for.
pub fn apply_accurate(doc: &mut Document, images: &[GrayImage]) -> HarvestStats {
    apply_from(doc, &mut { images }, true)
}

/// A cell that may teach its page's templates.
struct Teacher<'a> {
    key: String,
    bbox: [u32; 4],
    raw: &'a str,
}

/// A cell whose readers disagree.
struct Disputed<'a> {
    key: String,
    bbox: [u32; 4],
    cell: &'a model::Cell,
}

/// A numeric cell not in review, to read again in high accuracy.
struct Audited<'a> {
    /// Its place in the document, to keep the flags in document order.
    seq: usize,
    key: String,
    at: CellRef,
    bbox: [u32; 4],
    cell: &'a model::Cell,
}

/// [`apply`] from any source of pixels. Each page is finished before the next one starts, so its
/// crops are only held for that page.
pub(crate) fn apply_from(doc: &mut Document, pixels: &mut dyn PagePixels, audit: bool) -> HarvestStats {
    let t0 = std::time::Instant::now();
    let mut st = HarvestStats { pages_skipped: pixels.skipped().len() as u32, ..Default::default() };
    // Any open flag, error or warning, keeps a cell out of the templates.
    let flagged: BTreeSet<String> = doc.flags.iter().filter(|f| f.is_open()).filter_map(|f| f.cell.clone()).collect();
    // Only a disagreement between the readers can be settled by a third read.
    let disagree: BTreeSet<String> = doc.flags.iter().filter(|f| is_target(f)).filter_map(|f| f.cell.clone()).collect();
    // Templates per page come from accepted cells.
    let mut teachers: BTreeMap<u32, Vec<Teacher<'_>>> = BTreeMap::new();
    let mut disputed: BTreeMap<u32, Vec<Disputed<'_>>> = BTreeMap::new();
    let mut audited: BTreeMap<u32, Vec<Audited<'_>>> = BTreeMap::new();
    let mut seq = 0;
    for t in &doc.tables {
        for r in &t.rows {
            for (c, col) in r.cells.iter().zip(&t.columns) {
                if !numeric(col.role) || c.fix.is_some() {
                    continue;
                }
                let Some(cr) = &c.crop_ref else { continue };
                let key = format!("{}/{}/{}", t.id, r.id, c.col);
                if disagree.contains(&key) {
                    disputed.entry(cr.page).or_default().push(Disputed { key: key.clone(), bbox: cr.bbox, cell: c });
                }
                if flagged.contains(&key) {
                    continue;
                }
                if audit && !c.raw.trim().is_empty() {
                    audited.entry(cr.page).or_default().push(Audited { seq, key: key.clone(), at: CellRef::new(&t.id, &r.id, &c.col), bbox: cr.bbox, cell: c });
                    seq += 1;
                }
                if c.reads.len() < 2 || c.value.is_none() || c.reads[0].raw != c.reads[1].raw || c.raw.trim().is_empty() {
                    continue;
                }
                // Fast reads some text-layer money again; a layer has no disagreement to answer,
                // so its cells teach nothing there (high accuracy still audits them).
                if !audit && c.reads[0].reader == "text-layer" {
                    continue;
                }
                teachers.entry(cr.page).or_default().push(Teacher { key, bbox: cr.bbox, raw: &c.raw });
            }
        }
    }
    let mut suggest: Vec<(String, String)> = Vec::new();
    let mut found: Vec<(usize, Flag)> = Vec::new();
    for (page, cells) in &teachers {
        // Which teaching cell is which: its position among the crops the templates learn from.
        let mut own: HashMap<&str, usize> = HashMap::new();
        let mut crops: Vec<(Crop, &str)> = Vec::new();
        for t in cells {
            if let Some(k) = pixels.cell(*page, t.bbox) {
                own.insert(&t.key, crops.len());
                crops.push((k, t.raw));
            }
        }
        let Some((tm, taught)) = taught_templates(crops.iter().map(|(c, s)| (c, *s))) else {
            pixels.done(*page);
            continue;
        };
        drop(crops);
        st.pages_with_templates += 1;
        for d in disputed.get(page).map_or(&[][..], Vec::as_slice) {
            let Some(k) = pixels.cell(*page, d.bbox) else { continue };
            let c = d.cell;
            let indic = c.raw.chars().chain(c.reads.iter().flat_map(|x| x.raw.chars())).any(|ch| ('\u{0660}'..='\u{0669}').contains(&ch));
            let third: Read = third_read(&tm, &k, indic);
            st.third_reads += 1;
            // Two of three: the third read sides with B against the value in effect. It
            // must have been able to side with A: a digit reader B always misreads never
            // reaches the templates (those cells disagree), so the third read would echo
            // B on every cell holding that digit.
            if third.p_min >= MIN_SHARE
                && can_read(&tm, &canon(&c.raw))
                && !third.raw.is_empty()
                && let Some(b) = c.reads.get(1)
                && canon(&third.raw) == canon(&b.raw)
                && canon(&third.raw) != canon(&c.raw)
            {
                suggest.push((d.key.clone(), b.raw.clone()));
            }
        }
        if let Some(todo) = audited.get(page) {
            let source: &dyn PagePixels = pixels;
            let skip_of = |key: &str| own.get(key).and_then(|i| taught.get(*i).cloned()).unwrap_or(0..0);
            let (read, votes, flags) = audit_cells(todo, *page, source, &tm, &skip_of);
            st.audited += read;
            st.audit_votes += votes;
            st.audit_flags += flags.len() as u32;
            found.extend(flags);
        }
        pixels.done(*page);
    }
    st.suggestions = attach(doc, &suggest);
    if audit {
        found.sort_by_key(|(seq, _)| *seq);
        let mut flags: Vec<Flag> = found.into_iter().map(|(_, f)| f).collect();
        // The pages whose second look did not happen say so: high accuracy promised it.
        flags.extend(pixels.skipped().iter().map(|p| Flag::new("pipeline", "pipe_third_read_skipped").arg("page", p + 1).warn()));
        add_flags(doc, flags);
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

    fn kept_from(d: &Document, img: &GrayImage) -> HashMap<[u32; 4], Crop> {
        d.tables[0].rows.iter().filter_map(|r| r.cells[0].crop_ref.as_ref()).filter_map(|c| Some((c.bbox, crop(img, c.bbox)?))).collect()
    }

    /// Kept cell pixels give the same answer as the whole page.
    #[test]
    fn kept_crops_make_the_same_suggestions_as_the_page() {
        let rows = [CLEAN, CLEAN, CLEAN, CLEAN, CLEAN, CLEAN, CLEAN, ("22", "22", "22"), ("11", "22", "11")];
        let (mut from_page, img) = page(&rows);
        let (mut from_kept, _) = page(&rows);
        let mut kept = KeptCrops::default();
        kept.add(0, kept_from(&from_kept, &img));
        let a = apply(&mut from_page, std::slice::from_ref(&img));
        let b = apply_from(&mut from_kept, &mut kept, false);
        assert_eq!((a.pages_with_templates, a.third_reads, a.suggestions), (b.pages_with_templates, b.third_reads, b.suggestions));
        assert_eq!(b.suggestions, 1);
        assert_eq!(from_page, from_kept);
        assert!(kept.pages.is_empty(), "released as the harvest goes");
    }

    /// Over the budget a page loses its suggestion, nothing else: the flag stays open and the
    /// value stays as it was.
    #[test]
    fn over_the_budget_a_page_keeps_its_flag_and_gets_no_suggestion() {
        let rows = [CLEAN, CLEAN, CLEAN, CLEAN, CLEAN, CLEAN, CLEAN, ("22", "22", "22"), ("11", "22", "11")];
        let (mut d, img) = page(&rows);
        let mut kept = KeptCrops { bytes: KEEP_BYTES - 1, ..Default::default() };
        kept.add(0, kept_from(&d, &img));
        assert!(kept.pages.is_empty() && kept.skipped == [0]);
        let before = d.clone();
        let st = apply_from(&mut d, &mut kept, false);
        assert_eq!((st.pages_skipped, st.suggestions), (1, 0));
        assert_eq!(d, before);
        assert!(d.flags.iter().any(is_target), "still flagged");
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

    /// High accuracy from kept pixels: the same flags as from the page. A page over the budget
    /// says it was not read again.
    #[test]
    fn high_accuracy_from_kept_crops_matches_the_page_and_a_skipped_page_says_so() {
        let (mut from_page, img) = audited(("11", "22", "22"));
        let (mut from_kept, _) = audited(("11", "22", "22"));
        let mut kept = KeptCrops::default();
        kept.add(0, kept_from(&from_kept, &img));
        let a = apply_accurate(&mut from_page, std::slice::from_ref(&img));
        let b = apply_from(&mut from_kept, &mut kept, true);
        assert_eq!((a.audited, a.audit_flags), (b.audited, b.audit_flags));
        assert_eq!(b.audit_flags, 1);
        assert_eq!(from_page, from_kept);
        let (mut skipped, img) = audited(("11", "22", "22"));
        let mut kept = KeptCrops { bytes: KEEP_BYTES - 1, ..Default::default() };
        kept.add(0, kept_from(&skipped, &img));
        let st = apply_from(&mut skipped, &mut kept, true);
        assert_eq!((st.pages_skipped, st.audited), (1, 0));
        let f = skipped.flags.iter().find(|f| f.reason == "pipe_third_read_skipped").expect("the page says so");
        assert!(f.is_open() && f.args["page"] == "1");
    }

    #[test]
    fn a_fixed_cell_gets_no_third_read() {
        let (mut d, img) = page(&[CLEAN, CLEAN, CLEAN, CLEAN, CLEAN, CLEAN, CLEAN, ("22", "22", "22"), ("11", "22", "11")]);
        model::user_edit(&mut d, "t0/r8/a", "33".into(), Value::Money { minor: "33".into(), scale: 0 }).unwrap();
        let st = apply(&mut d, std::slice::from_ref(&img));
        assert_eq!((st.third_reads, st.suggestions), (0, 0));
    }
}
