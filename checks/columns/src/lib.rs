//! Columns. Correct characters do not mean a correct table: a balance read as the date
//! column makes every amount "fail silently". Flags (table-level, never a remap):
//! - a column whose content does not fit its role (dates in an amount column…);
//! - mirrored RTL columns: the roles fit the content much better reversed;
//! - a printed header that names another role;
//! - the reader already remapped the columns (`Table.mirrored`): worth a look.

use check_common::fold;
use linkme::distributed_slice;
use model::walk::{display_text, header};
use model::{CHECKS, Check, Document, Flag, Lang, Reason, Role, RowKind, Table};
use numparse::{CurrencyRules, parse_amount, parse_date};

pub struct Columns;

#[distributed_slice(CHECKS)]
static COLUMNS: &dyn Check = &Columns;

static REASONS: &[Reason] = &[
    Reason {
        key: "col_role_mismatch",
        ar: "عمود «{column}» معرّف كـ«{role}» لكن أغلب خلاياه {looks}",
        en: "Column “{column}” is read as “{role}” but most of its cells are {looks}",
    },
    Reason {
        key: "col_mirrored",
        ar: "يبدو أن ترتيب الأعمدة معكوس (جدول من اليمين لليسار): المحتوى يطابق الأدوار المعكوسة",
        en: "The columns look mirrored (right-to-left table): the content fits the roles in reverse",
    },
    Reason {
        key: "col_header_role",
        ar: "عنوان العمود «{column}» يدل على «{named}» لكنه قُرئ كـ«{role}»",
        en: "The header “{column}” names “{named}” but the column was read as “{role}”",
    },
    Reason {
        key: "col_remapped",
        ar: "أُعيد ترتيب أعمدة هذا الجدول تلقائيًا؛ راجع العناوين",
        en: "The columns of this table were rearranged automatically; check the headers",
    },
    Reason { key: "col_looks_date", ar: "تواريخ", en: "dates" },
    Reason { key: "col_looks_number", ar: "أرقام", en: "numbers" },
    Reason { key: "col_looks_text", ar: "نصوص", en: "text" },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Date,
    Number,
    Text,
}

fn kind_of(raw: &str) -> Option<Kind> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if parse_date(s, true).is_ok() || parse_date(s, false).is_ok() {
        // A 5-digit number parses as an Excel serial date; count it as a number.
        if s.chars().all(|c| c.is_ascii_digit()) {
            return Some(Kind::Number);
        }
        return Some(Kind::Date);
    }
    if parse_amount(s, CurrencyRules::for_code(Some("ANY"))).is_ok() {
        return Some(Kind::Number);
    }
    Some(Kind::Text)
}

/// The content a role expects; `None` = anything goes (details may hold numbers).
fn expects(r: Role) -> Option<Kind> {
    match r {
        Role::Date => Some(Kind::Date),
        Role::Debit | Role::Credit | Role::Amount | Role::Balance | Role::Quantity | Role::UnitPrice | Role::Tax | Role::Serial => Some(Kind::Number),
        Role::Details | Role::Other => None,
    }
}

/// Fractions of (date, number, text) among non-empty cells, and the count.
fn profile(t: &Table, key: &str) -> ([f32; 3], usize) {
    let mut n = [0usize; 3];
    for r in t.rows.iter().filter(|r| r.kind == RowKind::Data) {
        if let Some(k) = r.cell(key).and_then(|c| kind_of(display_text(c))) {
            n[k as usize] += 1;
        }
    }
    let total: usize = n.iter().sum();
    let f = |i: usize| if total == 0 { 0.0 } else { n[i] as f32 / total as f32 };
    ([f(0), f(1), f(2)], total)
}

fn fit(p: &[f32; 3], r: Role) -> f32 {
    match expects(r) {
        Some(k) => p[k as usize],
        // Details/other fit text best, numbers a little (references), dates poorly.
        None => p[2] + 0.5 * p[1],
    }
}

/// Header words per role (folded), Arabic and English.
const KEYWORDS: &[(Role, &[&str])] = &[
    (Role::Date, &["تاريخ", "التاريخ", "date"]),
    (Role::Details, &["تفاصيل", "التفاصيل", "البيان", "الوصف", "description", "details", "narration", "particulars"]),
    (Role::Debit, &["مدين", "سحب", "سحوبات", "debit", "withdrawal", "withdrawals"]),
    (Role::Credit, &["دائن", "ايداع", "ايداعات", "credit", "deposit", "deposits"]),
    (Role::Balance, &["رصيد", "الرصيد", "balance"]),
    (Role::Quantity, &["الكميه", "كميه", "العدد", "qty", "quantity"]),
    (Role::UnitPrice, &["سعر", "السعر", "سعرالوحده", "price", "rate"]),
    (Role::Tax, &["ضريبه", "الضريبه", "vat", "tax"]),
];

fn named_role(h: &str) -> Option<Role> {
    let words: Vec<String> = fold(h).split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect();
    let hits: Vec<Role> = KEYWORDS.iter().filter(|(_, ks)| ks.iter().any(|k| words.iter().any(|w| w == k))).map(|(r, _)| *r).collect();
    // A header naming two roles ("رصيد مدين") decides nothing.
    if hits.len() == 1 { Some(hits[0]) } else { None }
}

fn role_name(r: Role, l: Lang) -> String {
    model::walk::t(model::role_key(r), l)
}

