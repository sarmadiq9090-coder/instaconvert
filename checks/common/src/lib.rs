//! Helpers shared by checks. Read-only: nothing here changes a value.

use model::walk::display_text;
use model::{Cell, Document, Field, Flag, Money, Role, RowKind, Table, Value};
use numparse::{CurrencyRules, parse_amount};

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
