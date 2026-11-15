//! Helpers shared by checks. Read-only: nothing here changes a value.

use model::walk::display_text;
use model::{Cell, Column, Document, Field, Flag, Money, Role, RowKind, Table, Value};
use numparse::{ColumnMarks, CurrencyRules, Issue, SepUse, number_charset, parse_amount, separator_use};

pub fn field<'a>(doc: &'a Document, key: &str) -> Option<&'a Field> {
    doc.fields.iter().find(|f| f.key == key)
}

/// The text in effect for a field: the fix if there is one, else what was read.
pub fn field_raw(f: &Field) -> &str {
    f.fix.as_ref().map_or(f.raw.as_str(), |x| x.raw.as_str())
}

fn value_of(f: &Field) -> Option<&Value> {
    f.fix.as_ref().map(|x| &x.value).or(f.value.as_ref())
}

/// A field's money: its (fixed) typed value, else its text when it parses cleanly.
pub fn field_money(f: &Field, cur: Option<&str>) -> Option<Money> {
    match value_of(f) {
        Some(v) => v.money(),
        None => clean_money(field_raw(f), cur),
    }
}

/// A flag on `field/<key>`, with the field's crop and text.
pub fn field_flag(check: &str, reason: &str, f: &Field) -> Flag {
    Flag::new(check, reason).on_table(&format!("field/{}", f.key)).crop(f.crop_ref.as_ref()).arg("raw", field_raw(f))
}

/// An amount that parses with no issue at all (any oddity means: do not compare on it).
pub fn clean_money(raw: &str, cur: Option<&str>) -> Option<Money> {
    // No currency known: any number of decimals is fine (the currency rule is not ours to guess).
    parse_amount(raw, CurrencyRules::for_code(cur.or(Some("ANY")))).ok().filter(|a| a.issues.is_empty()).map(|a| a.money)
}

/// A money cell's value in effect: the typed value (or fix), else its text if clean.
pub fn cell_money(c: &Cell, cur: Option<&str>) -> Option<Money> {
    match c.effective() {
        Some(v @ Value::Money { .. }) => v.money(),
        Some(Value::Int { v }) => v.parse().ok().map(|n| Money::new(n, 0)),
        Some(Value::Date { .. }) => None,
        // Text or unparsed (quantities are often typed as text): read the shown text strictly.
        _ => clean_money(display_text(c), cur),
    }
}

/// The first currency a column declares (statement currency).
pub fn currency(doc: &Document) -> Option<&str> {
    doc.tables.iter().flat_map(|t| t.columns.iter()).find_map(|c| c.cur.as_deref())
}

/// Σ of a column over data rows. `None` if any non-empty cell has no clean value.
pub fn column_sum(t: &Table, role: Role) -> Option<Money> {
    let col = t.column(role)?;
    let mut sum = Money::default();
    for r in t.rows.iter().filter(|r| r.kind == RowKind::Data) {
        let Some(c) = r.cell(&col.key) else { continue };
        if display_text(c).trim().is_empty() {
            continue;
        }
        sum = sum.checked_add(cell_money(c, col.cur.as_deref())?).ok()?;
    }
    Some(sum)
}

/// Money columns whose cells the numbers check reads.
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

/// A column's separator convention.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Convention {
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
pub fn convention(doc: &Document, t: &Table, col: &Column) -> Convention {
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

/// A column's Dr/Cr markers: its header and its data cells confirm single letters (D/C, م/د).
pub fn column_marks(t: &Table, col: &Column) -> ColumnMarks {
    let raws = t.rows.iter().filter(|r| r.kind == RowKind::Data).filter_map(|r| r.cell(&col.key)).map(|c| c.raw.as_str());
    ColumnMarks::scan(col.header.as_deref(), raws)
}

/// The parser's notes on a cell's text that the numbers check settles, so they are no question:
/// a European form ("1.234,56") in a column whose convention is European, and direction marks
/// that are all part of the locale's number symbols (the Arabic minus «؜-»).
#[derive(Debug, Clone, Copy)]
pub struct Settled {
    european: bool,
    marks: bool,
}

impl Settled {
    pub fn of(doc: &Document, t: &Table, col: &Column, raw: &str) -> Self {
        let european = separator_use(raw) == SepUse::European && convention(doc, t, col) == Convention::European;
        let marks = number_charset(raw, col.cur.as_deref()).is_some_and(|c| c.stray_marks.is_empty());
        Self { european, marks }
    }

    pub fn skips(&self, i: &Issue) -> bool {
        (self.european && *i == Issue::AmbiguousSeparator) || (self.marks && *i == Issue::BidiMarks)
    }
}

/// Days from 0000-03-01 (Hinnant), for date distances.
pub fn days(y: u32, m: u32, d: u32) -> i64 {
    let y = i64::from(y) - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (i64::from(m) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy
}

/// Arabic letters folded for comparing words (hamza forms, alef maqsura, taa marbuta,
/// marks, tatweel) plus lowercase Latin. Never used to change text, only to compare it.
pub fn fold(s: &str) -> String {
    s.chars()
        .filter_map(|c| match c {
            'أ' | 'إ' | 'آ' | 'ٱ' => Some('ا'),
            'ى' => Some('ي'),
            'ة' => Some('ه'),
            '\u{064B}'..='\u{065F}' | '\u{0670}' | 'ـ' => None,
            c => Some(c.to_lowercase().next().unwrap_or(c)),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn field_money_prefers_the_fix() {
        let mut f = Field { key: "total".into(), raw: "1,000".into(), ..Default::default() };
        assert_eq!(field_money(&f, None), Some(Money::new(1000, 0)));
        f.raw = "1,0OO".into();
        assert_eq!(field_money(&f, None), None, "unclean text is not compared");
        assert_eq!(field_flag("x", "k", &f).cell.as_deref(), Some("field/total"));
        assert_eq!(fold("إيداع نقدية"), "ايداع نقديه");
    }
}
