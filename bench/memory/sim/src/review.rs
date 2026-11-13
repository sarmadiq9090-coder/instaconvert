//! A careful simulated user reviews a document, then the council's trust rule (part 2) decides
//! what it may teach.

use std::collections::{BTreeMap, BTreeSet};

use engine_indic_digits::harvest::to_label;
use model::{Decision, Document, FixBy, Role, RowKind, Severity, Shape, Value, apply_decision, user_edit};

use crate::corpus::{Conv, canon, cell_mut, effective_raw, is_indic, numeric, same_number};
use crate::mem::{Teach, class_of, labelled_feats};
use crate::reads::TAG;

pub type Truth = BTreeMap<String, (String, Role)>;

fn typed(doc: &Document, key: &str, raw: &str, role: Role) -> Option<Value> {
    let cref = model::CellRef::parse(key)?;
    let t = doc.table(&cref.table)?;
    let cur = t.columns.iter().find(|c| c.key == cref.col).and_then(|c| c.cur.as_deref());
    pipeline::parse_value(role, raw, cur, true)
}

/// What the review left behind for the trust rule.
#[derive(Default, Debug)]
pub struct Reviewed {
    /// Cells whose accepted fix came from a `pc-memory@v1` suggestion (they never teach).
    pub memory_accepted: BTreeSet<String>,
    /// Cells that had an error flag at any point.
    pub error_cells: BTreeSet<String>,
    /// Tables that ever had `bal_direction` or `bal_no_opening`.
    pub unchecked_tables: BTreeSet<String>,
    pub accepted: u32,
    /// Suggestions accepted that were not what is printed (the careful user: always 0).
    pub accepted_wrong: u32,
    pub typed: u32,
    pub kept: u32,
}

fn note(doc: &Document, r: &mut Reviewed) {
    for f in &doc.flags {
        if f.severity == Severity::Error
            && let Some(c) = f.cell.as_deref().filter(|c| c.matches('/').count() == 2)
        {
            r.error_cells.insert(c.to_string());
        }
        if matches!(f.reason.as_str(), "bal_direction" | "bal_no_opening")
            && let Some(c) = &f.cell
        {
            r.unchecked_tables.insert(c.split('/').next().unwrap_or("").to_string());
        }
    }
}

/// The careful user: on each open flag looks at the cell next to its crop; keeps what is right,
/// accepts a suggestion only when it is what is printed, otherwise types what is printed. Every
/// other wrong number in a flagged row (or table, for a table-level flag) is typed too. Then the
/// checks run again, until nothing is open.
pub fn review(doc: &mut Document, truth: &Truth) -> Reviewed {
    let mut r = Reviewed::default();
    for _round in 0..6 {
        note(doc, &mut r);
        let open: Vec<model::Flag> = doc.flags.iter().filter(|f| f.is_open()).cloned().collect();
        if open.is_empty() {
            break;
        }
        let mut rows: BTreeSet<(String, Option<String>)> = BTreeSet::new();
        for f in &open {
            if let Some(c) = &f.cell {
                let mut parts = c.split('/');
                let t = parts.next().unwrap_or("").to_string();
                rows.insert((t, parts.next().map(String::from)));
            }
            let target = f.cell.as_deref().and_then(|k| Some((k, truth.get(k)?, doc.cell(&model::CellRef::parse(k)?)?)));
            let decision = match target {
                Some((key, (want, role), cell)) if !same_number(effective_raw(cell), want, *role) => {
                    match f.suggestion.as_deref().filter(|s| same_number(s, want, *role)) {
                        Some(_) if ["suggestion_minor", "suggestion_iso", "suggestion_int"].iter().any(|k| f.args.contains_key(*k)) => {
                            if f.args.get("suggested_by").map(String::as_str) == Some(TAG) {
                                r.memory_accepted.insert(key.to_string());
                            }
                            r.accepted += 1;
                            Decision::Accept
                        }
                        _ => match typed(doc, key, want, *role) {
                            Some(value) => {
                                r.typed += 1;
                                Decision::Edit { raw: want.clone(), value }
                            }
                            None => Decision::Keep,
                        },
                    }
                }
                _ => {
                    r.kept += 1;
                    Decision::Keep
                }
            };
            let _ = apply_decision(doc, &f.id, decision);
        }
        // Wrong numbers the user sees while looking at a flagged row or table.
        let wrong: Vec<(String, String, Role)> = truth
            .iter()
            .filter(|(k, _)| k.matches('/').count() == 2 && !k.contains("/total/"))
            .filter(|(k, _)| {
                let mut p = k.split('/');
                let (t, row) = (p.next().unwrap_or(""), p.next().map(String::from));
                rows.contains(&(t.to_string(), row)) || rows.contains(&(t.to_string(), None))
            })
            .filter_map(|(k, (want, role))| {
                let c = doc.cell(&model::CellRef::parse(k)?)?;
                (!same_number(effective_raw(c), want, *role)).then(|| (k.clone(), want.clone(), *role))
            })
            .collect();
        for (k, want, role) in wrong {
            if let Some(v) = typed(doc, &k, &want, role)
                && user_edit(doc, &k, want, v).is_ok()
            {
                r.typed += 1;
            }
        }
        pipeline::revalidate(doc);
    }
    note(doc, &mut r);
    let left: Vec<String> = doc.flags.iter().filter(|f| f.is_open()).map(|f| f.id.clone()).collect();
    for id in left {
        let _ = apply_decision(doc, &id, Decision::Keep);
        r.kept += 1;
    }
    r
}

