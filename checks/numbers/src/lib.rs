//! Strict numbers. Every amount cell is re-parsed from its raw text; anything
//! the strict parser refuses or finds odd becomes a flag. Values never change here.

use linkme::distributed_slice;
use model::walk::cells_with;
use model::{CHECKS, Check, Document, Flag, Reason, Role, Shape};
use numparse::{AmountError, CurrencyRules, Issue, parse_amount};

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
];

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
            ]
        );
    }
}
