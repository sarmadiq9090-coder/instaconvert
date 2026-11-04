//! Amount in words vs figures. The words are read strictly (`tafqit::read_words`); a
//! mismatch is always flagged and never "repaired": we cannot know which side is wrong.
//! The flag carries the figures written out in words so the user can compare.
//!
//! Pairs checked: `Table.words` vs the printed total (else the column sum), and the
//! `words` field vs the `total` field (invoices, cheques).

use check_common::{column_sum, currency, field, field_flag, field_money, field_raw};
use linkme::distributed_slice;
use model::{CHECKS, Check, CropRef, Document, Flag, Money, Reason, Role};
use tafqit::{Lang, Unit, money_words, read_words};

pub struct Words;

#[distributed_slice(CHECKS)]
static WORDS: &dyn Check = &Words;

static REASONS: &[Reason] = &[
    Reason {
        key: "words_mismatch",
        ar: "المبلغ كتابةً يعني {words_value} ولا يطابق المبلغ رقمًا {figures} (كتابة الرقم: {in_words})",
        en: "The amount in words means {words_value}, which does not match the figures {figures} (the figures in words: {in_words})",
    },
    Reason {
        key: "words_unreadable",
        ar: "تعذّرت قراءة المبلغ كتابةً «{raw}»؛ قارنه بالرقم {figures}",
        en: "Could not read the amount in words “{raw}”; compare it with the figures {figures}",
    },
];

/// What the words say, in the figures' units: `None` when they cannot be compared.
fn words_value(text: &str, figures: Money, cur: Option<&str>) -> Option<Money> {
    let w = read_words(text)?;
    let sign = if figures.minor < 0 { -1 } else { 1 };
    if w.minor.is_none() {
        // Whole units only: no decimals to show ("1,600,000", not "1,600,000.000").
        return Some(Money::new(sign * i128::try_from(w.major).ok()?, 0));
    }
    let unit = w.unit.or_else(|| cur.and_then(Unit::find));
    // Subunit digits: the currency's (fils = 3), else the figures' own scale.
    let d = unit.and_then(Unit::sub_digits).map_or(figures.scale, |d| d as u8);
    let k = 10i128.checked_pow(u32::from(d))?;
    let minor = i128::try_from(w.major).ok()?.checked_mul(k)?.checked_add(i128::try_from(w.minor.unwrap_or(0)).ok()?)?;
    Some(Money::new(sign * minor, d))
}

fn compare(text: &str, figures: Money, figures_raw: &str, cur: Option<&str>, at: Flag, crop: Option<&CropRef>) -> Option<Flag> {
    let in_words = money_words(figures, cur, Lang::Ar).unwrap_or_default();
    match words_value(text, figures, cur) {
        None => Some(Flag { reason: "words_unreadable".into(), ..at }.crop(crop).arg("raw", text).arg("figures", figures_raw).warn()),
        Some(v) if v.same_value(figures) => None,
        Some(v) => Some(
            Flag { reason: "words_mismatch".into(), ..at }
                .crop(crop)
                .arg("words_value", numparse::format_like(figures_raw, v))
                .arg("figures", figures_raw)
                .arg("in_words", in_words)
                .impact(v.checked_sub(figures).map(|d| d.minor_string()).unwrap_or_default()),
        ),
    }
}

impl Check for Words {
    fn id(&self) -> &'static str {
        "words"
    }
    fn reasons(&self) -> &'static [Reason] {
        REASONS
    }
    fn run(&self, doc: &Document) -> Vec<Flag> {
        let mut out = Vec::new();
        let cur = currency(doc);
        for t in &doc.tables {
            let Some(w) = &t.words else { continue };
            if w.raw.trim().is_empty() {
                continue;
            }
            let col_cur = t.columns.iter().find_map(|c| c.cur.as_deref()).or(cur);
            let (figures, raw) = match &t.printed_total {
                Some(p) if p.minor.is_some() => match Money::from_parts(p.minor.as_deref().unwrap_or("0"), p.scale) {
                    Ok(m) => (m, p.raw.clone()),
                    Err(_) => continue,
                },
                // Unreadable printed total: the totals check flags it; nothing to compare.
                Some(_) => continue,
                None => match column_sum(t, Role::Amount) {
                    Some(m) => (m, m.to_string()),
                    None => continue,
                },
            };
            let at = Flag::new("words", "").on_table(&t.id);
            out.extend(compare(&w.raw, figures, &raw, col_cur, at, w.crop_ref.as_ref()));
        }
        if let (Some(w), Some(tot)) = (field(doc, "words"), field(doc, "total"))
            && let Some(m) = field_money(tot, cur)
        {
            out.extend(compare(field_raw(w), m, field_raw(tot), cur, field_flag("words", "", w), w.crop_ref.as_ref()));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::build::{doc, table, total};
    use model::{Field, PrintedTotal, Shape};

    fn with_words(printed: &str, words: &str) -> Vec<Flag> {
        let mut t = table("t0", Shape::TotalsOnly, &[("amount", Role::Amount)], &[&["1,000,000"], &["500,000"]]);
        t.columns[0].cur = Some("IQD".into());
        t.printed_total = Some(total(printed, "amount"));
        t.words = Some(PrintedTotal { raw: words.into(), minor: None, scale: 0, col: None, crop_ref: None });
        Words.run(&doc(vec![t]))
    }

    #[test]
    fn matching_words_raise_nothing() {
        assert!(with_words("1,500,000", "فقط مليون وخمسمائة ألف دينار عراقي لا غير").is_empty());
        assert!(with_words("1,500,000", "Say One Million Five Hundred Thousand Iraqi Dinars Only").is_empty());
    }

    #[test]
    fn mismatch_is_flagged_with_the_figures_in_words() {
        let f = with_words("1,500,000", "فقط مليون وستمائة ألف دينار عراقي لا غير");
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].reason, "words_mismatch");
        assert_eq!(f[0].args["words_value"], "1,600,000");
        assert_eq!(f[0].args["in_words"], "مليون وخمسمائة ألف دينار عراقي");
        assert!(f[0].suggestion.is_none(), "never guesses which side is wrong");
        assert_eq!(f[0].cell.as_deref(), Some("t0"));
    }

    #[test]
    fn unreadable_words_warn() {
        let f = with_words("1,500,000", "فقط مليون وخمسمائة ألف دينار مزور");
        assert_eq!(f[0].reason, "words_unreadable");
        assert_eq!(f[0].severity, model::Severity::Warn);
    }

    #[test]
    fn invoice_fields_with_subunits() {
        let mut d = doc(vec![]);
        d.fields = vec![
            Field { key: "total".into(), raw: "1,500.125".into(), ..Default::default() },
            Field {
                key: "words".into(), raw: "ألف وخمسمائة دينار عراقي ومائة وخمسة وعشرون فلساً".into(), ..Default::default()
            },
        ];
        assert!(Words.run(&d).is_empty());
        d.fields[1].raw = "ألف وخمسمائة دينار عراقي".into();
        let f = Words.run(&d);
        assert_eq!((f[0].reason.as_str(), f[0].cell.as_deref()), ("words_mismatch", Some("field/words")));
    }
}
