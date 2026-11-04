//! Calling the registered reader engines on one page's cells.

use image::GrayImage;
use model::{CellJob, Digits, Gray, Hints, PageInput, Read, Role, Slot, engine};

/// Outcome of reading one batch of cells.
pub(crate) struct Reads {
    /// Per job index: reads in reader order (A first).
    pub by_cell: Vec<Vec<Read>>,
    /// Slots whose engine was missing or failed.
    pub missing: Vec<Slot>,
}

pub(crate) fn run(slots: &[Slot], page: u32, dpi: u32, img: &GrayImage, jobs: &[CellJob], digits: Digits) -> Reads {
    let mut by_cell: Vec<Vec<Read>> = vec![Vec::new(); jobs.iter().map(|j| j.idx + 1).max().unwrap_or(0)];
    let mut missing = Vec::new();
    if jobs.is_empty() {
        return Reads { by_cell, missing };
    }
    let gray = Gray { w: img.width(), h: img.height(), px: img.as_raw() };
    for &slot in slots {
        let Some(e) = engine(slot) else {
            missing.push(slot);
            continue;
        };
        let input = PageInput { page, dpi, image: Some(gray), chars: &[], cells: jobs };
        let mut sink: Vec<(usize, Read)> = Vec::new();
        if e.read(&input, &Hints { digits }, &mut sink).is_err() {
            missing.push(slot);
            continue;
        }
        for (i, r) in sink {
            if i < by_cell.len() {
                by_cell[i].push(r);
            }
        }
    }
    Reads { by_cell, missing }
}

/// Reader slots for a role.
pub(crate) fn slots_for(role: Role, digits: Digits) -> &'static [Slot] {
    match (role, digits) {
        (Role::Details | Role::Other, _) => &[Slot::Text],
        (_, Digits::Western) => &[Slot::NumA, Slot::NumB],
        (_, Digits::Indic) => &[Slot::IndicA, Slot::IndicB],
    }
}
