//! An online reading goes through the same review as any other reader, and says where it came
//! from. Pure: returns nothing for a document no online reader touched.
//!
//! - `onl_disagree`: the online reading of a cell differs from the local one. A number stays
//!   as the local reader read it until the user decides; the online value is only a suggestion.
//! - `onl_missing`: the online reader read nothing where the local reader read a number.
//! - `onl_text_digits`: a text cell differs in its digits (a reference inside the details).
//! - `onl_single`: a number only an online reader read. Nothing on this PC confirms it, and a
//!   model can write numbers that add up, so each one stays open until the user decides.
//! - `onl_only`: a table of text only an online reader read, so it has no number to hold it open.
//! - `onl_not_compared`: a note, the answer could not be matched to this table.

use linkme::distributed_slice;
use model::{CHECKS, Check, Document, Flag, Mode, Read, Reason, Role, RowKind};
use numparse::{CurrencyRules, digit_value, parse_amount, parse_date, parse_int};

pub struct Online;

#[distributed_slice(CHECKS)]
static ONLINE: &dyn Check = &Online;

const PREFIX: &str = "online-";

static REASONS: &[Reason] = &[
    Reason {
        key: "onl_disagree",
        ar: "قرأ جهازك «{a}» وقرأت {provider} «{b}»؛ قارن بالأصل",
        en: "Your PC read “{a}” and {provider} read “{b}”: compare with the original",
    },
    Reason {
        key: "onl_missing",
        ar: "قرأ جهازك «{a}» ولم تقرأ {provider} شيئًا هنا؛ قارن بالأصل",
        en: "Your PC read “{a}” and {provider} read nothing here: compare with the original",
    },
    Reason {
        key: "onl_text_digits",
        ar: "أرقام النص مختلفة: قرأ جهازك «{a}» وقرأت {provider} «{b}»",
        en: "The digits in this text differ: your PC read “{a}” and {provider} read “{b}”",
    },
    Reason {
        key: "onl_single",
        ar: "قرأت {provider} هذا الرقم وحدها، ولم يقرأه شيء على جهازك؛ قارنه بالأصل",
        en: "Only {provider} read this number; nothing on your PC read it: compare it with the original",
    },
    Reason {
        key: "onl_only",
        ar: "قرأت {provider} هذا الجدول وحدها، ولم يقرأه شيء على جهازك. قارن كل رقم بصورة الصفحة قبل الاعتماد عليه",
        en: "Only {provider} read this table; nothing on your PC read it. Compare every number with the page image before relying on it",
    },
    Reason {
        key: "onl_not_compared",
        ar: "لم تُطابَق إجابة {provider} مع هذا الجدول، فبقي كما قرأه جهازك",
        en: "The answer from {provider} could not be matched to this table, so it stays as your PC read it",
    },
];

fn provider(reader: &str) -> &str {
    match reader {
        "online-azure" => "Azure",
        "online-gemini" => "Gemini",
        "online-chat" => "Chat",
        other => other.strip_prefix(PREFIX).unwrap_or(other),
    }
}

fn is_online(r: &Read) -> bool {
    r.reader.starts_with(PREFIX)
}

fn digits(s: &str) -> String {
    s.chars().filter_map(digit_value).map(|(d, _)| char::from(b'0' + d)).collect()
}

/// `true` when two readings say the same for this role.
fn same(role: Role, a: &str, b: &str, rules: CurrencyRules) -> bool {
    let (a, b) = (a.trim(), b.trim());
    if a == b {
        return true;
    }
    if role.is_money() {
        return match (parse_amount(a, rules), parse_amount(b, rules)) {
            (Ok(x), Ok(y)) => x.money.same_value(y.money),
            _ => false,
        };
    }
    match role {
        Role::Date => match (parse_date(a, true), parse_date(b, true)) {
            (Ok(x), Ok(y)) => x.iso() == y.iso() && x.cal == y.cal,
            _ => false,
        },
        Role::Serial => matches!((parse_int(a), parse_int(b)), (Some((x, _)), Some((y, _))) if x == y),
        _ => digits(a) == digits(b),
    }
}

