//! The only code allowed to write a `fix` (cells, fields, words). Every change keeps the original.

use crate::{Document, Fix, FixBy, Flag, FlagStatus, Severity, Target, Value};

#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    /// Take the flag's typed suggestion.
    Accept,
    /// The original is right: close the flag, change nothing.
    Keep,
    /// The user typed a new value (already parsed by the caller).
    Edit { raw: String, value: Value },
    /// Undo: remove any fix and reopen the flag.
    Reopen,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecisionError {
    NoSuchFlag,
    NoSuggestion,
    /// Table-level flags cannot be accepted or edited, only kept.
    NotACell,
    NoSuchCell,
}

/// Where a fix lives, with the original text it replaces.
fn slot<'a>(doc: &'a mut Document, t: &Target) -> Option<(&'a mut Option<Fix>, String)> {
    match t {
        Target::Cell(r) => doc.cell_mut(r).map(|c| {
            let raw = c.raw.clone();
            (&mut c.fix, raw)
        }),
        Target::Field(k) => doc.fields.iter_mut().find(|f| &f.key == k).map(|f| {
            let raw = f.raw.clone();
            (&mut f.fix, raw)
        }),
        Target::Word(p, i) => doc.pages.iter_mut().find(|pg| pg.i == *p).and_then(|pg| pg.words.get_mut(*i)).map(|w| {
            let raw = w.text.clone();
            (&mut w.fix, raw)
        }),
    }
}

pub fn apply_decision(doc: &mut Document, flag_id: &str, d: Decision) -> Result<(), DecisionError> {
    let fi = doc.flags.iter().position(|f| f.id == flag_id).ok_or(DecisionError::NoSuchFlag)?;
    let flag = doc.flags[fi].clone();
    let target = flag.target();
    let reason = flag.reason.clone();
    let status = match d {
        Decision::Keep => FlagStatus::Kept,
        Decision::Reopen => {
            if let Some(t) = &target
                && let Some((fix, _)) = slot(doc, t)
            {
                *fix = None;
            }
            // Undoing a hand edit restores the original and leaves nothing to review:
            // the `user` flag goes away entirely (owner/manager decision, 2026-11-04).
            if flag.check == "user" {
                doc.flags.remove(fi);
                crate::recompute_summary(doc);
                return Ok(());
            }
            FlagStatus::Open
        }
        Decision::Accept => {
            let t = target.ok_or(DecisionError::NotACell)?;
            let raw = flag.suggestion.clone().ok_or(DecisionError::NoSuggestion)?;
            let value = suggestion_value(&flag).ok_or(DecisionError::NoSuggestion)?;
            let (fix, original) = slot(doc, &t).ok_or(DecisionError::NoSuchCell)?;
            *fix = Some(Fix { original, value, raw, reason, by: FixBy::Accepted });
            FlagStatus::Accepted
        }
        Decision::Edit { raw, value } => {
            let t = target.ok_or(DecisionError::NotACell)?;
            let (fix, original) = slot(doc, &t).ok_or(DecisionError::NoSuchCell)?;
            *fix = Some(Fix { original, value, raw, reason: "user".into(), by: FixBy::User });
            FlagStatus::Edited
        }
    };
    doc.flags[fi].status = status;
    crate::recompute_summary(doc);
    Ok(())
}

/// The user edits a cell, field or word that has no flag (F2 anywhere). A `user` flag
/// records it, so the edit appears in the Review sheet with its original and can be undone
/// (`Decision::Reopen` on the returned flag id). An existing user flag on the same target is reused.
pub fn user_edit(doc: &mut Document, target: &str, raw: String, value: Value) -> Result<String, DecisionError> {
    let t = Target::parse(target).ok_or(DecisionError::NoSuchCell)?;
    slot(doc, &t).ok_or(DecisionError::NoSuchCell)?;
    let id = match doc.flags.iter().find(|f| f.check == "user" && f.cell.as_deref() == Some(target)) {
        Some(f) => f.id.clone(),
        None => {
            let n = doc.flags.iter().filter_map(|f| f.id.strip_prefix('u')?.parse::<u32>().ok()).max().map_or(0, |m| m + 1);
            let mut f = Flag::new("user", "user_edit");
            f.id = format!("u{n}");
            f.cell = Some(target.to_string());
            f.severity = Severity::Warn;
            doc.flags.push(f);
            format!("u{n}")
        }
    };
    apply_decision(doc, &id, Decision::Edit { raw, value })?;
    Ok(id)
}

/// Typed suggestion stored in `args["suggestion_minor"]` / `args["suggestion_scale"]` (money)
/// or `args["suggestion_iso"]` (dates). Checks that suggest must fill these.
fn suggestion_value(f: &crate::Flag) -> Option<Value> {
    if let Some(minor) = f.args.get("suggestion_minor") {
        let scale = f.args.get("suggestion_scale").and_then(|s| s.parse().ok()).unwrap_or(0);
        return Some(Value::Money { minor: minor.clone(), scale });
    }
    if let Some(iso) = f.args.get("suggestion_iso") {
        return Some(Value::Date { iso: iso.clone(), cal: crate::Calendar::Gregorian });
    }
    if let Some(s) = f.args.get("suggestion_text") {
        return Some(Value::Text { s: s.clone() });
    }
    f.args.get("suggestion_int").map(|v| Value::Int { v: v.clone() })
}
