//! Strict numbers. Every amount cell is re-parsed from its raw text; anything
//! the strict parser refuses or finds odd becomes a flag. Values never change here.
//!
//! Column rules on top of each cell:
//! - "1,234" / "1.234": the market's convention ("," groups, "." is decimal) applies
//!   unless the document shows real evidence against it: a European form ("1.234,56",
//!   "1.234.567"), a euro-style currency (EUR, TRY…), or a column mixing both. Then the
//!   column/currency/document decides: mixed → `num_ambiguous_sep` on the cells that
//!   read both ways; European → `num_sep_convention` on each cell the parser read the
//!   English way (with the European value as a suggestion). Whole-thousands statements
//!   ("25,000") get no cell flags. "1.000" in a no-decimals currency is always flagged.
//! - a cell with a different number of decimals from the rest of its column (the
//!   readers once dropped the last zero of «٣٤١٬٠٠٠٫٠٠»): fewer = error, more = warning.

use std::collections::BTreeMap;

use linkme::distributed_slice;
use model::walk::{CellView, cells_with};
use model::{CHECKS, Check, Document, Flag, Reason, Role, RowKind, Shape, Table};
use numparse::{AmountError, CurrencyRules, Issue, SepUse, parse_amount, separator_use};

pub struct Numbers;

/// Fewer rows than this say nothing about what is usual in a column.
const MIN_ROWS_SPARSE: usize = 4;

/// Filled and all data cells of a column, when under half of them hold anything.
fn sparse_counts(table: &Table, key: &str) -> Option<(usize, usize)> {
    let cells = || table.rows.iter().filter(|r| r.kind == RowKind::Data).filter_map(|r| r.cell(key));
    let (all, filled) = (cells().count(), cells().filter(|c| !c.raw.trim().is_empty()).count());
    (all >= MIN_ROWS_SPARSE && filled >= 1 && filled * 2 < all).then_some((filled, all))
}

/// An empty amount cell that need not be flagged by itself: no reader had anything to read there,
/// the row has its number in another money column, and most of this column is empty anyway. Its
/// column gets one open warning instead. Balances are always flagged: reconciliation needs them.
fn plainly_blank(v: &CellView<'_>) -> Option<(usize, usize)> {
    if v.column.role != Role::Amount || !v.cell.reads.is_empty() {
        return None;
    }
    let sibling = v
        .table
        .columns
        .iter()
        .filter(|c| c.key != v.column.key && MONEY.contains(&c.role))
        .any(|c| v.row.cell(&c.key).is_some_and(|x| !x.raw.trim().is_empty()));
    if sibling { sparse_counts(v.table, &v.column.key) } else { None }
}

#[distributed_slice(CHECKS)]
static NUMBERS: &dyn Check = &Numbers;

static REASONS: &[Reason] = &[
    Reason { key: "num_unparsed", ar: "تعذّرت قراءة الرقم «{raw}»", en: "Could not read the number “{raw}”" },
    Reason { key: "num_empty", ar: "خلية المبلغ فارغة", en: "The amount cell is empty" },
    Reason {
        key: "num_sparse_column",
        ar: "عمود المبلغ «{column}» ممتلئ في {filled} من {total} صفًا، ولم يُرصد حبر في خلاياه الفارغة؛ قارن العمود بالأصل",
        en: "The amount column “{column}” is filled in {filled} of {total} rows, and no ink was detected in its empty cells; compare the column with the original",
    },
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
        key: "num_sep_default",
        ar: "افتُرض أن الفاصلة للآلاف والنقطة للكسور (لا شيء في الملف يخالف ذلك)",
        en: "Assumed that the comma separates thousands and the dot is the decimal mark (nothing in the file says otherwise)",
    },
    Reason {
        key: "num_decimals_differ",
        ar: "عدد المراتب العشرية في «{raw}» ({got}) يخالف بقية العمود ({expected}): هل سقط رقم؟",
        en: "“{raw}” has {got} decimal places but the rest of the column has {expected}: was a digit lost?",
    },
];

const MONEY: [Role; 4] = [Role::Amount, Role::Debit, Role::Credit, Role::Balance];

/// Currencies printed with "." for thousands and "," for decimals.
const EURO_STYLE: &[&str] = &["EUR", "TRY", "BRL", "ARS", "IDR", "VND", "DKK", "CLP", "COP"];