/// The typed arguments `model::apply_decision` reads, only for a reading the column's own
/// parsers accept without doubts.
fn typed_args(role: Role, raw: &str, rules: CurrencyRules) -> Option<Vec<(&'static str, String)>> {
    if role.is_money() {
        let a = parse_amount(raw.trim(), rules).ok().filter(|a| a.issues.is_empty())?;
        return Some(vec![("suggestion_minor", a.money.minor_string()), ("suggestion_scale", a.money.scale.to_string())]);
    }
    match role {
        Role::Date => parse_date(raw.trim(), true).ok().filter(|d| d.cal == model::Calendar::Gregorian).map(|d| vec![("suggestion_iso", d.iso())]),
        Role::Serial => parse_int(raw.trim()).map(|(v, _)| vec![("suggestion_int", v.to_string())]),
        _ => None,
    }
}

impl Check for Online {
    fn id(&self) -> &'static str {
        "online"
    }
    fn reasons(&self) -> &'static [Reason] {
        REASONS
    }
    fn run(&self, doc: &Document) -> Vec<Flag> {
        let mut out = Vec::new();
        for t in &doc.tables {
            let (mut any_online, mut any_local, mut only_by, mut held_open) = (false, false, None, false);
            for r in t.rows.iter().filter(|r| r.kind == RowKind::Data) {
                for col in &t.columns {
                    let Some(c) = r.cell(&col.key) else { continue };
                    let Some(on) = c.reads.iter().rev().find(|x| is_online(x)) else {
                        any_local |= !c.reads.is_empty() || !c.raw.trim().is_empty();
                        continue;
                    };
                    any_online = true;
                    if c.reads.iter().any(|x| !is_online(x)) {
                        any_local = true;
                    } else {
                        only_by = Some(on.reader.as_str());
                        // Nothing to compare with, and no reader here to say it is right.
                        let numeric = col.role.is_money() || matches!(col.role, Role::Date | Role::Serial | Role::Quantity);
                        if numeric && !on.raw.trim().is_empty() {
                            held_open = true;
                            let cref = model::CellRef::new(&t.id, &r.id, &col.key);
                            out.push(
                                Flag::new("online", "onl_single").at(&cref).crop(c.crop_ref.as_ref()).arg("provider", provider(&on.reader)).arg("a", &on.raw),
                            );
                        }
                        continue;
                    }
                    let rules = CurrencyRules::for_code(col.cur.as_deref());
                    if same(col.role, &c.raw, &on.raw, rules) {
                        continue;
                    }
                    let cref = model::CellRef::new(&t.id, &r.id, &col.key);
                    let numeric = col.role.is_money() || matches!(col.role, Role::Date | Role::Serial);
                    let base = |k: &str| Flag::new("online", k).at(&cref).crop(c.crop_ref.as_ref()).arg("provider", provider(&on.reader)).arg("a", &c.raw);
                    if numeric && on.raw.trim().is_empty() {
                        out.push(base("onl_missing"));
                    } else if numeric {
                        let mut f = base("onl_disagree").arg("b", &on.raw);
                        if let Some(args) = typed_args(col.role, &on.raw, rules) {
                            f = f.suggest(on.raw.trim());
                            for (k, v) in args {
                                f = f.arg(k, v);
                            }
                        }
                        out.push(f);
                    } else {
                        out.push(base("onl_text_digits").arg("b", &on.raw).warn());
                    }
                }
            }
            if let (Some(reader), false, false) = (only_by, any_local, held_open) {
                let first = t.rows.iter().flat_map(|r| &r.cells).find_map(|c| c.crop_ref.as_ref());
                out.push(Flag::new("online", "onl_only").on_table(&t.id).crop(first).arg("provider", provider(reader)));
            } else if !any_online && doc.mode == Mode::Online && !t.rows.is_empty() {
                let by = doc.readers.iter().find(|r| r.id.starts_with(PREFIX)).map_or("online", |r| r.id.as_str());
                out.push(Flag::new("online", "onl_not_compared").on_table(&t.id).arg("provider", provider(by)).info());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::build::{doc, table};
    use model::{ReaderInfo, Severity, Shape};

    fn rd(reader: &str, raw: &str) -> Read {
        Read { reader: reader.into(), raw: raw.into(), p_min: 0.9, alts: vec![] }
    }

    fn one(role: Role, local: &str, online: Option<&str>) -> Document {
        let mut t = table("t0", Shape::NoTotal, &[("x", role)], &[&[local]]);
        let c = &mut t.rows[0].cells[0];
        c.reads = vec![rd("ppocr-v6s", local)];
        if let Some(o) = online {
            c.reads.push(rd("online-azure", o));
        }
        let mut d = doc(vec![t]);
        d.mode = Mode::Online;
        d.readers.push(ReaderInfo { id: "online-azure".into(), sha256: None });
        d
    }

    #[test]
    fn nothing_for_an_offline_document() {
        let mut d = one(Role::Amount, "10.00", None);
        d.mode = Mode::Fast;
        d.readers.clear();
        assert!(Online.run(&d).is_empty());
    }

    #[test]
    fn the_same_number_written_differently_is_no_flag() {
        for (a, b) in [("1,000.00", "1000.00"), ("١٠٠٠", "1000"), ("10.00", " 10.00 ")] {
            assert!(Online.run(&one(Role::Amount, a, Some(b))).is_empty(), "{a} {b}");
        }
        assert!(Online.run(&one(Role::Date, "02/01/2026", Some("2026-01-02"))).is_empty());
        assert!(Online.run(&one(Role::Serial, "12", Some("١٢"))).is_empty());
    }

    #[test]
    fn a_different_number_is_an_open_error_with_a_typed_suggestion() {
        let f = Online.run(&one(Role::Amount, "10.00", Some("16.00")));
        assert_eq!(f.len(), 1);
        assert_eq!((f[0].reason.as_str(), f[0].severity.clone(), f[0].suggestion.as_deref()), ("onl_disagree", Severity::Error, Some("16.00")));
        assert_eq!(f[0].args["provider"], "Azure");
        assert_eq!(f[0].args["suggestion_minor"], "1600");
        assert_eq!(f[0].args["suggestion_scale"], "2");
        assert_eq!(f[0].cell.as_deref(), Some("t0/r0/x"));
    }

    #[test]
    fn a_reading_that_does_not_parse_is_flagged_without_a_suggestion() {
        let f = Online.run(&one(Role::Amount, "10.00", Some("ten")));
        assert_eq!((f[0].reason.as_str(), f[0].suggestion.as_deref()), ("onl_disagree", None));
    }

    #[test]
    fn nothing_read_where_a_number_was_is_flagged() {
        assert_eq!(Online.run(&one(Role::Amount, "10.00", Some("")))[0].reason, "onl_missing");
        assert!(Online.run(&one(Role::Amount, "", Some(""))).is_empty());
    }

    #[test]
    fn text_is_flagged_only_when_its_digits_differ() {
        assert!(Online.run(&one(Role::Details, "transfer", Some("Transfer."))).is_empty());
        let f = Online.run(&one(Role::Details, "ref 123", Some("ref 128")));
        assert_eq!((f[0].reason.as_str(), f[0].severity.clone()), ("onl_text_digits", Severity::Warn));
    }

    #[test]
    fn every_number_only_online_read_stays_open() {
        let mut t = table("online0x0", Shape::NoTotal, &[("c0", Role::Details), ("c1", Role::Amount)], &[&["cash", "10.00"], &["fee", "2.50"]]);
        for r in &mut t.rows {
            for c in &mut r.cells {
                c.reads = vec![rd("online-gemini", &c.raw.clone())];
            }
        }
        let mut d = doc(vec![t]);
        d.mode = Mode::Online;
        let f = Online.run(&d);
        assert_eq!(f.iter().map(|x| x.cell.as_deref().unwrap()).collect::<Vec<_>>(), ["online0x0/r0/c1", "online0x0/r1/c1"]);
        assert!(f.iter().all(|x| x.reason == "onl_single" && x.severity == Severity::Error && x.is_open()));
        assert_eq!(f[0].args["provider"], "Gemini");
    }

    #[test]
    fn a_table_of_text_only_online_read_stays_open() {
        let mut t = table("online0x0", Shape::NoTotal, &[("c0", Role::Details)], &[&["cash"]]);
        t.rows[0].cells[0].reads = vec![rd("online-gemini", "cash")];
        let mut d = doc(vec![t]);
        d.mode = Mode::Online;
        let f = Online.run(&d);
        assert_eq!(f.len(), 1);
        assert_eq!((f[0].reason.as_str(), f[0].severity.clone(), f[0].cell.as_deref()), ("onl_only", Severity::Error, Some("online0x0")));
        assert!(f[0].is_open());
    }

    #[test]
    fn an_unmatched_table_is_a_note_only() {
        let f = Online.run(&one(Role::Amount, "10.00", None));
        assert_eq!((f[0].reason.as_str(), f[0].severity.clone()), ("onl_not_compared", Severity::Info));
        assert!(!f[0].is_open());
    }
}
