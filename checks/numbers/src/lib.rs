//! Strict numbers. Every amount cell is re-parsed from its raw text; anything
//! the strict parser refuses or finds odd becomes a flag. Values never change here.
//!
//! Column rules on top of each cell:
//! - "1,234" / "1.234" read either way: the column's other amounts settle the convention
//!   (else the document's, else a no-decimals currency settles ","); unsettled → flag;
//!   settled against how the cell was read → flag. Never guessed.
//! - a cell with a different number of decimals from the rest of its column (the
//!   readers once dropped the last zero of «٣٤١٬٠٠٠٫٠٠»): fewer = error, more = warning.

use linkme::distributed_slice;
use model::walk::cells_with;
use model::{CHECKS, Check, Document, Flag, Reason, Role, Shape, Table};
use numparse::{AmountError, CurrencyRules, Issue, SepUse, parse_amount, separator_use};

pub struct Numbers;

#[distributed_slice(CHECKS)]
static NUMBERS: &dyn Check = &Numbers;

static REASONS: &[Reason] = &[
    Reason { key: "num_unparsed", ar: "تعذّرت قراءة الرقم «{raw}»", en: "Could not read the number “{raw}”" },
    Reason { key: "num_empty", ar: "خلية المبلغ فارغة", en: "The amount cell is empty" },
    Reason { key: "num_too_large", ar: "الرقم أطول من المسموح", en: "The number is too long" },
    Reason {
        key: "num_mixed_scripts", ar: "أرقام هندية وعربية مختلطة في خلية واحدة", en: "Western and Arabic-Indic digits mixed in one cell"
    },
    Reason { key: "num_bad_grouping", ar: "فواصل الآلاف في غير موضعها", en: "Thousands separators are misplaced" },
    Reason {
        key: "num_ambiguous_sep", ar: "لا يتضح هل الفاصلة عشرية أم للآلاف", en: "Unclear whether the separator is a decimal point or a thousands separator"
    },
    Reason {
        key: "num_bidi_marks", ar: "أُزيلت علامات اتجاه خفية من الرقم", en: "Hidden direction marks were removed from the number"
    },
    Reason {
        key: "num_unusual_sign",
        ar: "إشارة سالبة بصيغة غير معتادة (أقواس أو - في النهاية أو Cr/Dr)",
        en: "Negative sign in an unusual form (parentheses, trailing -, or Cr/Dr)",
    },
    Reason { key: "num_too_many_decimals", ar: "كسور عشرية لا تستعملها هذه العملة", en: "Decimals this currency does not use" },
    Reason {
        key: "num_sep_convention",
        ar: "في هذا العمود «{sep}» {meaning}، فالرقم «{raw}» يعني {alt} لا {read}",
        en: "In this column “{sep}” {meaning_en}, so “{raw}” means {alt}, not {read}",
    },
    Reason {
        key: "num_decimals_differ",
        ar: "عدد المراتب العشرية في «{raw}» ({got}) يخالف بقية العمود ({expected}): هل سقط رقم؟",
        en: "“{raw}” has {got} decimal places but the rest of the column has {expected}: was a digit lost?",
    },
];

const MONEY: [Role; 4] = [Role::Amount, Role::Debit, Role::Credit, Role::Balance];

/// (English, European) evidence among these texts; only amounts that parse cleanly
/// count ("35.13." says nothing about the column).
fn evidence<'a>(raws: impl Iterator<Item = &'a str>) -> (usize, usize) {
    // European forms always carry the parser's "ambiguous separator" note; nothing else.
    let clean = |r: &str| parse_amount(r.trim(), CurrencyRules { decimals: 6 }).is_ok_and(|a| a.issues.iter().all(|i| *i == Issue::AmbiguousSeparator));
    raws.filter(|r| clean(r)).fold((0, 0), |(e, u), r| match separator_use(r) {
        SepUse::English => (e + 1, u),
        SepUse::European => (e, u + 1),
        _ => (e, u),
    })
}

/// `Some(true)` = European, `Some(false)` = English, `None` = not settled (or conflicting).
fn settled((e, u): (usize, usize)) -> Option<bool> {
    match (e, u) {
        (e, 0) if e > 0 => Some(false),
        (0, u) if u > 0 => Some(true),
        _ => None,
    }
}

