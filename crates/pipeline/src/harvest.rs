//! Method 3, "the page teaches itself" (owner-approved 2026-11-04).
//!
//! Numeric cells that both readers agree on, with a valid strict format and no open flag
//! of any severity, become glyph templates for their page. Each cell whose two readers
//! disagree (`agr_disagree`) is read again with those templates. The third read is not
//! stored in the document (a re-validation must never raise flags from it). It never
//! changes a value and never adds or removes a flag: when it matches reader B against the
//! value in effect (reader A), that cell's disagreement flag gets B's reading as a typed
//! suggestion (`suggestion_minor`/`_scale`, `_iso`, `_int`), for the user to accept or not.

use std::collections::{BTreeMap, BTreeSet};

use engine_indic_digits::harvest::{TAG, page_templates, third_read};
use image::GrayImage;
use model::{Document, Read, Role, Severity};
use numparse::digit_value;
use ocr_common::Crop;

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

/// Add third reads and suggestions to `doc` (after `revalidate`). `images[page]` are the
/// page images the crops refer to.
pub fn apply(doc: &mut Document, images: &[GrayImage]) -> HarvestStats {
    let t0 = std::time::Instant::now();
    let mut st = HarvestStats::default();
    // Any open flag (error or warn) keeps a cell out of the templates.
    let any_flag: BTreeSet<String> = doc.flags.iter().filter(|f| f.is_open()).filter_map(|f| f.cell.clone()).collect();
    // Third reads only where the two readers disagree (two of three is meaningful there).
    let disagree: BTreeSet<String> =
        doc.flags.iter().filter(|f| f.is_open() && f.severity == Severity::Error && f.reason == REASON).filter_map(|f| f.cell.clone()).collect();
    // Templates per page from accepted cells.
    let mut per_page: BTreeMap<u32, Vec<(Crop, String)>> = BTreeMap::new();
    for t in &doc.tables {
        for r in &t.rows {
            for (c, col) in r.cells.iter().zip(&t.columns) {
                let key = format!("{}/{}/{}", t.id, r.id, c.col);
                if !numeric(col.role) || any_flag.contains(&key) || c.reads.len() < 2 || c.value.is_none() || c.fix.is_some() {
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
    // (cell ref, suggested raw, typed args). The third read itself is NOT stored in the
    // document: a later re-validation must not raise flags from it.
    let mut suggest: Vec<(String, String, Vec<(String, String)>)> = Vec::new();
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
                // Two of three: the third read sides with B against the value in effect.
                if third.p_min >= MIN_SHARE
                    && !third.raw.is_empty()
                    && let Some(b) = c.reads.get(1)
                    && canon(&third.raw) == canon(&b.raw)
                    && canon(&third.raw) != canon(&c.raw)
                    && let Some(args) = typed_args(col.role, &b.raw, col.cur.as_deref())
                {
                    suggest.push((key, b.raw.clone(), args));
                }
            }
        }
    }
    // Only the disagreement flag of that same cell gets the suggestion.
    for f in doc.flags.iter_mut().filter(|f| f.is_open() && f.suggestion.is_none() && f.reason == REASON && f.severity == Severity::Error) {
        if let Some((_, s, args)) = f.cell.as_ref().and_then(|c| suggest.iter().find(|(k, _, _)| k == c)) {
            f.suggestion = Some(s.clone());
            f.args.extend(args.iter().cloned());
            f.args.insert(BY.into(), TAG.into());
        }
    }
    st.suggestions = suggest.len() as u32;
    st.ms = t0.elapsed().as_millis() as u64;
    st
}

/// The flag a third read answers: the two readers disagree on this cell.
pub const REASON: &str = "agr_disagree";
/// Arg naming who made the suggestion.
pub const BY: &str = "suggested_by";
/// Typed suggestion args read by `model::apply_decision` (Accept).
pub const TYPED_ARGS: &[&str] = &["suggestion_minor", "suggestion_scale", "suggestion_iso", "suggestion_int", "suggestion_text"];

/// `apply_decision`'s typed suggestion for `raw` in a column of `role`, or `None` when the
/// strict parsers refuse it (then no suggestion is offered at all).
fn typed_args(role: Role, raw: &str, cur: Option<&str>) -> Option<Vec<(String, String)>> {
    let v = crate::parse_value(role, raw, cur, true)?;
    Some(match v {
        model::Value::Money { minor, scale } => vec![("suggestion_minor".into(), minor), ("suggestion_scale".into(), scale.to_string())],
        model::Value::Date { iso, .. } => vec![("suggestion_iso".into(), iso)],
        model::Value::Int { v } => vec![("suggestion_int".into(), v)],
        model::Value::Text { s } => vec![("suggestion_text".into(), s)],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::build::{doc, table};
    use model::{Read, Shape};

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
