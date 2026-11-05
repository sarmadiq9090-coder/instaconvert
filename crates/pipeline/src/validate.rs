//! Typed values from raw text (strict parsers) and re-running the checks.

use std::collections::HashMap;

use model::{CHECKS, Document, Flag, FlagStatus, Role, Value, recompute_summary};
use numparse::{CurrencyRules, parse_amount, parse_date, parse_int};

/// Parse `raw` for a column role. `None` = could not parse (the checks flag it).
pub fn parse_value(role: Role, raw: &str, cur: Option<&str>, dmy: bool) -> Option<Value> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    match role {
        r if r.is_money() => parse_amount(raw, CurrencyRules::for_code(cur)).ok().map(|a| Value::Money { minor: a.money.minor_string(), scale: a.money.scale }),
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

/// Run every registered check again and merge with the existing flags:
/// - a flag the checks still raise keeps its id and status (kept stays kept);
/// - a decided flag (accepted/kept/edited) that is no longer raised stays, as history;
/// - an open flag that is no longer raised is resolved and dropped;
/// - `pipeline` flags (reader problems) and `user` flags (hand edits) always stay.
pub fn revalidate(doc: &mut Document) {
    let key = |f: &Flag| (f.check.clone(), f.cell.clone(), f.reason.clone());
    let old: HashMap<_, Flag> = doc.flags.iter().map(|f| (key(f), f.clone())).collect();
    let mut next_id = doc.flags.iter().filter_map(|f| f.id.strip_prefix('f')?.parse::<u32>().ok()).max().map_or(0, |m| m + 1);
    let mut fresh: Vec<Flag> = Vec::new();
    let mut checks: Vec<_> = CHECKS.iter().collect();
    checks.sort_by_key(|c| c.id());
    for c in checks {
        for mut f in c.run(doc) {
            f.check = c.id().to_string();
            let k = key(&f);
            if fresh.iter().any(|x| key(x) == k) {
                continue;
            }
            match old.get(&k) {
                Some(o) => {
                    f.id = o.id.clone();
                    f.status = o.status.clone();
                    // A page-template suggestion (added after the checks) survives re-runs with
                    // its typed args, so Accept still works; anything else is not carried.
                    if f.suggestion.is_none()
                        && o.suggestion.is_some()
                        && o.args.get(crate::harvest::BY).map(String::as_str) == Some(engine_indic_digits::harvest::TAG)
                    {
                        f.suggestion = o.suggestion.clone();
                        for k in crate::harvest::TYPED_ARGS.iter().chain([&crate::harvest::BY]) {
                            if let Some(v) = o.args.get(*k) {
                                f.args.insert((*k).to_string(), v.clone());
                            }
                        }
                    }
                }
                None => {
                    f.id = format!("f{next_id}");
                    next_id += 1;
                }
            }
            fresh.push(f);
        }
    }
    for o in &doc.flags {
        let still = fresh.iter().any(|f| key(f) == key(o));
        if !still && (o.check == "pipeline" || o.check == "user" || o.status != FlagStatus::Open) {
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