fn column_rules(doc: &Document, t: &Table, out: &mut Vec<Flag>) {
    let doc_ev = evidence(
        doc.tables
            .iter()
            .flat_map(|t| t.rows.iter().flat_map(move |r| t.columns.iter().filter(|c| MONEY.contains(&c.role)).filter_map(move |c| r.cell(&c.key))))
            .map(|c| c.raw.as_str()),
    );
    for col in t.columns.iter().filter(|c| MONEY.contains(&c.role)) {
        let rules = CurrencyRules::for_code(col.cur.as_deref());
        let cells: Vec<_> = t
            .rows
            .iter()
            .filter(|r| r.kind == model::RowKind::Data)
            .filter_map(|r| r.cell(&col.key).map(|c| (r, c)))
            .filter(|(_, c)| !c.raw.trim().is_empty())
            .collect();
        let european = settled(evidence(cells.iter().map(|(_, c)| c.raw.as_str()))).or_else(|| settled(doc_ev));
        let mut scales: Vec<(usize, u8)> = Vec::new();
        for (i, (r, c)) in cells.iter().enumerate() {
            let raw = c.raw.trim();
            let Ok(a) = parse_amount(raw, rules) else { continue };
            let f = |k: &str| Flag::new("numbers", k).at(&model::CellRef::new(&t.id, &r.id, &col.key)).crop(c.crop_ref.as_ref()).arg("raw", raw);
            match separator_use(raw) {
                SepUse::Ambiguous(sep) => {
                    // The parser read ',' as grouping and '.' as a decimal mark. A currency
                    // with no decimals makes '.' grouping whatever the column says.
                    let dot_groups = rules.decimals == 0 && sep == '.';
                    let other_reading = match (european, dot_groups) {
                        (_, true) | (Some(true), _) => true,
                        (Some(false), false) => false,
                        (None, false) if rules.decimals == 0 => false, // "1,234" in IQD: grouping
                        (None, false) => {
                            out.push(f("num_ambiguous_sep"));
                            continue;
                        }
                    };
                    if other_reading {
                        // ',' as decimal → "1.234"; '.' as grouping → "1234".
                        let text = if sep == ',' { raw.replace(',', ".") } else { raw.replace('.', "") };
                        let alt = parse_amount(&text, CurrencyRules { decimals: 6 }).map_or(text, |x| x.money.to_string());
                        let (ar, en) = if sep == '.' { ("فاصلة آلاف", "groups thousands") } else { ("فاصلة عشرية", "is the decimal mark") };
                        out.push(f("num_sep_convention").arg("sep", sep).arg("meaning", ar).arg("meaning_en", en).arg("alt", alt).arg("read", a.money));
                    }
                }
                _ => scales.push((i, a.money.scale)),
            }
        }
        // Decimal places: a clear majority (≥ 75% of ≥ 4 amounts) sets the column's count.
        if scales.len() >= 4 {
            let mut counts = std::collections::BTreeMap::<u8, usize>::new();
            for (_, sc) in &scales {
                *counts.entry(*sc).or_insert(0) += 1;
            }
            let (&d, &n) = counts.iter().max_by_key(|(_, n)| **n).unwrap_or((&0, &0));
            if n * 4 >= scales.len() * 3 {
                for (i, sc) in scales.iter().filter(|(_, sc)| *sc != d) {
                    let (r, c) = cells[*i];
                    let fl = Flag::new("numbers", "num_decimals_differ")
                        .at(&model::CellRef::new(&t.id, &r.id, &col.key))
                        .crop(c.crop_ref.as_ref())
                        .arg("raw", c.raw.trim())
                        .arg("got", sc)
                        .arg("expected", d);
                    out.push(if *sc > d { fl.warn() } else { fl });
                }
            }
        }
    }
}