/// (English, European) evidence among these texts; only amounts that parse cleanly
/// count ("35.13." says nothing). European counts only for unmistakable forms with a
/// dot ("1.234,56", "1.234.567"); a lone "35,13" is a per-cell question, not evidence.
fn evidence<'a>(raws: impl Iterator<Item = &'a str>) -> (usize, usize) {
    // European forms always carry the parser's "ambiguous separator" note; nothing else.
    let clean = |r: &str| parse_amount(r.trim(), CurrencyRules { decimals: 6 }).is_ok_and(|a| a.issues.iter().all(|i| *i == Issue::AmbiguousSeparator));
    raws.filter(|r| clean(r)).fold((0, 0), |(e, u), r| match separator_use(r) {
        SepUse::English => (e + 1, u),
        SepUse::European if r.contains('.') => (e, u + 1),
        _ => (e, u),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Convention {
    /// "," groups, "." is decimal: the default, or confirmed.
    English,
    European,
    /// Evidence both ways: the cells that read both ways are questions.
    Mixed,
    /// No evidence at all: the market default (English), noted once per table.
    Assumed,
}

fn money_raws(t: &Table) -> impl Iterator<Item = &str> {
    t.rows.iter().flat_map(move |r| t.columns.iter().filter(|c| MONEY.contains(&c.role)).filter_map(move |c| r.cell(&c.key))).map(|c| c.raw.as_str())
}

/// The column's convention: its own evidence, then a euro-style currency, then the
/// document's evidence, then the market default (English, `Assumed`).
fn convention(doc: &Document, t: &Table, col: &model::Column) -> Convention {
    let raws = t.rows.iter().filter_map(|r| r.cell(&col.key)).map(|c| c.raw.as_str());
    let from = |(e, u): (usize, usize)| match (e, u) {
        (0, 0) => None,
        (_, 0) => Some(Convention::English),
        (0, _) => Some(Convention::European),
        _ => Some(Convention::Mixed),
    };
    let euro_cur = col.cur.as_deref().is_some_and(|c| EURO_STYLE.iter().any(|x| x.eq_ignore_ascii_case(c)));
    from(evidence(raws))
        .or(euro_cur.then_some(Convention::European))
        .or_else(|| from(evidence(doc.tables.iter().flat_map(money_raws))))
        .unwrap_or(Convention::Assumed)
}

fn column_rules(doc: &Document, t: &Table, out: &mut Vec<Flag>) {
    // One info note per table when the default decided a cell that reads both ways.
    let mut assumed = false;
    for col in t.columns.iter().filter(|c| MONEY.contains(&c.role)) {
        let rules = CurrencyRules::for_code(col.cur.as_deref());
        let conv = convention(doc, t, col);
        let cells: Vec<_> = t
            .rows
            .iter()
            .filter(|r| r.kind == model::RowKind::Data)
            .filter_map(|r| r.cell(&col.key).map(|c| (r, c)))
            .filter(|(_, c)| !c.raw.trim().is_empty())
            .collect();
        let mut scales: Vec<(usize, u8)> = Vec::new();
        for (i, (r, c)) in cells.iter().enumerate() {
            let raw = c.raw.trim();
            let Ok(a) = parse_amount(raw, rules) else { continue };
            let f = |k: &str| Flag::new("numbers", k).at(&model::CellRef::new(&t.id, &r.id, &col.key)).crop(c.crop_ref.as_ref()).arg("raw", raw);
            let SepUse::Ambiguous(sep) = separator_use(raw) else {
                scales.push((i, a.money.scale));
                continue;
            };
            // The parser read ',' as grouping and '.' as decimal. A currency with no
            // decimals makes "." grouping whatever the convention ("1.000" IQD ≠ 1).
            let other_reading = match conv {
                _ if rules.decimals == 0 && sep == '.' => true,
                Convention::English => false,
                Convention::Assumed => {
                    // In a no-decimals currency (IQD) "," can only group: nothing assumed.
                    assumed |= rules.decimals > 0;
                    false
                }
                Convention::European => true,
                Convention::Mixed => {
                    out.push(f("num_ambiguous_sep"));
                    continue;
                }
            };
            if other_reading {
                // ',' as decimal → "1.234"; '.' as grouping → "1234".
                let text = if sep == ',' { raw.replace(',', ".") } else { raw.replace('.', "") };
                let Ok(alt) = parse_amount(&text, CurrencyRules { decimals: 6 }).map(|x| x.money) else { continue };
                let (ar, en) = if sep == '.' { ("فاصلة آلاف", "groups thousands") } else { ("فاصلة عشرية", "is the decimal mark") };
                out.push(
                    f("num_sep_convention")
                        .arg("sep", sep)
                        .arg("meaning", ar)
                        .arg("meaning_en", en)
                        .arg("alt", alt)
                        .arg("read", a.money)
                        .suggest(alt.to_string())
                        .arg("suggestion_minor", alt.minor)
                        .arg("suggestion_scale", alt.scale),
                );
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
    if assumed {
        out.push(Flag::new("numbers", "num_sep_default").on_table(&t.id).info());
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
        let mut sparse: BTreeMap<(&str, &str), (usize, usize, String)> = BTreeMap::new();
        for v in cells_with(&doc.tables, &roles) {
            let raw = v.cell.raw.trim();
            let f = |reason: &str| Flag::new("numbers", reason).at(&v.cref()).crop(v.cell.crop_ref.as_ref()).arg("raw", &v.cell.raw);
            if raw.is_empty() {
                // Debit/credit cells are legitimately empty; an amount or balance is not.
                let required = matches!(v.column.role, Role::Balance) || (v.column.role == Role::Amount && v.table.shape != Shape::Balance);
                // Ink with no text in the layer can be a number drawn as a picture, in any column.
                let ink = v.cell.reads.iter().any(|r| r.reader == "text-layer-ink");
                if !required && !ink {
                    continue;
                }
                match plainly_blank(&v) {
                    Some((filled, total)) => {
                        sparse.insert((v.table.id.as_str(), v.column.key.as_str()), (filled, total, model::walk::header(v.column, model::Lang::Ar)));
                    }
                    None => out.push(f("num_empty")),
                }
                continue;
            }
            match parse_amount(raw, CurrencyRules::for_code(v.column.cur.as_deref())) {
                Err(AmountError::TooLarge) => out.push(f("num_too_large")),
                Err(_) => out.push(f("num_unparsed")),
                Ok(a) => {
                    // "1.234,56" in a European column is not a question.
                    let settled_eu = separator_use(raw) == SepUse::European && convention(doc, v.table, v.column) == Convention::European;
                    for i in a.issues.into_iter().filter(|i| !(settled_eu && *i == Issue::AmbiguousSeparator)) {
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
        for ((table, col), (filled, total, column)) in sparse {
            out.push(
                Flag::new("numbers", "num_sparse_column")
                    .on_table(table)
                    .arg("col", col)
                    .arg("column", column)
                    .arg("filled", filled)
                    .arg("total", total)
                    .warn(),
            );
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

    /// A sheet whose number columns are mostly blank: real files have hundreds of these cells.
    #[test]
    fn a_plainly_blank_cell_in_a_sparse_column_leaves_one_warning_on_the_column() {
        let read = |raw: &str| model::Read { reader: "r".into(), raw: raw.into(), p_min: 0.2, alts: vec![] };
        let cols = [("a", Role::Amount), ("b", Role::Amount)];
        let rows: &[&[&str]] = &[&["1.00", "9.00"], &["", "9.00"], &["", "9.00"], &["", "9.00"], &["", "9.00"]];
        let empties = |d: &model::Document| Numbers.run(d).into_iter().filter(|f| f.reason == "num_empty").filter_map(|f| f.cell).collect::<Vec<_>>();
        let warned = |d: &model::Document| Numbers.run(d).into_iter().filter(|f| f.reason == "num_sparse_column").collect::<Vec<_>>();

        let mut d = doc(vec![table("t0", Shape::NoTotal, &cols, rows)]);
        assert!(empties(&d).is_empty());
        let w = warned(&d);
        assert_eq!(w.len(), 1, "one for the column, none per cell");
        assert_eq!(w[0].severity, model::Severity::Warn);
        assert!(w[0].is_open(), "open, so the document cannot read as consistent");
        assert_eq!(w[0].args.get("col").map(String::as_str), Some("a"));
        assert_eq!((w[0].args.get("filled").map(String::as_str), w[0].args.get("total").map(String::as_str)), (Some("1"), Some("5")));

        // A reader was given ink there and returned nothing: that can be a lost number.
        d.tables[0].rows[2].cells[0].reads = vec![read("")];
        assert_eq!(empties(&d), vec!["t0/r2/a"]);
        assert_eq!(warned(&d).len(), 1, "the other blank cells");

        // A row with no number at all may have lost it.
        let lone: &[&[&str]] = &[&["1.00", "9.00"], &["", ""], &["", "9.00"], &["", "9.00"], &["", "9.00"]];
        let d = doc(vec![table("t0", Shape::NoTotal, &cols, lone)]);
        assert!(empties(&d).contains(&"t0/r1/a".to_string()), "{:?}", empties(&d));

        // A column with nothing in it at all, and a short column, stay flagged.
        let none: &[&[&str]] = &[&["", "9.00"], &["", "9.00"], &["", "9.00"], &["", "9.00"]];
        assert_eq!(empties(&doc(vec![table("t0", Shape::NoTotal, &cols, none)])).len(), 4);
        let short: &[&[&str]] = &[&["1.00", "9.00"], &["", "9.00"], &["", "9.00"]];
        assert_eq!(empties(&doc(vec![table("t0", Shape::NoTotal, &cols, short)])).len(), 2);
        // In a mostly filled column a blank stays in doubt.
        let full: &[&[&str]] = &[&["1.00", "9.00"], &["2.00", "9.00"], &["3.00", "9.00"], &["", "9.00"]];
        assert_eq!(empties(&doc(vec![table("t0", Shape::NoTotal, &cols, full)])), vec!["t0/r3/a"]);
    }

    /// A number drawn as a picture in a text-layer PDF, in columns where a blank is normal.
    #[test]
    fn ink_with_no_text_is_flagged_even_where_a_blank_is_normal() {
        let ink = model::Read { reader: "text-layer-ink".into(), raw: String::new(), p_min: 0.0, alts: vec![] };
        let empties = |d: &model::Document| Numbers.run(d).into_iter().filter(|f| f.reason == "num_empty").filter_map(|f| f.cell).collect::<Vec<_>>();

        let cols = [("debit", Role::Debit), ("credit", Role::Credit)];
        let rows: &[&[&str]] = &[&["1.00", ""], &["", "2.00"]];
        let mut d = doc(vec![table("t0", Shape::NoTotal, &cols, rows)]);
        assert!(empties(&d).is_empty(), "a blank debit is normal");
        d.tables[0].rows[1].cells[0].reads = vec![ink.clone()];
        assert_eq!(empties(&d), vec!["t0/r1/debit"]);

        let cols = [("a", Role::Amount), ("bal", Role::Balance)];
        let rows: &[&[&str]] = &[&["1.00", "1.00"], &["", "1.00"]];
        let mut d = doc(vec![table("t0", Shape::Balance, &cols, rows)]);
        assert!(empties(&d).is_empty(), "a blank amount in a balance table is normal");
        d.tables[0].rows[1].cells[0].reads = vec![ink];
        assert_eq!(empties(&d), vec!["t0/r1/a"]);
    }

    #[test]
    fn a_balance_is_never_plainly_blank() {
        let cols = [("a", Role::Amount), ("bal", Role::Balance)];
        let rows: &[&[&str]] = &[&["1.00", "9.00"], &["2.00", ""], &["3.00", ""], &["4.00", ""], &["5.00", ""]];
        let f = Numbers.run(&doc(vec![table("t0", Shape::Balance, &cols, rows)]));
        assert_eq!(f.iter().filter(|f| f.reason == "num_empty").count(), 4);
    }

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
                // "1,000" was read by the market default: one info note, not a cell flag.
                ("t0", "num_sep_default"),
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

    /// The market default: an Iraqi statement of whole thousands gets no cell flags.
    #[test]
    fn iraqi_whole_thousands_are_not_flagged() {
        let amounts = ["25,000", "1,500", "250,000", "75,000", "3,000", "12,000"];
        let note = vec![("t0".to_string(), "num_sep_default".to_string())];
        // IQD has no decimals: "," can only group, nothing was assumed.
        assert!(col(&amounts, Some("IQD")).is_empty());
        // Otherwise: no cell flag, one info note for the table (never open).
        assert_eq!(col(&amounts, None), note, "no currency: same default");
        assert_eq!(col(&amounts, Some("SAR")), note);
        let rows: Vec<Vec<&str>> = amounts.iter().map(|a| vec![*a]).collect();
        let rr: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
        let f = Numbers.run(&doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Amount)], &rr)]));
        assert!(f.iter().all(|x| x.severity == model::Severity::Info && !x.is_open()));
        assert!(col(&["1,234", "35.13", "1,250,000"], Some("USD")).is_empty());
        // "1.000" in a no-decimals currency is never one dinar.
        assert_eq!(col(&["1.000"], Some("IQD")), vec![("t0/r0/a".into(), "num_sep_convention".into())]);
    }

    #[test]
    fn euro_document_switches_convention() {
        let rows: Vec<Vec<&str>> = [["1.000,50"], ["2.500"], ["12,75"]].iter().map(|r| r.to_vec()).collect();
        let rr: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
        let mut t = table("t0", Shape::NoTotal, &[("a", Role::Amount)], &rr);
        t.columns[0].cur = Some("EUR".into());
        let f = Numbers.run(&doc(vec![t]));
        // "1.000,50" is plain European: no question. "2.500" was read as 2.5: it is 2500.
        assert!(f.iter().all(|x| x.cell.as_deref() != Some("t0/r0/a")), "{f:?}");
        let s = f.iter().find(|x| x.cell.as_deref() == Some("t0/r1/a") && x.reason == "num_sep_convention").unwrap();
        assert_eq!((s.args["alt"].as_str(), s.suggestion.as_deref()), ("2500", Some("2500")));
        // Evidence alone (no currency) switches too.
        assert!(col(&["1.000,50", "2.500"], None).iter().any(|x| x.1 == "num_sep_convention"));
    }

    #[test]
    fn a_column_mixing_both_conventions_asks() {
        let f = col(&["1,234,567.50", "1.234.567", "2,500"], None);
        assert!(f.contains(&("t0/r2/a".into(), "num_ambiguous_sep".into())), "{f:?}");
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
