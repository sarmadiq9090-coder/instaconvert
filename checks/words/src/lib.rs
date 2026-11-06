//! Amount in words vs figures. The words are read strictly (`tafqit::read_words`); a
//! mismatch is always flagged and never "repaired": we cannot know which side is wrong.
//! The flag carries the figures written out in words so the user can compare.
//!
//! Currency is compared explicitly: the words must name the figures' currency (all of
//! their currency words together, never the first catalog match), an ambiguous name
//! with no figures' currency is flagged, and subunits must fit the currency
//! (125 fils < 1000; "150 هللة" is not 1.50 carried over, it is ill-formed).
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
    Reason {
        key: "words_currency",
        ar: "المبلغ كتابةً بعملة {named} لكن المبلغ رقمًا بعملة {currency}",
        en: "The amount in words is in {named} but the figures are in {currency}",
    },
    Reason {
        key: "words_currency_unknown",
        ar: "المبلغ كتابةً بعملة لا نعرفها («{raw}»)؛ لم نتمكن من مقارنة العملة",
        en: "The amount in words is in a currency we do not know (“{raw}”); the currency could not be compared",
    },
    Reason {
        key: "words_unchecked",
        ar: "لم نتمكن من مقارنة المبلغ كتابةً بالرقم: المبلغ رقمًا «{raw}» غير مقروء",
        en: "The amount in words could not be compared: the figures “{raw}” could not be read",
    },
    Reason {
        key: "words_currency_ambiguous",
        ar: "عملة المبلغ كتابةً غير محددة (قد تكون {named})؛ تأكد منها",
        en: "The currency of the amount in words is not clear (it could be {named}); check it",
    },
    Reason {
        key: "words_subunit",
        ar: "الكسور في المبلغ كتابةً ({minor}) أكبر من أن تكون أجزاءً من الوحدة (الحد {limit})",
        en: "The fraction in the amount in words ({minor}) is too large to be part of one unit (limit {limit})",
    },
];