impl Check for Numbers {
    fn id(&self) -> &'static str {
        "numbers"
    }
    fn reasons(&self) -> &'static [Reason] {
        REASONS
    }
    fn run(&self, doc: &Document) -> Vec<Flag> {
        let mut out = Vec::new();
        let roles = [Role::Amount, Role::Debit, Role::Credit, Role::Balance];
        for v in cells_with(&doc.tables, &roles) {
            let raw = v.cell.raw.trim();
            let f = |reason: &str| Flag::new("numbers", reason).at(&v.cref()).crop(v.cell.crop_ref.as_ref()).arg("raw", &v.cell.raw);
            if raw.is_empty() {
                // Debit/credit cells are legitimately empty; an amount or balance is not.
                let required = matches!(v.column.role, Role::Balance) || (v.column.role == Role::Amount && v.table.shape != Shape::Balance);
                if required {
                    out.push(f("num_empty"));
                }
                continue;
            }
            match parse_amount(raw, CurrencyRules::for_code(v.column.cur.as_deref())) {
                Err(AmountError::TooLarge) => out.push(f("num_too_large")),
                Err(_) => out.push(f("num_unparsed")),
                Ok(a) => {
                    for i in a.issues {
                        let key = match i {
                            Issue::MixedScripts => "num_mixed_scripts",
                            Issue::BadGrouping => "num_bad_grouping",
                            Issue::AmbiguousSeparator => "num_ambiguous_sep",
                            Issue::BidiMarks => "num_bidi_marks",
                            Issue::UnusualSign => "num_unusual_sign",
                            Issue::TooManyDecimals => "num_too_many_decimals",
                        };
                        out.push(f(key));
                    }
                }
            }
        }
        for t in &doc.tables {
            column_rules(doc, t, &mut out);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::build::{doc, table};

    #[test]
    fn flags_bad_numbers_only() {
        let d = doc(vec![table("t0", Shape::TotalsOnly, &[("amount", Role::Amount)], &[&["1,000"], &["35.13."], &["1,2345"], &[""], &["١٢3"]])]);
        let f = Numbers.run(&d);
        let got: Vec<(&str, &str)> = f.iter().map(|f| (f.cell.as_deref().unwrap(), f.reason.as_str())).collect();
        assert_eq!(
            got,
            vec![
                ("t0/r1/amount", "num_unparsed"),
                ("t0/r2/amount", "num_ambiguous_sep"),
                ("t0/r2/amount", "num_bad_grouping"),
                ("t0/r3/amount", "num_empty"),
                ("t0/r4/amount", "num_mixed_scripts"),
                // Nothing in the column says whether "1,000" groups or is a decimal comma.
                ("t0/r0/amount", "num_ambiguous_sep"),
            ]
        );
    }

    fn col(rows: &[&str], cur: Option<&str>) -> Vec<(String, String)> {
        let rr: Vec<Vec<&str>> = rows.iter().map(|r| vec![*r]).collect();
        let rr: Vec<&[&str]> = rr.iter().map(Vec::as_slice).collect();
        let mut t = table("t0", Shape::NoTotal, &[("a", Role::Amount)], &rr);
        t.columns[0].cur = cur.map(String::from);
        Numbers.run(&doc(vec![t])).into_iter().map(|f| (f.cell.unwrap_or_default(), f.reason)).collect()
    }

    #[test]
    fn the_column_settles_one_comma_or_dot_with_three_digits() {
        // English column (a decimal dot, a multi-comma number): "1,234" groups, fine.
        assert!(col(&["1,234", "35.13", "1,250,000"], Some("USD")).is_empty());
        // Nothing settles it: flagged, not guessed.
        assert_eq!(col(&["1,234", "5,678"], Some("USD")), vec![("t0/r0/a".into(), "num_ambiguous_sep".into()), ("t0/r1/a".into(), "num_ambiguous_sep".into())]);
        // European column: "1.234" was read as 1.234 but means 1234.
        let f = col(&["1.234", "35,13", "1.250.000"], Some("EUR"));
        assert!(f.contains(&("t0/r0/a".into(), "num_sep_convention".into())), "{f:?}");
        // A no-decimals currency: "1,234" groups; "1.000" is not one dinar.
        assert!(col(&["1,234", "5,678"], Some("IQD")).is_empty());
        assert_eq!(col(&["1.000"], Some("IQD")), vec![("t0/r0/a".into(), "num_sep_convention".into())]);
    }

    #[test]
    fn a_lost_decimal_digit_is_flagged() {
        // «٣٤١٬٠٠٠٫٠»: the readers dropped the last zero.
        let f = col(&["١٢٬٥٠٠٫٠٠", "٣٤١٬٠٠٠٫٠", "٧٥٠٫٢٥", "١٬٠٠٠٫٠٠", "٩٩٫٩٩"], None);
        assert_eq!(f, vec![("t0/r1/a".into(), "num_decimals_differ".into())]);
        let d = doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Amount)], &[&["12.50"], &["34.1250"], &["7.25"], &["1.00"], &["9.99"]])]);
        let fl = Numbers.run(&d);
        let more = fl.iter().find(|f| f.reason == "num_decimals_differ").unwrap();
        assert_eq!(more.severity, model::Severity::Warn, "an extra digit is a warning");
        // Mixed columns without a clear majority are left alone.
        assert!(col(&["12.50", "34.1", "7.25", "1.0"], None).iter().all(|x| x.1 != "num_decimals_differ"));
    }
}
