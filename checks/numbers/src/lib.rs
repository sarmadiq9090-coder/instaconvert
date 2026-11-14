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
//! - a column of money that no rule above looks at, because it was not read as money: one open
//!   warning on the column, never one per cell (see [`unread_or_unchecked_columns`]).
//!
//! Characters: every amount that parses is checked against the CLDR number symbols of its locale
//! (`numparse::number_charset`: digit system, then the column's currency, else the market's
//! locales). A character outside them (a space inside "1 000", "'", "−", "," with ٠–٩ digits …)
//! is a warning `num_foreign_chars` listing each one: the parser read past it, so it is never
//! left out silently. Direction marks inside a CLDR symbol (ALM in «؜-», LRM, RLM in Sorani) are
//! part of the number; any other mark is `num_bidi_marks`, as before.

use std::collections::BTreeMap;

use linkme::distributed_slice;
use model::walk::{CellView, cells_with, display_text};
use model::{CHECKS, Check, Document, Flag, Reason, Role, RowKind, Shape, Table};
use numparse::{AmountError, ColumnMarks, CurrencyRules, Issue, SepUse, number_charset, parse_amount, parse_amount_in, separator_use};

pub struct Numbers;

/// Fewer rows than this say nothing about what is usual in a column.
const MIN_ROWS_SPARSE: usize = 4;

/// One cell says nothing about a column: a stamp, a tick, one figure in a description.
const MIN_CELLS_COLUMN: usize = 2;

/// Currency words and symbols that can sit beside an amount, lower case. `parse_amount` takes few
/// of them, and a column of amounts with any other is read as text.
const CURRENCY_WORDS: &[&str] = &[
    "iqd",
    "usd",
    "sar",
    "aed",
    "kwd",
    "eur",
    "jod",
    "qar",
    "bhd",
    "omr",
    "egp",
    "try",
    "gbp",
    "chf",
    "lyd",
    "tnd",
    "syp",
    "lbp",
    "yer",
    "sdg",
    "mad",
    "dzd",
    "$",
    "€",
    "£",
    "₺",
    "﷼",
    "دينار",
    "ريال",
    "دولار",
    "درهم",
    "ليرة",
    "جنيه",
    "يورو",
    "د.ع",
    "ر.س",
    "د.ك",
    "د.أ",
    "د.ا",
    "د.إ",
    "ر.ق",
    "ر.ع",
    "ج.م",
    "ل.س",
    "ل.ل",
    "عراقي",
    "سعودي",
    "كويتي",
    "اردني",
    "أردني",
    "قطري",
    "بحريني",
    "عماني",
    "اماراتي",
    "إماراتي",
    "مصري",
    "امريكي",
    "أمريكي",
];

/// Whether a cell reads as an amount: a number beside a currency word, or a number written the way
/// money is written (grouped, or with 2 or 3 decimals). Bare digits, codes, percentages and
/// quantities with a unit do not.
fn looks_like_money(raw: &str) -> bool {
    let mut s: String = raw.chars().filter(|c| !c.is_whitespace() && !numparse::is_bidi_mark(*c)).collect::<String>().to_lowercase();
    let mut has_word = false;
    while let Some(rest) = CURRENCY_WORDS.iter().find_map(|w| s.strip_suffix(w).or_else(|| s.strip_prefix(w))) {
        s = rest.to_string();
        has_word = true;
    }
    let Ok(a) = parse_amount(&s, CurrencyRules { decimals: 6 }) else { return false };
    if a.issues.iter().any(|i| matches!(i, Issue::BadGrouping | Issue::MixedScripts)) {
        return false;
    }
    has_word || (s.contains([',', '.', '\u{066B}', '\u{066C}', '\u{2019}', '\'']) && matches!(a.money.scale, 0 | 2 | 3))
}

