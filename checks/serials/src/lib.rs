//! Serial numbers: a gap means a dropped row, a repeat means a duplicated row. A column where the
//! repeats are too many for that gets one open warning, never one per row.

use std::collections::HashSet;

use linkme::distributed_slice;
use model::walk::{cells_with, display_text, header};
use model::{CHECKS, Check, Column, Document, Flag, Lang, Reason, Role, Table};
use numparse::{parse_int, too_repetitive_for_serial};

pub struct Serials;

#[distributed_slice(CHECKS)]
static SERIALS: &dyn Check = &Serials;

static REASONS: &[Reason] = &[
    Reason { key: "ser_unparsed", ar: "تعذّرت قراءة التسلسل «{raw}»", en: "Could not read the serial number “{raw}”" },
    Reason {
        key: "ser_gap", ar: "قفزة في التسلسل من {prev} إلى {cur}: قد يكون صف مفقود", en: "Serial jumps from {prev} to {cur}: a row may be missing"
    },
    Reason { key: "ser_dup", ar: "التسلسل {cur} مكرر: قد يكون صف مكرر", en: "Serial {cur} appears twice: a row may be duplicated" },
    Reason { key: "ser_back", ar: "التسلسل يعود من {prev} إلى {cur}", en: "Serial goes back from {prev} to {cur}" },
    Reason {
        key: "ser_dup_column",
        ar: "في عمود التسلسل «{column}» تكرر {dups} من {filled} رقمًا قيمةً سابقة، وفيه {distinct} قيمة مختلفة: قد يبدأ الترقيم من جديد أو يكون العمود رمزًا لا تسلسلًا؛ قارن العمود بالأصل",
        en: "In the serial column “{column}”, {dups} of {filled} numbers repeat an earlier value, with {distinct} different values: the numbering may start again, or the column may hold codes; compare the column with the original",
    },
    Reason {
        key: "ser_column_numbers",
        ar: "قُرئ العمود «{column}» نصًا لأن أرقامه تتكرر ({numbers} رقمًا فيها {distinct} قيمة مختلفة، و{others} خلية أخرى)، فلم يُفحص كأرقام ولم يدخل في أي مجموع؛ قارن العمود بالأصل",
        en: "Column “{column}” was read as text because its numbers repeat ({numbers} numbers with {distinct} different values, and {others} other cells), so it was not checked as numbers or counted in any total; compare the column with the original",
    },
];

/// One sequence: its own memory, since two serial columns in a table are two sequences.
fn serial_column(t: &Table, col: &Column, out: &mut Vec<Flag>) {
    let keys = [col.role];
    let cells: Vec<_> = cells_with(std::slice::from_ref(t), &keys).filter(|v| v.column.key == col.key).collect();
    let numbers: Vec<u64> = cells.iter().filter_map(|v| parse_int(display_text(v.cell)).map(|x| x.0)).collect();
    let distinct = numbers.iter().collect::<HashSet<_>>().len();
    // Too many repeats to be questions about single rows: one question about the column.
    let as_column = too_repetitive_for_serial(numbers.len(), distinct);
    let mut prev: Option<u64> = None;
    let mut seen = HashSet::new();
    for v in &cells {
        let f = |k: &str| Flag::new("serials", k).at(&v.cref()).crop(v.cell.crop_ref.as_ref()).arg("raw", &v.cell.raw);
        let Some((n, _)) = parse_int(display_text(v.cell)) else {
            out.push(f("ser_unparsed"));
            prev = None;
            continue;
        };
        if !seen.insert(n) {
            if !as_column {
                out.push(f("ser_dup").arg("cur", n));
            }
        } else if let Some(p) = prev {
            if n > p + 1 {
                out.push(f("ser_gap").arg("prev", p).arg("cur", n));
            } else if n <= p {
                out.push(f("ser_back").arg("prev", p).arg("cur", n));
            }
        }
        prev = Some(n);
    }
    if as_column {
        out.push(
            Flag::new("serials", "ser_dup_column")
                .on_table(&t.id)
                .arg("col", &col.key)
                .arg("column", header(col, Lang::Ar))
                .arg("dups", numbers.len() - distinct)
                .arg("filled", numbers.len())
                .arg("distinct", distinct)
                .warn(),
        );
    }
}

/// A column of numbers that repeat too much to be a serial, with no role: no check of numbers looks
/// at it, and they may be codes as well as amounts. It has to say so, or it would be silent.
fn numbers_with_no_role(t: &Table, col: &Column, out: &mut Vec<Flag>) {
    let keys = [col.role];
    let filled: Vec<&str> =
        cells_with(std::slice::from_ref(t), &keys).filter(|v| v.column.key == col.key).map(|v| display_text(v.cell).trim()).filter(|s| !s.is_empty()).collect();
    let numbers: Vec<u64> = filled.iter().filter_map(|s| parse_int(s).map(|x| x.0)).collect();
    let distinct = numbers.iter().collect::<HashSet<_>>().len();
    // The same share of numbers `pipeline` asks of a column before it can be a serial.
    if numbers.len() * 10 >= filled.len() * 9 && too_repetitive_for_serial(numbers.len(), distinct) {
        out.push(
            Flag::new("serials", "ser_column_numbers")
                .on_table(&t.id)
                .arg("col", &col.key)
                .arg("column", header(col, Lang::Ar))
                .arg("numbers", numbers.len())
                .arg("distinct", distinct)
                .arg("others", filled.len() - numbers.len())
                .warn(),
        );
    }
}

