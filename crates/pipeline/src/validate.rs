//! Typed values from raw text (strict parsers) and re-running the checks.

use std::collections::{HashMap, HashSet};

use model::{CHECKS, Calendar, CellRef, Document, Flag, FlagStatus, Role, Value, recompute_summary};
use numparse::{CurrencyRules, Sides, parse_amount_in, parse_date, parse_int};

/// Parse `raw` for a column role. `None` = could not parse (the checks flag it).
pub fn parse_value(role: Role, raw: &str, cur: Option<&str>, dmy: bool) -> Option<Value> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    match role {
        // Dr/Cr markers by the column's role (a debit stays positive). A single letter is read
        // here too; the numbers check flags it unless the column confirms it.
        r if r.is_money() => parse_amount_in(raw, CurrencyRules::for_code(cur), Sides::column(r, true))
            .ok()
            .map(|a| Value::Money { minor: a.money.minor_string(), scale: a.money.scale }),
        Role::Date => parse_date(raw, dmy).ok().map(|d| Value::Date { iso: d.iso(), cal: d.cal }),
        Role::Serial => parse_int(raw).map(|(v, _)| Value::Int { v: v.to_string() }),
        _ => Some(Value::Text { s: raw.to_string() }),
    }
}

/// Day-before-month unless some cell in the column only parses as month/day.
pub fn column_dmy<'a>(raws: impl Iterator<Item = &'a str>) -> bool {
    let (mut dmy, mut mdy) = (0, 0);
    for r in raws {
        match (parse_date(r, true), parse_date(r, false)) {
            (Ok(_), Err(_)) => dmy += 1,
            (Err(_), Ok(_)) => mdy += 1,
            _ => {}
        }
    }
    mdy <= dmy
}

/// `raw` as a typed suggestion for this cell (the args `model::apply_decision` reads), by the
/// column's strict parser. `None` when it does not parse or has no typed form (a Hijri date:
/// a suggestion's date is read back as Gregorian).
pub(crate) fn typed_suggestion(doc: &Document, c: &CellRef, raw: &str) -> Option<Vec<(String, String)>> {
    let t = doc.table(&c.table)?;
    let ci = t.columns.iter().position(|x| x.key == c.col)?;
    let col = &t.columns[ci];
    let dmy = column_dmy(t.rows.iter().filter_map(|r| r.cells.get(ci)).map(|c| c.raw.as_str()));
    // A reading the number check would itself question (misplaced separators …) is no suggestion.
    if col.role.is_money()
        && !parse_amount_in(raw.trim(), CurrencyRules::for_code(col.cur.as_deref()), Sides::column(col.role, false)).is_ok_and(|a| a.issues.is_empty())
    {
        return None;
    }
    match parse_value(col.role, raw, col.cur.as_deref(), dmy)? {
        Value::Money { minor, scale } => Some(vec![("suggestion_minor".into(), minor), ("suggestion_scale".into(), scale.to_string())]),
        Value::Date { iso, cal: Calendar::Gregorian } => Some(vec![("suggestion_iso".into(), iso)]),
        Value::Int { v } => Some(vec![("suggestion_int".into(), v)]),
        _ => None,
    }
}

/// The page-template suggestion of `old` carried to the re-raised flag `f`. Never trusted as
/// stored (it may come from the worker): it must still be reader B's reading of an unchanged
/// cell, and its typed value is parsed again here. Dropped when the cell was changed since.
fn carry_suggestion(doc: &Document, f: &mut Flag, old: &Flag) {
    use crate::harvest::{SUGGESTED_AGAINST, SUGGESTED_BY};
    let (None, Some(s), Some(by)) = (&f.suggestion, &old.suggestion, old.args.get(SUGGESTED_BY)) else { return };
    if by != engine_indic_digits::harvest::TAG {
        return;
    }
    let Some(cref) = f.cell_ref() else { return };
    let Some(cell) = doc.cell(&cref) else { return };
    let current = old.args.get(SUGGESTED_AGAINST).is_some_and(|a| *a == cell.raw) && cell.reads.get(1).is_some_and(|b| b.raw == *s);
    if !current || (old.status == FlagStatus::Open && cell.fix.is_some()) {
        return;
    }
    if let Some(typed) = typed_suggestion(doc, &cref, s) {
        f.suggestion = Some(s.clone());
        f.args.extend(typed);
        f.args.insert(SUGGESTED_BY.into(), by.clone());
        f.args.insert(SUGGESTED_AGAINST.into(), cell.raw.clone());
    }
}

