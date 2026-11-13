//! Using the memory: conversion to IndicB's `Templates` and the first sitting's suggest-only
//! third read (`pc-memory@v1`). The second sitting dropped user-facing suggestions; [`suggest`]
//! stays as a library function for the simulation. Nothing here can change a value: a
//! [`Suggestion`] is text plus a distance. The phase-2 read is [`crate::phase2`].

use engine_indic_digits::Templates;
use ocr_common::Crop;

use crate::TAG;
use crate::calib::calibration;
use crate::memory::Memory;
use crate::row::{dequantize, dist2};
use crate::teach::{Script, glyph_features, printed};

/// A memory read of one crop.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    /// In the crop's script (Arabic-Indic digits for [`Script::ArabicIndic`]).
    pub raw: String,
    /// Lowest kNN vote share over the glyphs.
    pub p_min: f32,
    /// Largest, over the glyphs, distance to the nearest active exemplar of the class the glyph
    /// was read as (squared L2).
    pub distance: f32,
}

impl Suggestion {
    /// As a third-opinion read tagged [`TAG`]; never put into `Cell::reads`.
    pub fn read(&self) -> model::Read {
        model::Read { reader: TAG.into(), raw: self.raw.clone(), p_min: self.p_min, alts: vec![] }
    }
}

/// Read `crop` with `t` (memory templates), or `None` when it has no glyphs, `t` is empty, or
/// any glyph is farther than `max_distance` from every exemplar of the class its kNN vote names
/// (the R3 form of the cut-off: with few exemplars per class the vote can name a class whose
/// exemplars are all far, even when the nearest exemplar, of another class, is close).
pub fn suggest(t: &Templates, script: Script, crop: &Crop, max_distance: f32) -> Option<Suggestion> {
    if t.is_empty() || !max_distance.is_finite() || max_distance < 0.0 {
        return None;
    }
    let feats = glyph_features(crop);
    if feats.is_empty() {
        return None;
    }
    let (mut raw, mut p_min, mut distance) = (String::new(), 1.0f32, 0.0f32);
    for f in &feats {
        let (class, share, _) = t.classify(f);
        let nearest = t.x.iter().zip(&t.y).filter(|(_, y)| usize::from(**y) == class).map(|(x, _)| dist2(x, f)).fold(f32::INFINITY, f32::min);
        if !nearest.is_finite() || nearest > max_distance {
            return None;
        }
        raw.push(printed(script, class));
        p_min = p_min.min(share);
        distance = distance.max(nearest);
    }
    Some(Suggestion { raw, p_min, distance })
}

/// The active exemplars of both scripts as `Templates`, built once per conversion before any
/// pool work starts (never lazily inside a `OnceLock`). Empty while the memory is paused.
#[derive(Debug, Clone, Default)]
pub struct Recall {
    templates: [Option<Templates>; 2],
}

impl Recall {
    pub fn templates(&self, script: Script) -> Option<&Templates> {
        self.templates[script.idx()].as_ref()
    }

    /// [`suggest`] with this memory's templates and the script's calibrated cut-off
    /// ([`crate::Calibration::vote_distance`]).
    pub fn suggest(&self, script: Script, crop: &Crop) -> Option<Suggestion> {
        suggest(self.templates(script)?, script, crop, calibration(script).vote_distance())
    }

    pub fn is_empty(&self) -> bool {
        self.templates.iter().all(Option::is_none)
    }
}

impl Memory {
    /// Active exemplars of `script` as IndicB `Templates` (pending ones never vote). `None`
    /// while paused or when nothing is active. `used` stays 0: no strings produced these.
    pub fn templates(&self, script: Script) -> Option<Templates> {
        if self.is_paused() {
            return None;
        }
        let mut t = Templates::default();
        for (label, class) in self.classes[script.idx()].iter().enumerate() {
            for row in &class.active {
                t.push(dequantize(row), label as u8);
            }
        }
        (!t.is_empty()).then_some(t)
    }

    pub fn recall(&self) -> Recall {
        Recall { templates: Script::ALL.map(|s| self.templates(s)) }
    }
}