fn codes(us: &[&'static Unit]) -> String {
    us.iter().filter_map(|u| u.code).collect::<Vec<_>>().join("، ")
}

/// Compare words with figures. Every way the comparison could be a guess (currency
/// unclear, words ill-formed, subunits that do not fit) is a flag, never a pass.
fn compare(text: &str, figures: Money, figures_raw: &str, cur: Option<&str>, at: Flag, crop: Option<&CropRef>) -> Vec<Flag> {
    let mut out = Vec::new();
    let flag = |reason: &str| Flag { reason: reason.into(), ..at.clone() }.crop(crop);
    let unreadable = || flag("words_unreadable").arg("raw", text).arg("figures", figures_raw).warn();
    let Some(w) = read_words(text) else { return vec![unreadable()] };
    let is_fig = |u: &&&Unit| cur.is_some_and(|c| Unit::find(c).is_some_and(|f| f.id == u.id) || u.code.is_some_and(|k| k.eq_ignore_ascii_case(c)));
    let fig_unit = cur.and_then(Unit::find);
    // The currency whose subunit digits apply; `None` with words that name one = unknown.
    let unit: Option<&Unit> = match (w.units.as_slice(), cur) {
        // A currency word we do not know (rupees…): never "no currency".
        ([], _) if w.currency_named => {
            out.push(flag("words_currency_unknown").arg("raw", text));
            None
        }
        ([], _) => fig_unit,
        (us, Some(c)) => match us.iter().find(is_fig) {
            Some(u) => Some(*u),
            None => {
                out.push(flag("words_currency").arg("named", codes(us)).arg("currency", c));
                fig_unit
            }
        },
        ([u], None) => Some(*u),
        (us, None) => {
            out.push(flag("words_currency_ambiguous").arg("named", codes(us)).warn());
            None
        }
    };
    let sign = if figures.minor < 0 { -1 } else { 1 };
    let Ok(major) = i128::try_from(w.major) else { return vec![unreadable()] };
    // When the subunits cannot be placed (currency unknown or unclear, or subunits that do
    // not fit), the whole units can still be compared: report that too, never stop early.
    let whole_units = |out: &mut Vec<Flag>| {
        let int = figures.minor.abs() / 10i128.pow(u32::from(figures.scale));
        if int != major {
            let v = Money::new(sign * major, 0);
            out.push(
                flag("words_mismatch")
                    .arg("words_value", numparse::show_like(figures_raw, v))
                    .arg("figures", figures_raw)
                    .arg("in_words", money_words(figures, cur, Lang::Ar).unwrap_or_default()),
            );
        }
    };
    let v = match w.minor {
        // Whole units only: no decimals to show ("1,600,000", not "1,600,000.000").
        None => Money::new(sign * major, 0),
        Some(minor) => {
            // Subunit digits: the currency's (fils = 3); with no currency anywhere, the
            // figures' own scale. Words naming an unclear currency cannot be placed.
            let d = match unit {
                Some(u) => u.sub_digits().map(|d| d as u8),
                None if !w.currency_named => Some(figures.scale),
                None => None,
            };
            let Some(d) = d else {
                if w.currency_named && unit.is_none() {
                    // Already flagged as unknown/unclear currency.
                } else {
                    out.push(unreadable());
                }
                whole_units(&mut out);
                return out;
            };
            let k = 10i128.pow(u32::from(d));
            let Ok(minor) = i128::try_from(minor) else { return vec![unreadable()] };
            if minor >= k {
                out.push(flag("words_subunit").arg("minor", minor).arg("limit", k - 1));
                whole_units(&mut out);
                return out;
            }
            let Some(m) = major.checked_mul(k).and_then(|x| x.checked_add(minor)) else { return vec![unreadable()] };
            Money::new(sign * m, d)
        }
    };
    if !v.same_value(figures) {
        let in_words = money_words(figures, cur, Lang::Ar).unwrap_or_default();
        out.push(
            flag("words_mismatch")
                .arg("words_value", numparse::show_like(figures_raw, v))
                .arg("figures", figures_raw)
                .arg("in_words", in_words)
                .impact(v.checked_sub(figures).map(|d| d.minor_string()).unwrap_or_default()),
        );
    }
    out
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
            // The currency of the column the total belongs to (statements can mix columns).
            let total_col = t.printed_total.as_ref().and_then(|p| p.col.as_deref()).and_then(|k| t.columns.iter().find(|c| c.key == k));
            let col_cur = total_col.or_else(|| t.column(Role::Amount)).and_then(|c| c.cur.as_deref()).or(cur);
            let unchecked = |raw: &str| Flag::new("words", "words_unchecked").on_table(&t.id).crop(w.crop_ref.as_ref()).arg("raw", raw);
            // Figures that cannot be read are a flag, never a skipped comparison.
            let (figures, raw) = match &t.printed_total {
                Some(p) => match p.minor.as_deref().map(|m| Money::from_parts(m, p.scale)) {
                    Some(Ok(m)) => (m, p.raw.clone()),
                    _ => {
                        out.push(unchecked(&p.raw));
                        continue;
                    }
                },
                None => match column_sum(t, Role::Amount) {
                    Some(m) => (m, m.to_string()),
                    None => {
                        out.push(unchecked(""));
                        continue;
                    }
                },
            };
            let at = Flag::new("words", "").on_table(&t.id);
            out.extend(compare(&w.raw, figures, &raw, col_cur, at, w.crop_ref.as_ref()));
        }
        if let (Some(w), Some(tot)) = (field(doc, "words"), field(doc, "total")) {
            match field_money(tot, cur) {
                Some(m) => out.extend(compare(field_raw(w), m, field_raw(tot), cur, field_flag("words", "", w), w.crop_ref.as_ref())),
                // "100.5005" in IQD (three decimals, 1000 fils) does not parse cleanly: say so.
                None => out.push(field_flag("words", "words_unchecked", tot).arg("raw", field_raw(tot))),
            }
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

    fn invoice(total: &str, words: &str, cur: Option<&str>) -> Vec<String> {
        let mut t = model::build::table("t0", Shape::NoTotal, &[("amount", Role::Amount)], &[]);
        t.columns[0].cur = cur.map(String::from);
        let mut d = doc(vec![t]);
        d.fields = vec![
            Field { key: "total".into(), raw: total.into(), ..Default::default() },
            Field { key: "words".into(), raw: words.into(), ..Default::default() },
        ];
        Words.run(&d).into_iter().map(|f| f.reason).collect()
    }

    /// Each of these used to pass as consistent.
    #[test]
    fn currency_is_compared_not_guessed() {
        // OMR (baisa, 3 digits) was read as SAR (halala, 2 digits).
        assert!(invoice("100.500", "مائة ريال عماني وخمسمائة بيسة", Some("OMR")).is_empty());
        assert_eq!(invoice("100.50", "مائة ريال عماني وخمسمائة بيسة", Some("SAR")), vec!["words_currency", "words_subunit"]);
        assert_eq!(invoice("100", "مائة دينار عراقي", Some("USD")), vec!["words_currency"]);
        assert_eq!(invoice("100", "مائة ريال", None), vec!["words_currency_ambiguous"]);
        assert!(invoice("100", "مائة ريال", Some("SAR")).is_empty(), "the figures settle it");
        // Subunits that do not fit are not carried into the units.
        // 100 riyals in words vs 101 in figures: the whole units are compared too.
        assert_eq!(invoice("101.50", "مائة ريال سعودي ومائة وخمسون هللة", Some("SAR")), vec!["words_subunit", "words_mismatch"]);
        assert_eq!(invoice("100.50", "مائة ريال سعودي ومائة وخمسون هللة", Some("SAR")), vec!["words_subunit"]);
        assert_eq!(invoice("1,000", "Twelve Hundred Dinars", Some("IQD")), vec!["words_unreadable"]);
    }

    /// Currency trouble plus subunits: the whole units are still compared.
    #[test]
    fn currency_problems_do_not_hide_the_amount() {
        assert_eq!(invoice("100.50", "مائتا روبية وخمسون بيسة", Some("SAR")), vec!["words_currency_unknown", "words_mismatch"]);
        assert_eq!(invoice("100.50", "مائة روبية وخمسون بيسة", Some("SAR")), vec!["words_currency_unknown"]);
        assert_eq!(invoice("100.500", "مائتا دينار وخمسون فلساً", None), vec!["words_currency_ambiguous", "words_mismatch"]);
        assert_eq!(invoice("101.50", "مائتا ريال سعودي ومائة وخمسون هللة", Some("SAR")), vec!["words_subunit", "words_mismatch"]);
    }

    #[test]
    fn unknown_currency_and_unreadable_figures_are_flagged() {
        // "rupees" used to be skipped as filler: the currency was never compared.
        assert_eq!(invoice("100", "One Hundred Rupees Only", Some("IQD")), vec!["words_currency_unknown"]);
        // Figures the currency cannot have: the pair used to be skipped silently.
        assert_eq!(invoice("100.5005", "مائة دينار عراقي", Some("IQD")), vec!["words_unchecked"]);
        // IQD has fils (1000 to the dinar): 100.50 is 100 dinars and 500 fils, not 100 dinars.
        assert_eq!(invoice("100.50", "مائة دينار عراقي", Some("IQD")), vec!["words_mismatch"]);
        assert!(invoice("100.50", "مائة دينار عراقي وخمسمائة فلس", Some("IQD")).is_empty());
        assert!(invoice("1,000.500", "ألف دينار عراقي وخمسمائة فلس", Some("IQD")).is_empty());
        assert!(invoice("1,500,000", "مليون وخمسمائة ألف دينار عراقي", Some("IQD")).is_empty());
        let mut t = model::build::table("t0", Shape::TotalsOnly, &[("amount", Role::Amount)], &[&["1,0O0"]]);
        t.words = Some(PrintedTotal { raw: "ألف دينار".into(), minor: None, scale: 0, col: None, crop_ref: None });
        assert_eq!(Words.run(&doc(vec![t])).iter().map(|f| f.reason.as_str()).collect::<Vec<_>>(), vec!["words_unchecked"]);
    }
}