impl Check for Columns {
    fn id(&self) -> &'static str {
        "columns"
    }
    fn reasons(&self) -> &'static [Reason] {
        REASONS
    }
    fn run(&self, doc: &Document) -> Vec<Flag> {
        let mut out = Vec::new();
        for t in &doc.tables {
            if t.mirrored {
                out.push(Flag::new("columns", "col_remapped").on_table(&t.id).warn());
            }
            let profiles: Vec<([f32; 3], usize)> = t.columns.iter().map(|c| profile(t, &c.key)).collect();
            let enough = |i: usize| profiles[i].1 >= 3;
            let mut mismatched = false;
            for (i, c) in t.columns.iter().enumerate() {
                if !enough(i) {
                    continue;
                }
                let p = &profiles[i].0;
                if let Some(k) = expects(c.role)
                    && p[k as usize] < 0.3
                {
                    let (looks, frac) = [Kind::Date, Kind::Number, Kind::Text]
                        .iter()
                        .map(|k| (*k, p[*k as usize]))
                        .fold((Kind::Text, 0.0), |a, b| if b.1 > a.1 { b } else { a });
                    if frac >= 0.7 {
                        mismatched = true;
                        let looks_key = match looks {
                            Kind::Date => "col_looks_date",
                            Kind::Number => "col_looks_number",
                            Kind::Text => "col_looks_text",
                        };
                        out.push(
                            Flag::new("columns", "col_role_mismatch")
                                .on_table(&t.id)
                                .arg("column", header(c, Lang::Ar))
                                .arg("role", role_name(c.role, Lang::Ar))
                                .arg("looks", model::walk::t(looks_key, Lang::Ar))
                                .arg("col", &c.key),
                        );
                    }
                }
                if let Some(h) = &c.header
                    && let Some(named) = named_role(h)
                    && named != c.role
                    // Quantities repeat, and are profiled as serials or, with too many repeats, left
                    // with no role (which flags them on its own): their header is no news.
                    && !(named == Role::Quantity && matches!(c.role, Role::Serial | Role::Other))
                {
                    out.push(
                        Flag::new("columns", "col_header_role")
                            .on_table(&t.id)
                            .arg("column", h)
                            .arg("named", role_name(named, Lang::Ar))
                            .arg("role", role_name(c.role, Lang::Ar))
                            .arg("col", &c.key)
                            .warn(),
                    );
                }
            }
            // Mirrored: the reversed role order fits clearly better than the current one.
            let n = t.columns.len();
            if n >= 3 && mismatched && (0..n).all(enough) {
                let cur: f32 = (0..n).map(|i| fit(&profiles[i].0, t.columns[i].role)).sum();
                let rev: f32 = (0..n).map(|i| fit(&profiles[i].0, t.columns[n - 1 - i].role)).sum();
                if rev - cur >= 1.0 && rev >= 0.8 * n as f32 {
                    out.push(Flag::new("columns", "col_mirrored").on_table(&t.id));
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

    const ROLES: [(&str, Role); 3] = [("date", Role::Date), ("details", Role::Details), ("amount", Role::Amount)];

    fn rows() -> Vec<[&'static str; 3]> {
        vec![["03/01/2026", "إيداع نقدي", "589,000"], ["09/01/2026", "سحب", "125,000"], ["15/01/2026", "تحويل", "74,500"], ["20/01/2026", "رسوم", "1,000"]]
    }

    fn run(cols: &[(&str, Role)], rows: &[[&str; 3]]) -> Vec<String> {
        let rr: Vec<&[&str]> = rows.iter().map(|r| &r[..]).collect();
        Columns.run(&doc(vec![table("t0", Shape::NoTotal, cols, &rr)])).into_iter().map(|f| f.reason).collect()
    }

    #[test]
    fn right_roles_are_silent() {
        assert!(run(&ROLES, &rows()).is_empty());
    }

    #[test]
    fn mirrored_columns_are_flagged() {
        let mirrored: Vec<[&str; 3]> = rows().into_iter().map(|[a, b, c]| [c, b, a]).collect();
        let r = run(&ROLES, &mirrored);
        assert!(r.contains(&"col_role_mismatch".to_string()) && r.contains(&"col_mirrored".to_string()), "{r:?}");
    }

    #[test]
    fn header_naming_another_role() {
        let mut t = table("t0", Shape::NoTotal, &ROLES, &rows().iter().map(|r| &r[..]).collect::<Vec<_>>());
        t.columns[2].header = Some("الرصيد".into());
        let f = Columns.run(&doc(vec![t]));
        assert_eq!(f.iter().map(|f| f.reason.as_str()).collect::<Vec<_>>(), vec!["col_header_role"]);
        assert_eq!(f[0].args["named"], "الرصيد");
    }

    /// A quantity read as a serial, or left with no role because it repeats.
    #[test]
    fn a_quantity_header_over_a_column_of_counts_is_no_news() {
        for (role, flagged) in [(Role::Serial, false), (Role::Other, false), (Role::Amount, true)] {
            let mut t = table("t0", Shape::NoTotal, &[("c", role)], &[&["1"], &["2"], &["1"], &["1"]]);
            t.columns[0].header = Some("الكمية".into());
            assert_eq!(Columns.run(&doc(vec![t])).iter().any(|f| f.reason == "col_header_role"), flagged, "{role:?}");
        }
    }
}
