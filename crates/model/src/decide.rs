//! The only code allowed to write `Cell::fix`. Every change keeps the original.

use crate::{Document, Fix, FixBy, FlagStatus, Value};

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

pub fn apply_decision(doc: &mut Document, flag_id: &str, d: Decision) -> Result<(), DecisionError> {
    let fi = doc.flags.iter().position(|f| f.id == flag_id).ok_or(DecisionError::NoSuchFlag)?;
    let flag = doc.flags[fi].clone();
    let cell_ref = flag.cell_ref();
    let reason = flag.reason.clone();
    let status = match d {
        Decision::Keep => FlagStatus::Kept,
        Decision::Reopen => {
            if let Some(r) = &cell_ref
                && let Some(c) = doc.cell_mut(r)
            {
                c.fix = None;
            }
            FlagStatus::Open
        }
        Decision::Accept => {
            let r = cell_ref.ok_or(DecisionError::NotACell)?;
            let raw = flag.suggestion.clone().ok_or(DecisionError::NoSuggestion)?;
            let value = suggestion_value(&doc.flags[fi]).ok_or(DecisionError::NoSuggestion)?;
            let c = doc.cell_mut(&r).ok_or(DecisionError::NoSuchCell)?;
            c.fix = Some(Fix { original: c.raw.clone(), value, raw, reason, by: FixBy::Accepted });
            FlagStatus::Accepted
        }
        Decision::Edit { raw, value } => {
            let r = cell_ref.ok_or(DecisionError::NotACell)?;
            let c = doc.cell_mut(&r).ok_or(DecisionError::NoSuchCell)?;
            c.fix = Some(Fix { original: c.raw.clone(), value, raw, reason: "user".into(), by: FixBy::User });
            FlagStatus::Edited
        }
    };
    doc.flags[fi].status = status;
    crate::recompute_summary(doc);
    Ok(())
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
    f.args.get("suggestion_int").map(|v| Value::Int { v: v.clone() })
}