/// A column of money that the cell rules do not look at, since they follow the column's role:
/// - `Other`: no text in the whole column, yet the page shows ink in it (a reader was given the
///   cell and returned nothing). Numbers drawn as pictures look like this, and without a role the
///   cells would look like plain blanks.
/// - `Details`/`Other` with text: at least half of it reads as amounts (a currency `parse_amount`
///   refuses keeps a column from being profiled as money).
fn unread_or_unchecked_columns(t: &Table, out: &mut Vec<Flag>) {
    for col in t.columns.iter().filter(|c| matches!(c.role, Role::Details | Role::Other)) {
        let cells: Vec<_> = t.rows.iter().filter(|r| r.kind == RowKind::Data).filter_map(|r| r.cell(&col.key)).collect();
        let filled: Vec<&str> = cells.iter().map(|c| display_text(c).trim()).filter(|s| !s.is_empty()).collect();
        let flag =
            |reason: &str| Flag::new("numbers", reason).on_table(&t.id).arg("col", &col.key).arg("column", model::walk::header(col, model::Lang::Ar)).warn();
        if filled.is_empty() {
            let ink = cells.iter().filter(|c| c.reads.iter().any(|r| !r.reader.starts_with("online-"))).count();
            if ink >= MIN_CELLS_COLUMN {
                out.push(flag("num_column_unread").arg("ink", ink).arg("total", cells.len()));
            }
            continue;
        }
        let shaped = filled.iter().filter(|s| looks_like_money(s)).count();
        if shaped >= MIN_CELLS_COLUMN && shaped * 2 >= filled.len() {
            out.push(flag("num_column_unchecked").arg("shaped", shaped).arg("filled", filled.len()));
        }
    }
}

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
    Reason {
        key: "num_column_unread",
        ar: "نوع العمود «{column}» غير معروف، وفي {ink} من {total} صفًا حبر بلا نص مقروء: قد تكون أرقامًا مرسومة كصور؛ قارن العمود بالأصل",
        en: "The type of column “{column}” is unknown, and {ink} of {total} rows show ink with no readable text: these may be numbers drawn as pictures; compare the column with the original",
    },
    Reason {
        key: "num_column_unchecked",
        ar: "قُرئ العمود «{column}» نصًا، لكن {shaped} من {filled} خلية ممتلئة فيه تبدو مبالغ، فلم تُفحص كأرقام ولم تدخل في أي مجموع؛ قارن العمود بالأصل",
        en: "Column “{column}” was read as text, but {shaped} of its {filled} filled cells look like amounts, so they were not checked as numbers or counted in any total; compare the column with the original",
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
        key: "num_foreign_chars",
        ar: "في «{raw}» رموز لا تُكتب بها الأرقام في {locale}: {chars}؛ قُرئ الرقم دونها، فقارنه بالأصل",
        en: "“{raw}” has characters that numbers in {locale} are not written with: {chars}; the number was read without them, so compare it with the original",
    },
    Reason {
        key: "num_unusual_sign",
        ar: "إشارة سالبة بصيغة غير معتادة (أقواس أو - في النهاية)",
        en: "Negative sign in an unusual form (parentheses or a trailing -)",
    },
    Reason {
        key: "num_sign_conflict",
        ar: "في الخلية إشارة سالبة وعلامة مدين/دائن معًا؛ أيهما المقصود؟",
        en: "The cell has both a minus sign and a Dr/Cr marker; which one is meant?",
    },
    Reason {
        key: "num_wrong_side",
        ar: "علامة الطرف الآخر في هذا العمود (دائن في عمود المدين أو العكس)؛ لم تُغيَّر الإشارة",
        en: "The other side's marker in this column (Cr under Debit, or the reverse); the sign was not changed",
    },
    Reason {
        key: "num_side_unknown", ar: "علامة مدين/دائن في عمود لا معنى لها فيه", en: "A Dr/Cr marker in a column where it has no meaning"
    },
    Reason {
        key: "num_unconfirmed_letter",
        ar: "حرف مفرد بجانب الرقم قد يعني مدين أو دائن، ولا يؤكد ذلك عنوان العمود ولا بقية خلاياه",
        en: "A single letter beside the number may mean debit or credit, but neither the header nor the other cells confirm it",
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

/// `raw` with each `sep` that sits between two digits replaced by `with` (or removed).
fn swap_between_digits(raw: &str, sep: char, with: Option<char>) -> String {
    let cs: Vec<char> = raw.chars().collect();
    let digit = |c: Option<&char>| c.is_some_and(|c| numparse::digit_value(*c).is_some());
    let mut out = String::with_capacity(raw.len());
    for (i, &c) in cs.iter().enumerate() {
        if c == sep && i > 0 && digit(cs.get(i - 1)) && digit(cs.get(i + 1)) {
            out.extend(with);
        } else {
            out.push(c);
        }
    }
    out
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
        // No minor unit (JPY), or one not used in practice (IQD fils): one separator before
        // exactly three digits can only group thousands. Unless the column prints its fils in
        // full on most rows: then the separators check reads its '.' as the decimal mark (and
        // asks of a "3,107" among them), and this check does not contradict it.
        let printed: Vec<u8> = cells.iter().filter_map(|(_, c)| parse_amount(c.raw.trim(), rules).ok()).map(|a| a.money.scale).collect();
        let whole = rules.decimals == 0 || (CurrencyRules::whole_units_in_practice(col.cur.as_deref()) && !rules.minor_in_use(&printed));
        let mut scales: Vec<(usize, u8)> = Vec::new();
        for (i, (r, c)) in cells.iter().enumerate() {
            let raw = c.raw.trim();
            let Ok(a) = parse_amount(raw, rules) else { continue };
            let f = |k: &str| Flag::new("numbers", k).at(&model::CellRef::new(&t.id, &r.id, &col.key)).crop(c.crop_ref.as_ref()).arg("raw", raw);
            let SepUse::Ambiguous(sep) = separator_use(raw) else {
                scales.push((i, a.money.scale));
                continue;
            };
            // The parser read ',' as grouping and '.' as decimal. A currency written in
            // whole units makes "." grouping whatever the convention ("1.000" IQD ≠ 1).
            let other_reading = match conv {
                _ if whole && sep == '.' => true,
                Convention::English => false,
                Convention::Assumed => {
                    // In a whole-unit currency (IQD) "," can only group: nothing assumed.
                    assumed |= !whole;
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
                // Only the mark between digits: the dot of «د.ع» or "Dr." stays.
                let text = swap_between_digits(raw, sep, if sep == ',' { Some('.') } else { None });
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
        // Dr/Cr markers per column: its header and cells confirm single letters (D/C, م/د).
        let mut marks: BTreeMap<(&str, &str), ColumnMarks> = BTreeMap::new();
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
            let cm = marks.entry((v.table.id.as_str(), v.column.key.as_str())).or_insert_with(|| {
                let raws = v.table.rows.iter().filter(|r| r.kind == RowKind::Data).filter_map(|r| r.cell(&v.column.key)).map(|c| c.raw.as_str());
                ColumnMarks::scan(v.column.header.as_deref(), raws)
            });
            match parse_amount_in(raw, CurrencyRules::for_code(v.column.cur.as_deref()), cm.sides(v.column.role, raw)) {
                Err(AmountError::TooLarge) => out.push(f("num_too_large")),
                Err(_) => out.push(f("num_unparsed")),
                Ok(a) => {
                    // "1.234,56" in a European column is not a question.
                    let settled_eu = separator_use(raw) == SepUse::European && convention(doc, v.table, v.column) == Convention::European;
                    let chars = number_charset(raw, v.column.cur.as_deref());
                    // Marks that are all part of the locale's symbols (the Arabic minus «؜-») are not hidden.
                    let marks_in_symbols = chars.as_ref().is_some_and(|c| c.stray_marks.is_empty());
                    let skip = |i: &Issue| (settled_eu && *i == Issue::AmbiguousSeparator) || (marks_in_symbols && *i == Issue::BidiMarks);
                    for i in a.issues.into_iter().filter(|i| !skip(i)) {
                        let key = match i {
                            Issue::MixedScripts => "num_mixed_scripts",
                            Issue::BadGrouping => "num_bad_grouping",
                            Issue::AmbiguousSeparator => "num_ambiguous_sep",
                            Issue::BidiMarks => "num_bidi_marks",
                            Issue::UnusualSign => "num_unusual_sign",
                            Issue::SignConflict => "num_sign_conflict",
                            Issue::WrongSide => "num_wrong_side",
                            Issue::SideUnknown => "num_side_unknown",
                            Issue::UnconfirmedLetter => "num_unconfirmed_letter",
                            Issue::TooManyDecimals => "num_too_many_decimals",
                        };
                        out.push(f(key));
                    }
                    if let Some(c) = chars.filter(|c| !c.foreign.is_empty()) {
                        out.push(f("num_foreign_chars").arg("chars", c.foreign_text()).arg("locale", c.label()).warn());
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
            unread_or_unchecked_columns(t, &mut out);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use model::build::{doc, table};

    fn column_flags(d: &model::Document) -> Vec<(String, String)> {
        Numbers
            .run(d)
            .into_iter()
            .filter(|f| f.reason.starts_with("num_column_"))
            .map(|f| (f.reason.clone(), f.args.get("col").cloned().unwrap_or_default()))
            .collect()
    }

    /// A one-column table: `role` over these cells.
    fn one(role: Role, rows: &[&'static str]) -> Vec<(String, String)> {
        let rr: Vec<[&str; 1]> = rows.iter().map(|r| [*r]).collect();
        let rr: Vec<&[&str]> = rr.iter().map(|r| &r[..]).collect();
        column_flags(&doc(vec![table("t0", Shape::NoTotal, &[("c", role)], &rr)]))
    }

    /// Cells with nothing in them, each with a reader that was given ink and returned nothing.
    fn unread(reader: &str, rows: usize, inked: usize) -> model::Document {
        let rr = vec![[""; 1]; rows];
        let rr: Vec<&[&str]> = rr.iter().map(|r| &r[..]).collect();
        let mut t = table("t0", Shape::NoTotal, &[("other", Role::Other)], &rr);
        for r in t.rows.iter_mut().take(inked) {
            r.cells[0].reads = vec![model::Read { reader: reader.into(), raw: String::new(), p_min: 0.0, alts: vec![] }];
        }
        doc(vec![t])
    }

    #[test]
    fn ink_with_no_text_across_a_column_with_no_role_is_one_warning() {
        // The text layer's mark and an OCR reader that read nothing say the same thing.
        for reader in ["text-layer-ink", "ppocr-v5-ar"] {
            let d = unread(reader, 6, 6);
            let f: Vec<_> = Numbers.run(&d).into_iter().filter(|f| f.reason == "num_column_unread").collect();
            assert_eq!(f.len(), 1, "one for the column, none per cell");
            assert_eq!(f[0].severity, model::Severity::Warn);
            assert!(f[0].is_open(), "open, so the document cannot read as consistent");
            assert_eq!(f[0].cell.as_deref(), Some("t0"));
            assert_eq!((f[0].args["col"].as_str(), f[0].args["ink"].as_str(), f[0].args["total"].as_str()), ("other", "6", "6"));
        }
        // Mostly blank, as a debit column is: still a column of marks.
        assert_eq!(column_flags(&unread("text-layer-ink", 20, 2)).len(), 1);
    }

    #[test]
    fn no_ink_or_one_mark_or_an_online_reader_is_not_an_unread_column() {
        assert!(column_flags(&unread("text-layer-ink", 6, 0)).is_empty(), "a ruled column left empty");
        assert!(column_flags(&unread("text-layer-ink", 6, 1)).is_empty(), "a stamp or a tick");
        assert!(column_flags(&unread("online-azure", 6, 6)).is_empty(), "an online reader was not given ink by us");
    }

    #[test]
    fn a_decision_on_the_cells_ends_the_unread_warning() {
        let mut d = unread("text-layer-ink", 3, 3);
        for r in &mut d.tables[0].rows {
            let value = model::Value::Text { s: "note".into() };
            r.cells[0].fix = Some(model::Fix { original: String::new(), value, raw: "note".into(), reason: "typed".into(), by: model::FixBy::User });
        }
        assert!(column_flags(&d).is_empty());
    }

    #[test]
    fn amounts_read_as_text_are_one_warning_on_the_column() {
        let want = vec![("num_column_unchecked".to_string(), "c".to_string())];
        // Currencies `parse_amount` refuses, in either place, in either case, with their qualifier.
        assert_eq!(one(Role::Details, &["1,250.00 JOD", "75.50 JOD", "300.00 JOD"]), want);
        assert_eq!(one(Role::Details, &["JOD 1,250.00", "JOD 75.50"]), want);
        assert_eq!(one(Role::Details, &["1,250.00 usd", "75.50 usd"]), want);
        assert_eq!(one(Role::Details, &["1,250 ريال", "750 ريال", "300 ريال"]), want);
        assert_eq!(one(Role::Details, &["25000 دينار عراقي", "1500 دينار عراقي"]), want);
        assert_eq!(one(Role::Details, &["١٬٢٥٠٫٠٠ د.ك", "٧٥٫٥٠ د.ك"]), want);
        // Half of the column is enough: `profile_role` asks for more than half to parse.
        assert_eq!(one(Role::Details, &["1,250.00", "75.50", "see note", "n/a"]), want);
        // A column the header calls text, holding plain amounts.
        assert_eq!(one(Role::Details, &["1,250.00", "2,000", "300.00"]), want);
    }

    #[test]
    fn the_flag_says_which_column_and_each_column_gets_its_own() {
        let rows: &[&[&str]] = &[&["1.00 JOD", "2.00 JOD"], &["3.00 JOD", "4.00 JOD"]];
        let mut t = table("t0", Shape::NoTotal, &[("details", Role::Details), ("other", Role::Other)], rows);
        t.columns[1].header = Some("Instalment".into());
        let f: Vec<_> = Numbers.run(&doc(vec![t])).into_iter().filter(|f| f.reason == "num_column_unchecked").collect();
        assert_eq!(f.iter().map(|f| f.args["col"].as_str()).collect::<Vec<_>>(), ["details", "other"]);
        for lang in [model::Lang::Ar, model::Lang::En] {
            let text = model::reason_text(&f[1].reason, &f[1].args, lang);
            assert!(text.contains("Instalment") && text.contains('2') && !text.contains('{'), "{text}");
        }
    }

    #[test]
    fn columns_that_hold_no_money_get_no_column_flag() {
        let none = |role: Role, rows: &[&'static str]| assert!(one(role, rows).is_empty(), "{role:?} {rows:?}");
        // Serial numbers and long references, whatever they were read as.
        none(Role::Serial, &["1", "2", "3", "4", "5", "6"]);
        none(Role::Serial, &["1,001", "1,002", "1,003"]);
        none(Role::Details, &["44512", "44890", "45021", "45500"]);
        // Reference codes.
        none(Role::Details, &["INV-00123", "INV-00124", "INV-00131", "INV-00140"]);
        none(Role::Details, &["TRX 44512", "TRX 44890", "TRX 45021"]);
        none(Role::Other, &["AB12/2026", "AC88/2026", "AD03/2026"]);
        // Phones, dates, percentages, quantities with a unit, one decimal, more decimals than money has.
        none(Role::Details, &["0770 123 4567", "0771 987 6543", "0780 555 0101"]);
        none(Role::Details, &["12.05.2026", "13.05.2026", "14.05.2026"]);
        none(Role::Details, &["5.00%", "7.50%", "10.00%"]);
        none(Role::Details, &["2.50 kg", "1.75 kg", "10.00 kg"]);
        none(Role::Details, &["1.5", "2.5", "3.5"]);
        none(Role::Details, &["33.31234", "44.45678"]);
        // Words, with a figure now and then.
        none(Role::Details, &["rent", "fee 1,250.00", "stationery", "1,250.00", "transfer", "cash"]);
        // One amount says nothing about a column, even a one-row table's.
        none(Role::Details, &["1,250.00 JOD"]);
        // Money columns have their own rules; dates are not money.
        none(Role::Amount, &["1,250.00 JOD", "75.50 JOD"]);
        none(Role::Date, &["1,250.00", "75.50"]);
    }

    /// Subtotal rows are not the column's data.
    #[test]
    fn only_data_rows_count_for_a_column() {
        let mut t = table("t0", Shape::NoTotal, &[("c", Role::Details)], &[&["rent"], &["1,250.00"], &["75.50"]]);
        assert_eq!(column_flags(&doc(vec![t.clone()])).len(), 1);
        t.rows[2].kind = RowKind::Subtotal;
        assert!(column_flags(&doc(vec![t])).is_empty());
    }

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

    /// CLDR symbols decide which characters a number may have; anything else is listed.
    #[test]
    fn characters_outside_the_locale_are_flagged() {
        let foreign = |rows: &[&str], cur: Option<&str>| {
            let rr: Vec<Vec<&str>> = rows.iter().map(|r| vec![*r]).collect();
            let rr: Vec<&[&str]> = rr.iter().map(Vec::as_slice).collect();
            let mut t = table("t0", Shape::NoTotal, &[("a", Role::Amount)], &rr);
            t.columns[0].cur = cur.map(String::from);
            Numbers.run(&doc(vec![t])).into_iter().filter(|f| matches!(f.reason.as_str(), "num_foreign_chars" | "num_bidi_marks")).collect::<Vec<_>>()
        };
        // Clean amounts in each market's own symbols: nothing.
        assert!(foreign(&["25,000", "-1,500", "(300)", "1,000 IQD"], Some("IQD")).is_empty());
        assert!(foreign(&["٣٤١٬٠٠٠٫٥٠", "\u{061C}-٥٠٠", "١٥"], None).is_empty(), "ALM is part of the Arabic minus");
        assert!(foreign(&["\u{200F}-١٢٥"], Some("IQD")).is_empty(), "RLM is part of the Sorani minus");
        assert!(foreign(&["1.234,56", "2.500,00"], Some("EUR")).is_empty());
        // A space where groups are commas, Western separators with Arabic-Indic digits.
        let f = foreign(&["1 000 000", "١٢,٥٠٠"], None);
        let got: Vec<(&str, &str, &str)> = f.iter().map(|f| (f.cell.as_deref().unwrap(), f.args["chars"].as_str(), f.args["locale"].as_str())).collect();
        assert_eq!(got, [("t0/r0/a", "U+0020", "en 0–9"), ("t0/r1/a", ", U+002C", "ar ٠–٩")]);
        assert!(f.iter().all(|f| f.reason == "num_foreign_chars" && f.severity == model::Severity::Warn && f.is_open()));
        for lang in [model::Lang::Ar, model::Lang::En] {
            let text = model::reason_text(&f[1].reason, &f[1].args, lang);
            assert!(text.contains("١٢,٥٠٠") && text.contains("U+002C") && !text.contains('{'), "{text}");
        }
        // A stray mark stays `num_bidi_marks`.
        let f = foreign(&["\u{200F}1,000"], None);
        assert_eq!(f.iter().map(|f| f.reason.as_str()).collect::<Vec<_>>(), ["num_bidi_marks"]);
        // Unparsed cells are already errors; no second flag.
        assert!(foreign(&["1,0O0"], None).is_empty());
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
        // IQD is written in whole dinars (fils are not in use): "," can only group, nothing was assumed.
        assert!(col(&amounts, Some("IQD")).is_empty());
        // Otherwise: no cell flag, one info note for the table (never open).
        assert_eq!(col(&amounts, None), note, "no currency: same default");
        assert_eq!(col(&amounts, Some("SAR")), note);
        let rows: Vec<Vec<&str>> = amounts.iter().map(|a| vec![*a]).collect();
        let rr: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
        let f = Numbers.run(&doc(vec![table("t0", Shape::NoTotal, &[("a", Role::Amount)], &rr)]));
        assert!(f.iter().all(|x| x.severity == model::Severity::Info && !x.is_open()));
        assert!(col(&["1,234", "35.13", "1,250,000"], Some("USD")).is_empty());
        // "1.000" in a whole-unit currency is never one dinar without a flag.
        assert_eq!(col(&["1.000"], Some("IQD")), vec![("t0/r0/a".into(), "num_sep_convention".into())]);
        // ISO 4217 gives IQD 3 minor digits: fils written in full are clean, not flagged.
        assert!(col(&["1,250,000.250", "12,500.000", "750"], Some("IQD")).is_empty());
        // KWD really uses its fils: "1.500" reads both ways, so the table gets the info note.
        assert_eq!(col(&["1.500"], Some("KWD")), note);
    }

    /// The dot of «د.ع» or "Dr." is not a separator: "12.500 د.ع" is not a European column's
    /// 12.5 read without a question (whole dinars: "." groups, so it is 12500).
    #[test]
    fn a_currency_or_side_word_does_not_make_a_column_european() {
        for raw in ["12.500 د.ع", "د.ع 12.500", "١٢.٥٠٠ د.ع", "12.500 Dr."] {
            let f = col(&[raw], Some("IQD"));
            assert!(f.contains(&("t0/r0/a".into(), "num_sep_convention".into())), "{raw}: {f:?}");
        }
        for rows in [["589,000 د.ع", "125,000 د.ع", "12.500 د.ع"], ["589,000 Dr.", "125,000 Dr.", "12.500 Dr."]] {
            let f = col(&rows, Some("IQD"));
            assert!(f.contains(&("t0/r2/a".into(), "num_sep_convention".into())), "{rows:?}: {f:?}");
            // "589,000" can only group thousands: no question on the first two rows.
            assert!(f.iter().all(|x| x.0 == "t0/r2/a"), "{rows:?}: {f:?}");
        }
        // The suggestion keeps the word: 12500, not a parse failure.
        let rr: Vec<&[&str]> = vec![&["12.500 د.ع"]];
        let mut t = table("t0", Shape::NoTotal, &[("a", Role::Amount)], &rr);
        t.columns[0].cur = Some("IQD".into());
        let f = Numbers.run(&doc(vec![t]));
        let s = f.iter().find(|x| x.reason == "num_sep_convention").unwrap();
        assert_eq!(s.suggestion.as_deref(), Some("12500"));
    }

    /// IQD fils printed in full on most rows: the separators check reads "3,107" as 3.107 among
    /// them, so "12.500" is not also asked as 12500 here (the two checks would contradict).
    #[test]
    fn iqd_fils_in_use_by_the_column_are_not_thousands() {
        let f = col(&["12.500", "7.250", "3,107", "4.000"], Some("IQD"));
        assert!(f.iter().all(|x| x.1 != "num_sep_convention"), "{f:?}");
        // One "12.500" among whole thousands is still asked.
        let f = col(&["589,000", "125,000", "12.500", "74,500"], Some("IQD"));
        assert_eq!(f.iter().filter(|x| x.1 == "num_sep_convention").map(|x| x.0.as_str()).collect::<Vec<_>>(), ["t0/r2/a"]);
        // Two of four is no majority: still whole dinars.
        let f = col(&["12.500", "7.250", "589,000", "125,000"], Some("IQD"));
        assert_eq!(f.iter().filter(|x| x.1 == "num_sep_convention").count(), 2, "{f:?}");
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

    /// Cell flags of one money column, as (reason, row).
    fn marker_flags(role: Role, header: Option<&str>, rows: &[&'static str]) -> Vec<(String, String)> {
        let rr: Vec<[&str; 1]> = rows.iter().map(|r| [*r]).collect();
        let rr: Vec<&[&str]> = rr.iter().map(|r| &r[..]).collect();
        let mut t = table("t0", Shape::NoTotal, &[("c", role)], &rr);
        t.columns[0].header = header.map(String::from);
        Numbers
            .run(&doc(vec![t]))
            .into_iter()
            .filter(|f| f.cell.as_deref().is_some_and(|c| c.contains("/r")))
            .map(|f| (f.reason, f.cell.unwrap_or_default()))
            .collect()
    }

    #[test]
    fn dr_cr_markers_are_parsed_not_flagged() {
        assert!(marker_flags(Role::Balance, None, &["1,250.00 Cr", "300.00 Dr", "Cr 75.00", "\u{200F}٣٤٥٫٥٠ مدين"]).iter().all(|f| f.0 == "num_bidi_marks"));
        assert!(marker_flags(Role::Debit, None, &["500 Dr", "Dr 20", "٥٠٠ مدين"]).is_empty());
        assert!(marker_flags(Role::Credit, Some("Credit"), &["500", "٥٠٠ دائن", "1,000.00 CR"]).is_empty());
    }

    #[test]
    fn dr_cr_questions_are_flagged() {
        assert_eq!(marker_flags(Role::Debit, None, &["500 Dr", "300 Cr"]), vec![("num_wrong_side".into(), "t0/r1/c".into())]);
        assert_eq!(marker_flags(Role::Balance, None, &["-500 Cr", "300"]), vec![("num_sign_conflict".into(), "t0/r0/c".into())]);
    }

    #[test]
    fn single_letters_need_the_column_to_confirm_them() {
        // A stray letter in a column of plain amounts.
        assert_eq!(marker_flags(Role::Balance, None, &["100", "200", "300 C", "400"]), vec![("num_unconfirmed_letter".into(), "t0/r2/c".into())]);
        // A D/C column, a header naming the family, Arabic letters beside an Arabic word marker.
        assert!(marker_flags(Role::Balance, None, &["100 C", "50 D", "300 C"]).is_empty());
        assert!(marker_flags(Role::Balance, Some("Balance (Dr/Cr)"), &["100", "200", "300 C"]).is_empty());
        assert!(marker_flags(Role::Balance, None, &["١٠٠ دائن", "٢٠٠ م", "٣٠٠"]).is_empty());
        // The other family does not confirm.
        assert_eq!(marker_flags(Role::Balance, Some("الرصيد (مدين/دائن)"), &["100", "200", "300 C"]).len(), 1);
    }
}