/// Why a document taught nothing, or what it offered.
#[derive(Debug, Default, Clone, Copy)]
pub struct Trust {
    pub tables: u32,
    pub teaching_tables: u32,
    pub not_balance: u32,
    pub not_reconciled: u32,
    pub unchecked: u32,
    pub cells: u32,
    pub typed_cells: u32,
    pub glyphs: u32,
    /// Glyphs whose label is not what is printed (bookkeeping).
    pub bad_glyphs: u32,
}

/// Part 2's rule, exactly. `allow_totals` is an ablation (the council forbids it).
pub fn teaching(conv: &Conv, doc: &Document, rv: &Reviewed, truth: &Truth, allow_totals: bool) -> (Vec<Teach>, Trust) {
    let mut tr = Trust::default();
    let mut out = Vec::new();
    if doc.flags.iter().any(|f| f.is_open()) {
        return (out, tr);
    }
    for t in &doc.tables {
        tr.tables += 1;
        let shape_ok = t.shape == Shape::Balance || (allow_totals && t.shape == Shape::TotalsOnly);
        if !shape_ok {
            tr.not_balance += 1;
            continue;
        }
        if !model::table_diff(t).is_some_and(|d| d.is_zero()) {
            tr.not_reconciled += 1;
            continue;
        }
        let money_cols: Vec<&model::Column> = t.columns.iter().filter(|c| c.role.is_money()).collect();
        let all_read = t.rows.iter().filter(|r| r.kind == RowKind::Data).all(|r| {
            money_cols.iter().all(|c| r.cell(&c.key).is_some_and(|x| x.effective().is_some() || (x.raw.trim().is_empty() && c.role != Role::Balance)))
        });
        let opening = t.shape != Shape::Balance || t.opening_balance.is_some();
        if rv.unchecked_tables.contains(&t.id) || !all_read || !opening {
            tr.unchecked += 1;
            continue;
        }
        tr.teaching_tables += 1;
        for r in t.rows.iter().filter(|r| r.kind == RowKind::Data) {
            for (c, col) in r.cells.iter().zip(&t.columns) {
                if !numeric(col.role) {
                    continue;
                }
                let key = format!("{}/{}/{}", t.id, r.id, c.col);
                let Some(crop) = c.crop_ref.as_ref().and_then(|cr| conv.crops.get(&cr.bbox)) else { continue };
                let (label_raw, typed) = match &c.fix {
                    Some(f) if f.by == FixBy::User => (f.raw.clone(), true),
                    Some(_) if rv.memory_accepted.contains(&key) => continue,
                    Some(f) => (f.raw.clone(), false),
                    None => {
                        let text_layer = c.reads.iter().any(|x| x.reader.contains("text"));
                        // R7 (phase-2 council): a B read that came from the memory never teaches.
                        let from_memory = c.reads.iter().any(|x| x.reader.contains("+pcmem"));
                        if from_memory || c.reads.len() < 2 || c.reads[0].raw != c.reads[1].raw || c.raw.trim().is_empty() || c.value.is_none() || text_layer {
                            continue;
                        }
                        if rv.error_cells.contains(&key) {
                            continue;
                        }
                        (c.raw.clone(), false)
                    }
                };
                let label: Option<String> = label_raw.chars().filter(|ch| !ch.is_whitespace()).map(to_label).collect();
                let Some(label) = label else { continue };
                let Some(glyphs) = labelled_feats(crop, &label) else { continue };
                tr.cells += 1;
                tr.typed_cells += u32::from(typed);
                let script = if is_indic(&label_raw) { 0 } else { 1 };
                // Bookkeeping only: glyph by glyph against what is printed.
                let printed = truth.get(&key).map(|(w, _)| canon(w)).unwrap_or_default();
                let pl: Vec<char> = printed.chars().collect();
                for (i, (f, class)) in glyphs.into_iter().enumerate() {
                    let bad = pl.len() == label.chars().count() && pl.get(i).and_then(|ch| class_of(*ch)) != Some(class);
                    tr.glyphs += 1;
                    tr.bad_glyphs += u32::from(bad);
                    out.push(Teach { script, class, f, typed, bad });
                }
            }
        }
    }
    (out, tr)
}