impl Check for Serials {
    fn id(&self) -> &'static str {
        "serials"
    }
    fn reasons(&self) -> &'static [Reason] {
        REASONS
    }
    fn run(&self, doc: &Document) -> Vec<Flag> {
        let mut out = Vec::new();
        for t in &doc.tables {
            for col in &t.columns {
                match col.role {
                    Role::Serial => serial_column(t, col, &mut out),
                    Role::Other => numbers_with_no_role(t, col, &mut out),
                    _ => {}
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::Shape;
    use model::build::{doc, table};

    #[test]
    fn gaps_and_dups() {
        let d = doc(vec![table("t0", Shape::NoTotal, &[("s", Role::Serial)], &[&["1"], &["2"], &["4"], &["4"], &["x"], &["6"]])]);
        let r: Vec<_> = Serials.run(&d).into_iter().map(|f| f.reason).collect();
        assert_eq!(r, vec!["ser_gap", "ser_dup", "ser_unparsed"]);
    }

    /// A one-column table.
    fn column(role: Role, cells: &[String]) -> model::Document {
        let rows: Vec<[&str; 1]> = cells.iter().map(|c| [c.as_str()]).collect();
        let rows: Vec<&[&str]> = rows.iter().map(|r| &r[..]).collect();
        doc(vec![table("t0", Shape::NoTotal, &[("s", role)], &rows)])
    }

    /// Whatever the flags say, for one reason.
    fn with(d: &model::Document, reason: &str) -> Vec<Flag> {
        Serials.run(d).into_iter().filter(|f| f.reason == reason).collect()
    }

    fn counted(f: &Flag) -> [&str; 3] {
        ["dups", "filled", "distinct"].map(|k| f.args[k].as_str())
    }

    fn cycle(rows: usize, values: usize) -> Vec<String> {
        (0..rows).map(|i| (100 + i % values).to_string()).collect()
    }

    /// The shapes of the real files: rows and distinct values, longest cell aside.
    #[test]
    fn a_column_that_repeats_heavily_gets_one_open_flag_with_its_counts() {
        for (rows, values, dups) in [(16_816, 5, "16811"), (521, 5, "516"), (2_761, 302, "2459"), (201, 119, "82")] {
            let d = column(Role::Serial, &cycle(rows, values));
            assert!(with(&d, "ser_dup").is_empty(), "{rows} rows");
            let f = with(&d, "ser_dup_column");
            assert_eq!(f.len(), 1, "{rows} rows");
            assert_eq!(counted(&f[0]), [dups, rows.to_string().as_str(), values.to_string().as_str()]);
            assert_eq!(f[0].severity, model::Severity::Warn);
            assert!(f[0].is_open(), "open, so the document cannot read as consistent");
            assert_eq!(f[0].cell.as_deref(), Some("t0"));
            assert_eq!(f[0].args["col"], "s");
            for lang in [model::Lang::Ar, model::Lang::En] {
                let text = model::reason_text(&f[0].reason, &f[0].args, lang);
                assert!(!text.contains('{') && text.contains(dups), "{text}");
            }
        }
    }

    /// A misread or a doubled row is a question about that cell: it stays there.
    #[test]
    fn a_real_serial_column_with_a_few_duplicates_keeps_a_flag_on_each() {
        let mut cells: Vec<String> = (1..=40).map(|n| n.to_string()).collect();
        for at in [9, 21, 30] {
            cells[at] = cells[at - 1].clone();
        }
        let d = column(Role::Serial, &cells);
        let f = with(&d, "ser_dup");
        assert_eq!(f.iter().map(|f| f.cell.as_deref().unwrap()).collect::<Vec<_>>(), ["t0/r9/s", "t0/r21/s", "t0/r30/s"]);
        assert!(f.iter().all(|f| f.severity == model::Severity::Error && f.is_open()));
        assert!(with(&d, "ser_dup_column").is_empty());
        // Numbers lost around them are still gaps.
        assert_eq!(with(&d, "ser_gap").len(), 3);
    }

    #[test]
    fn the_threshold_is_more_than_a_quarter_of_the_filled_cells() {
        let serial = |rows: usize, dups: usize| -> Vec<String> { (0..rows).map(|i| (1 + i.min(rows - dups - 1)).to_string()).collect() };
        // Exactly a quarter stays per cell, one more is the column.
        assert_eq!(with(&column(Role::Serial, &serial(20, 5)), "ser_dup").len(), 5);
        assert!(with(&column(Role::Serial, &serial(20, 5)), "ser_dup_column").is_empty());
        assert!(with(&column(Role::Serial, &serial(20, 6)), "ser_dup").is_empty());
        assert_eq!(with(&column(Role::Serial, &serial(20, 6)), "ser_dup_column").len(), 1);
        // A short column says little: two repeats are two flags however short it is.
        assert_eq!(with(&column(Role::Serial, &serial(4, 2)), "ser_dup").len(), 2);
        assert_eq!(with(&column(Role::Serial, &serial(5, 3)), "ser_dup_column").len(), 1);
    }

    /// In a column of repeats, a value that cannot be read and a number that jumps stay on their cell.
    #[test]
    fn a_column_flag_leaves_every_other_cell_flag_in_place() {
        let mut cells = cycle(100, 5);
        cells[50] = "1O2".into();
        cells.push("900".into());
        let d = column(Role::Serial, &cells);
        assert_eq!(with(&d, "ser_dup_column").len(), 1);
        assert_eq!(with(&d, "ser_unparsed").iter().map(|f| f.cell.as_deref().unwrap()).collect::<Vec<_>>(), ["t0/r50/s"]);
        assert!(with(&d, "ser_gap").iter().any(|f| f.cell.as_deref() == Some("t0/r100/s")));
    }

    /// The cause of the 224 flags on 2 columns of 201 rows: the check kept one memory per table, so
    /// each column's values counted as repeats of the other's.
    #[test]
    fn two_serial_columns_in_a_table_are_two_sequences() {
        let rows: Vec<[String; 2]> = (1..=6).map(|n| [n.to_string(), n.to_string()]).collect();
        let rr: Vec<[&str; 2]> = rows.iter().map(|r| [r[0].as_str(), r[1].as_str()]).collect();
        let rr: Vec<&[&str]> = rr.iter().map(|r| &r[..]).collect();
        let d = doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Serial), ("b", Role::Serial)], &rr)]);
        assert!(Serials.run(&d).is_empty(), "{:?}", Serials.run(&d));

        let rows: Vec<[String; 2]> = (0..201).map(|i| [(i % 119).to_string(), (i % 120).to_string()]).collect();
        let rr: Vec<[&str; 2]> = rows.iter().map(|r| [r[0].as_str(), r[1].as_str()]).collect();
        let rr: Vec<&[&str]> = rr.iter().map(|r| &r[..]).collect();
        let d = doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Serial), ("b", Role::Serial)], &rr)]);
        let f = with(&d, "ser_dup_column");
        assert_eq!(f.iter().map(counted).collect::<Vec<_>>(), [["82", "201", "119"], ["81", "201", "120"]]);
        assert_eq!(f.iter().map(|f| f.args["col"].as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert!(with(&d, "ser_dup").is_empty());
    }

    /// Fixing a cell counts: the check reads the value in effect.
    #[test]
    fn a_fixed_cell_counts_as_its_fix() {
        let mut d = column(Role::Serial, &["1".into(), "2".into(), "2".into(), "4".into()]);
        assert_eq!(with(&d, "ser_dup").len(), 1);
        let value = model::Value::Int { v: "3".into() };
        d.tables[0].rows[2].cells[0].fix = Some(model::Fix { original: "2".into(), value, raw: "3".into(), reason: "typed".into(), by: model::FixBy::User });
        assert!(Serials.run(&d).is_empty());
    }

    /// A column taken out of the serial role, which no number check looks at any more.
    #[test]
    fn repeating_numbers_with_no_role_are_one_open_warning() {
        let mut cells = cycle(20, 3);
        cells[4] = "n/a".into();
        cells.push(String::new());
        let d = column(Role::Other, &cells);
        let f = with(&d, "ser_column_numbers");
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].severity, model::Severity::Warn);
        assert!(f[0].is_open());
        assert_eq!(f[0].cell.as_deref(), Some("t0"));
        assert_eq!(["numbers", "distinct", "others"].map(|k| f[0].args[k].as_str()), ["19", "3", "1"]);
        for lang in [model::Lang::Ar, model::Lang::En] {
            assert!(!model::reason_text(&f[0].reason, &f[0].args, lang).contains('{'));
        }
    }

    #[test]
    fn other_columns_with_no_role_get_no_flag_from_here() {
        let none = |role: Role, cells: Vec<String>| assert!(Serials.run(&column(role, &cells)).is_empty(), "{role:?} {cells:?}");
        // Nothing, words, words that repeat, numbers that do not, a few numbers among words.
        none(Role::Other, vec![String::new(); 6]);
        none(Role::Other, ["rent", "fee", "rent", "fee", "rent", "fee"].map(String::from).to_vec());
        none(Role::Other, (1..=8).map(|n| n.to_string()).collect());
        none(Role::Other, ["1", "1", "1", "1", "a", "b", "c", "d"].map(String::from).to_vec());
        // A column the header calls text is not this check's business.
        none(Role::Details, cycle(20, 3));
    }
}
