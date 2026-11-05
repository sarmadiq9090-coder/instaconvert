//! Method 3, "the page teaches itself" (owner-approved 2026-11-04).
//!
//! Numeric cells that both readers agree on, with a valid strict format and no open flag,
//! become glyph templates for their page. Each cell that is already flagged is read again
//! with those templates. The third read is not stored on the cell: `Cell::reads` feeds the
//! checks (agreement, totals), so keeping it there would raise flags from it alone on the
//! next re-validation. It never changes a value and never adds or removes a flag: when it
//! matches reader B against the value in effect (reader A), the cell's open disagreement
//! flag gets B's reading as a typed suggestion, for the user to accept or not.

use std::collections::{BTreeMap, BTreeSet};

use engine_indic_digits::harvest::{TAG, can_read, page_templates, third_read};
use image::GrayImage;
use model::{Document, Flag, Read, Role, Severity};
use numparse::digit_value;
use ocr_common::Crop;

/// Who suggested, and the reading the suggestion replaces (a changed cell drops it).
pub(crate) const SUGGESTED_BY: &str = "suggested_by";
pub(crate) const SUGGESTED_AGAINST: &str = "suggested_against";

/// A third read below this vote share is not used for a suggestion.
pub const MIN_SHARE: f32 = 0.8;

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

/// Add third reads and suggestions to `doc` (after `revalidate`). `images[page]` are the
/// page images the crops refer to.
pub fn apply(doc: &mut Document, images: &[GrayImage]) -> HarvestStats {
    let t0 = std::time::Instant::now();
    let mut st = HarvestStats::default();
    // Cells with an open error flag (they may get a third read).
    let flagged: BTreeSet<String> = doc.flags.iter().filter(|f| f.is_open() && f.severity == Severity::Error).filter_map(|f| f.cell.clone()).collect();
    // Templates per page from accepted cells.
    let mut per_page: BTreeMap<u32, Vec<(Crop, String)>> = BTreeMap::new();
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
                    per_page.entry(cr.page).or_default().push((k, c.raw.clone()));
                }
            }
        }
    }
    let templates: BTreeMap<u32, _> =
        per_page.iter().filter_map(|(p, cells)| page_templates(cells.iter().map(|(c, s)| (c, s.as_str()))).map(|t| (*p, t))).collect();
    st.pages_with_templates = templates.len() as u32;
    // Only a disagreement between the readers can be settled by a third read.
    let disagree: BTreeSet<String> = doc.flags.iter().filter(|f| is_target(f)).filter_map(|f| f.cell.clone()).collect();
    let mut suggest: Vec<(String, String)> = Vec::new();
    for t in &doc.tables {
        for r in &t.rows {
            for (c, col) in r.cells.iter().zip(&t.columns) {
                let key = format!("{}/{}/{}", t.id, r.id, c.col);
                if !numeric(col.role) || !disagree.contains(&key) {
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
                    && c.fix.is_none()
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
    st.ms = t0.elapsed().as_millis() as u64;
    st
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::build::{doc, table};
    use model::{CellRef, Decision, Read, Shape, Value};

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
}