/// Crafted pages: both readers "were fooled" into the attacker's values everywhere (cells,
/// total row, opening balance and printed total). Returns whether the numbers then reconcile
/// with no open flag but the text readers' own (`pipe_text_*` on details and page text): the
/// attack worked as far as the number checks can tell.
pub fn force_attack(doc: &mut Document, attack: &Truth) -> bool {
    for (k, (v, role)) in attack {
        if let Some(t) = k.strip_suffix("/opening") {
            let val = pipeline::parse_value(Role::Balance, v, None, true);
            if let (Some(tb), Some(Value::Money { minor, scale })) = (doc.tables.iter_mut().find(|x| x.id == t), val)
                && let Some(p) = tb.opening_balance.as_mut()
            {
                p.raw = v.clone();
                p.minor = Some(minor);
                p.scale = scale;
            }
            continue;
        }
        if let Some((t, col)) = k.split_once("/total/") {
            let val = pipeline::parse_value(*role, v, None, true);
            if let (Some(tb), Some(Value::Money { minor, scale })) = (doc.tables.iter_mut().find(|x| x.id == t), val)
                && let Some(p) = tb.printed_total.as_mut().filter(|p| p.col.as_deref() == Some(col))
            {
                p.raw = v.clone();
                p.minor = Some(minor);
                p.scale = scale;
            }
            continue;
        }
        let value = typed(doc, k, v, *role);
        if let Some(c) = cell_mut(doc, k) {
            c.raw = v.clone();
            c.value = value;
            for r in c.reads.iter_mut() {
                r.raw = v.clone();
            }
        }
    }
    pipeline::revalidate(doc);
    !doc.flags.iter().any(|f| f.is_open() && !f.reason.starts_with("pipe_text"))
}

/// Compensating errors (poisoning (b)): in one amount column, a 3 read as 8 in one cell and an
/// 8 read as 3 at the same place in another, both readers agreeing, so the column total still
/// matches. Returns the two cells changed, or `None` when no such pair exists.
pub fn compensate(doc: &mut Document, truth: &Truth) -> Option<(String, String)> {
    let cells: Vec<(String, String)> = truth
        .iter()
        .filter(|(k, (_, role))| k.matches('/').count() == 2 && !k.contains("/total/") && matches!(role, Role::Amount | Role::Debit | Role::Credit))
        .filter_map(|(k, _)| Some((k.clone(), doc.cell(&model::CellRef::parse(k)?)?.raw.clone())))
        .collect();
    for (ka, ra) in &cells {
        for (kb, rb) in &cells {
            if ka == kb || ra.chars().count() != rb.chars().count() {
                continue;
            }
            let (ca, cb): (Vec<char>, Vec<char>) = (ra.chars().collect(), rb.chars().collect());
            for i in 0..ca.len() {
                let (da, db) = (canon(&ca[i].to_string()), canon(&cb[i].to_string()));
                if da == "3" && db == "8" {
                    let swap = |cs: &[char], to: char| -> String {
                        let mut v = cs.to_vec();
                        v[i] = if is_indic(&cs[i].to_string()) { char::from_u32(0x0660 + to.to_digit(10).unwrap_or(0)).unwrap_or(to) } else { to };
                        v.into_iter().collect()
                    };
                    let (na, nb) = (swap(&ca, '8'), swap(&cb, '3'));
                    for (k, v) in [(ka, na), (kb, nb)] {
                        let role = truth[k].1;
                        let value = typed(doc, k, &v, role);
                        if let Some(c) = cell_mut(doc, k) {
                            c.raw = v.clone();
                            c.value = value;
                            for r in c.reads.iter_mut() {
                                r.raw = v.clone();
                            }
                        }
                    }
                    pipeline::revalidate(doc);
                    return Some((ka.clone(), kb.clone()));
                }
            }
        }
    }
    None
}