/// Run every registered check again and merge with the existing flags:
/// - a flag the checks still raise keeps its id and status (kept stays kept);
/// - a decided flag (accepted/kept/edited) that is no longer raised stays, as history;
/// - an open flag that is no longer raised is resolved and dropped;
/// - `pipeline` flags (reader problems) and `user` flags (hand edits) always stay.
pub fn revalidate(doc: &mut Document) {
    // A flag's identity across re-runs. Table- and page-level flags are told apart by their stable
    // column key or page: without them, a problem in one column would hide the same in another.
    // A reader's flag on a text line has no cell: its crop tells one line from another.
    let key = |f: &Flag| {
        let line = (f.check == "pipeline").then(|| f.crop_ref.as_ref().map(|c| (c.page, c.bbox))).flatten();
        (f.check.clone(), f.cell.clone(), f.reason.clone(), f.args.get("col").cloned(), f.args.get("page").cloned(), line)
    };
    // The next free id. Ids this large never come from counting: renumber instead of wrapping
    // onto an id that is already in use (a decision would then hit the wrong flag).
    let highest = doc.flags.iter().filter_map(|f| f.id.strip_prefix('f')?.parse::<u64>().ok()).max();
    let mut next_id = match highest.map(|m| m.checked_add(1)) {
        None => 0,
        Some(Some(n)) => n,
        Some(None) => {
            for (i, f) in doc.flags.iter_mut().enumerate() {
                f.id = format!("f{i}");
            }
            doc.flags.len() as u64
        }
    };
    let old: HashMap<_, Flag> = doc.flags.iter().map(|f| (key(f), f.clone())).collect();
    let mut fresh: Vec<Flag> = Vec::new();
    let mut seen: HashSet<_> = HashSet::new();
    let mut checks: Vec<_> = CHECKS.iter().collect();
    checks.sort_by_key(|c| c.id());
    for c in checks {
        for mut f in c.run(doc) {
            f.check = c.id().to_string();
            let k = key(&f);
            if seen.contains(&k) {
                continue;
            }
            match old.get(&k) {
                Some(o) => {
                    f.id = o.id.clone();
                    f.status = o.status.clone();
                    // A suggestion added after the checks (page templates) survives re-runs.
                    carry_suggestion(doc, &mut f, o);
                }
                None => {
                    f.id = format!("f{next_id}");
                    next_id = next_id.saturating_add(1);
                }
            }
            seen.insert(k);
            fresh.push(f);
        }
    }
    for o in &doc.flags {
        let k = key(o);
        if !seen.contains(&k) && (o.check == "pipeline" || o.check == "user" || o.status != FlagStatus::Open) {
            seen.insert(k);
            fresh.push(o.clone());
        }
    }
    // Review order: errors first, then by position in the document.
    let pos: HashMap<String, usize> = doc
        .tables
        .iter()
        .flat_map(|t| t.rows.iter().flat_map(move |r| r.cells.iter().map(move |c| format!("{}/{}/{}", t.id, r.id, c.col))))
        .enumerate()
        .map(|(i, k)| (k, i))
        .collect();
    fresh.sort_by_key(|f| {
        let p = f.cell.as_ref().and_then(|c| pos.get(c)).copied().unwrap_or(0);
        (f.severity.clone() as u8, p, f.check.clone(), f.reason.clone())
    });
    doc.flags = fresh;
    recompute_summary(doc);
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::build::{doc, table};
    use model::{Role, Shape};

    #[test]
    fn the_largest_flag_id_cannot_wrap_onto_another_flag() {
        let mut d = doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Amount)], &[&["1,000"]])]);
        let mut top = Flag::new("pipeline", "pipe_text_unclear").on_table("t0");
        top.id = format!("f{}", u64::MAX);
        let mut low = Flag::new("pipeline", "pipe_no_grid").on_table("t0");
        low.id = "f0".into();
        d.flags = vec![top, low];
        revalidate(&mut d);
        let mut ids: Vec<&str> = d.flags.iter().map(|f| f.id.as_str()).collect();
        let n = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), n, "ids stay unique");
        assert!(d.flags.iter().all(|f| f.id != format!("f{}", u64::MAX)));
    }

    #[test]
    fn the_same_problem_in_two_columns_stays_two_flags() {
        let mut d = doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Amount)], &[&["1,000"]])]);
        let flag = |col: &str, id: &str, status: FlagStatus| {
            let mut f = Flag::new("user", "same_reason").on_table("t0").arg("col", col);
            f.id = id.into();
            f.status = status;
            f
        };
        d.flags = vec![flag("a", "f0", FlagStatus::Kept), flag("b", "f1", FlagStatus::Open)];
        revalidate(&mut d);
        assert_eq!(d.flags.iter().filter(|f| f.reason == "same_reason").count(), 2);
        assert!(d.flags.iter().any(|f| f.id == "f1" && f.is_open()), "deciding one never closes the other");
    }

    #[test]
    fn flags_on_different_text_lines_stay_apart() {
        let mut d = doc(vec![]);
        let line = |y: u32, id: &str| {
            let crop = model::CropRef { page: 0, bbox: [10, y, 200, 30], sha256: None };
            let mut f = Flag::new("pipeline", "pipe_text_number").arg("raw", "line").crop(Some(&crop)).warn();
            f.id = id.into();
            f
        };
        d.flags = vec![line(100, "p0"), line(200, "p1"), line(300, "p2")];
        revalidate(&mut d);
        revalidate(&mut d);
        assert_eq!(d.flags.iter().filter(|f| f.reason == "pipe_text_number" && f.is_open()).count(), 3);
    }

    #[test]
    fn user_and_pipeline_flags_survive_revalidation() {
        let mut d = doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Amount)], &[&["1,000"]])]);
        let mut u = Flag::new("user", "user_note").on_table("t0");
        u.id = "f7".into();
        let mut p = Flag::new("pipeline", "pipe_text_unclear").on_table("t0");
        p.id = "p0".into();
        d.flags = vec![u.clone(), p.clone()];
        revalidate(&mut d);
        revalidate(&mut d);
        assert!(d.flags.iter().any(|f| f.check == "user" && f.id == "f7" && f.is_open()));
        assert!(d.flags.iter().any(|f| f.check == "pipeline" && f.id == "p0"));
    }
}
