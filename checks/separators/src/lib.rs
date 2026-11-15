//! Separators. Some misreads are made the same way by every reader, so voting never sees
//! them (training, O3): the Arabic decimal «٫» read as the thousands mark «٬» («٣٫١٠٧» →
//! «٣٬١٠٧»), a '.' read as '0' («٨.٤٣» → «٨٠٤٣»), a decimal point lost altogether. This
//! check looks at each cell's form against its column, and at totals and running balances
//! that miss by exactly one such shift. It only adds flags; a repair is offered, never applied.
//!
//! - `sep_group_for_decimal`: a group mark then exactly 3 digits in a column of 3-decimal amounts
//!   (IQD fils, KWD, BHD…), with no decimal mark of its own.
//! - `sep_decimal_for_group`: the reverse, in a column that groups and has no decimals.
//! - `sep_group_for_decimal_ask` / `sep_decimal_for_group_ask`: the same, worded as a question,
//!   when the column's evidence for it is only other Arabic-Indic hard pairs, whose marks the same
//!   font can swap alike (see [`hard_pair`]).
//! - `sep_dot_as_zero`: a '0' where the column's decimal mark would be, and the value with a
//!   point there fits the other amounts of the same row type better.
//! - `sep_missing_decimal`: no decimal mark, about ×10/×100/×1000 the same row type's median.
//! - `sep_total_*` / `sep_balance_*`: the printed total or the running balance is off by exactly
//!   what one cell's separator misread would make (×10, ×100, ×1000, a moved point, '.' read '0').
//! - `sep_hard_pair` (D-063, its own check [`hard_pair::SepHardPair`], id `sep_hard_pair`): an
//!   Arabic-Indic amount with one «٬» or «٫» before exactly 3 digits («١٬٢٣٤» or «١٫٢٣٤») reads
//!   both ways, and the readers can swap the two marks alike. When neither the column, the
//!   printed total nor the running balance settles the mark, it is a warning with the other
//!   reading as the suggestion.
//!
//! Glyph geometry (a '0' much narrower than the other digits) is not used: the document has no
//! per-character boxes (`Read` keeps the text, `Page::words` keeps word boxes only).

use check_common::fold;
use linkme::distributed_slice;
use model::walk::display_text;
use model::{CHECKS, Cell, CellRef, Check, Column, Document, Flag, Money, Reason, Role, RowKind, Shape, Table, table_diff};
use numparse::{CurrencyRules, DigitScript, Issue, SepUse, Sides, digit_value, parse_amount_in, separator_use};

pub struct Separators;

#[distributed_slice(CHECKS)]
static SEPARATORS: &dyn Check = &Separators;

static REASONS: &[Reason] = &[
    Reason {
        key: "sep_group_for_decimal",
        ar: "«{raw}» قُرئ {read} بفاصلة آلاف، لكن مبالغ هذا العمود بثلاث مراتب عشرية: الأرجح أنها فاصلة عشرية ({alt})",
        en: "“{raw}” was read as {read} with a thousands separator, but this column's amounts have 3 decimals: it is probably the decimal mark ({alt})",
    },
    Reason {
        key: "sep_decimal_for_group",
        ar: "«{raw}» قُرئ {read} بفاصلة عشرية، لكن مبالغ هذا العمود بلا كسور وبفواصل آلاف: الأرجح أنها فاصلة آلاف ({alt})",
        en: "“{raw}” was read as {read} with a decimal mark, but this column's amounts have no decimals and use thousands separators: it is probably a thousands separator ({alt})",
    },
    Reason {
        key: "sep_group_for_decimal_ask",
        ar: "«{raw}» قُرئ {read} بفاصلة آلاف، ومبالغ هذا العمود بثلاث مراتب عشرية، لكن فواصلها قد تكون قُرئت خطأً هي أيضًا: هل هي فاصلة عشرية ({alt})؟",
        en: "“{raw}” was read as {read} with a thousands separator, and this column's amounts have 3 decimals, but their marks may be misread too: is it the decimal mark ({alt})?",
    },
    Reason {
        key: "sep_decimal_for_group_ask",
        ar: "«{raw}» قُرئ {read} بفاصلة عشرية، ومبالغ هذا العمود بلا كسور وبفواصل آلاف، لكن فواصلها قد تكون قُرئت خطأً هي أيضًا: هل هي فاصلة آلاف ({alt})؟",
        en: "“{raw}” was read as {read} with a decimal mark, and this column's amounts have no decimals and use thousands separators, but their marks may be misread too: is it a thousands separator ({alt})?",
    },
    Reason {
        key: "sep_dot_as_zero",
        ar: "في «{raw}» صفر في موضع الفاصلة العشرية، وبقية العمود بكسور: هل هو نقطة؟ ({alt})",
        en: "“{raw}” has a 0 where the decimal mark would be, and the rest of the column has decimals: is it a point? ({alt})",
    },
    Reason {
        key: "sep_missing_decimal",
        ar: "«{raw}» بلا فاصلة عشرية، وهو نحو ×{factor} من مثيلاته في العمود (الوسيط {median}): هل سقطت الفاصلة؟",
        en: "“{raw}” has no decimal mark and is about ×{factor} the similar amounts in the column (median {median}): was the point lost?",
    },
    Reason {
        key: "sep_total_cell",
        ar: "الفرق عن المجموع المطبوع ({diff}) يساوي خطأ فاصلة في «{raw}»: الأرجح {alt}",
        en: "The difference from the printed total ({diff}) equals a separator misread in “{raw}”: probably {alt}",
    },
    Reason {
        key: "sep_total_candidate",
        ar: "واحدة من {n} خلايا قد يفسر خطأ فاصلة فيها الفرق عن المجموع ({diff}): «{raw}» ← {alt}",
        en: "One of {n} cells where a separator misread could explain the difference from the total ({diff}): “{raw}” → {alt}",
    },
    Reason {
        key: "sep_balance_cell",
        ar: "الرصيد يتّسق إذا كانت «{raw}» تساوي {alt}: الأرجح فاصلة قُرئت خطأ",
        en: "The balance adds up if “{raw}” is {alt}: probably a misread separator",
    },
    Reason {
        key: "sep_balance_candidate",
        ar: "واحدة من {n} خلايا قد يفسر خطأ فاصلة فيها انقطاع الرصيد: «{raw}» ← {alt}",
        en: "One of {n} cells where a separator misread could explain the balance break: “{raw}” → {alt}",
    },
];

const MONEY: [Role; 6] = [Role::Amount, Role::Debit, Role::Credit, Role::Balance, Role::UnitPrice, Role::Tax];
const GROUPS: [char; 4] = [',', '\u{066C}', '\u{2019}', '\''];
const MAX_SCALE: u8 = 6;

/// The printed form of one amount.
#[derive(Debug, Clone)]
struct Form {
    money: Money,
    script: DigitScript,
    /// Char indexes of the digits in the text.
    digits: Vec<usize>,
    group: Option<char>,
    dec: Option<char>,
    /// Digits after the last separator (0 when there is none).
    last_group: usize,
    seps: usize,
}

fn read(raw: &str, role: Role) -> Option<Form> {
    let a = parse_amount_in(raw, CurrencyRules { decimals: MAX_SCALE }, Sides::column(role, true)).ok()?;
    if a.issues.iter().any(|i| matches!(i, Issue::MixedScripts | Issue::BadGrouping | Issue::SignConflict)) {
        return None;
    }
    let chars: Vec<char> = raw.chars().collect();
    let digits: Vec<usize> = (0..chars.len()).filter(|i| digit_value(chars[*i]).is_some()).collect();
    let (first, last) = (*digits.first()?, *digits.last()?);
    let seps: Vec<(usize, char)> = (first..last).filter(|i| digit_value(chars[*i]).is_none()).map(|i| (i, chars[i])).collect();
    let last_group = seps.last().map_or(0, |(i, _)| digits.iter().filter(|d| **d > *i).count());
    let (group, dec) = if a.money.scale > 0 {
        (seps.iter().rev().skip(1).map(|s| s.1).next(), seps.last().map(|s| s.1))
    } else {
        (seps.first().map(|s| s.1).filter(|c| GROUPS.contains(c)), None)
    };
    Some(Form { money: a.money, script: a.script, digits, group, dec, last_group, seps: seps.len() })
}

fn as_f64(m: Money) -> f64 {
    m.minor.unsigned_abs() as f64 / 10f64.powi(i32::from(m.scale))
}

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    v[v.len() / 2]
}

fn dec_glyph_for(script: DigitScript) -> char {
    if script == DigitScript::Western { '.' } else { '\u{066B}' }
}

fn swap_char(raw: &str, idx: usize, c: char) -> String {
    raw.chars().enumerate().map(|(i, x)| if i == idx { c } else { x }).collect()
}

/// `alt` written back into the cell's text, only when it reads back as exactly `alt`.
fn checked(text: String, alt: Money, role: Role) -> Option<String> {
    let a = parse_amount_in(&text, CurrencyRules { decimals: MAX_SCALE }, Sides::column(role, true)).ok()?;
    (a.money.same_value(alt) && a.issues.iter().all(|i| matches!(i, Issue::AmbiguousSeparator))).then_some(text)
}

/// The text with the char at `idx` (a '0' or a group mark) turned into a decimal mark.
fn point_at(raw: &str, idx: usize, dec: char, role: Role) -> Option<(Money, String)> {
    let text = swap_char(raw, idx, dec);
    let a = parse_amount_in(&text, CurrencyRules { decimals: MAX_SCALE }, Sides::column(role, true)).ok()?;
    a.issues.iter().all(|i| matches!(i, Issue::AmbiguousSeparator)).then_some((a.money, text))
}

/// What the cell would be had one separator been misread: the point moved by 1–3 places either
/// way, or one '0' (not the first digit) being the decimal point. With the text to suggest.
fn alternatives(raw: &str, f: &Form, dec: char, role: Role) -> Vec<(Money, Option<String>)> {
    let mut out: Vec<(Money, Option<String>)> = Vec::new();
    let mut add = |m: Money, s: Option<String>| {
        if !m.same_value(f.money) && !out.iter().any(|(x, _)| x.same_value(m)) {
            out.push((m, s));
        }
    };
    if f.dec.is_none() {
        let chars: Vec<char> = raw.chars().collect();
        for &i in f.digits.iter().skip(1) {
            if digit_value(chars[i]).is_some_and(|d| d.0 == 0)
                && let Some((m, s)) = point_at(raw, i, dec, role)
            {
                add(m, Some(s));
            }
        }
    }
    for k in 1..=3u32 {
        if f.money.scale + k as u8 <= MAX_SCALE {
            let m = Money::new(f.money.minor, f.money.scale + k as u8);
            add(m, numparse::format_like_in(raw, m, role));
        }
        if let Some(minor) = f.money.minor.checked_mul(10i128.pow(k)) {
            let m = Money::new(minor, f.money.scale);
            add(m, numparse::format_like_in(raw, m, role));
        }
    }
    out
}

/// Details text with digits and punctuation dropped: rows of the same kind (fees, transfers).
fn row_type(t: &Table, row: &model::Row) -> String {
    let Some(col) = t.column(Role::Details) else { return String::new() };
    let Some(c) = row.cell(&col.key) else { return String::new() };
    fold(display_text(c)).split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

struct Entry<'a> {
    row: &'a model::Row,
    cell: &'a Cell,
    raw: &'a str,
    form: Form,
    kind: String,
}

fn flag(check_reason: &str, t: &Table, e: &Entry<'_>, col: &Column) -> Flag {
    Flag::new("separators", check_reason).at(&CellRef::new(&t.id, &e.row.id, &col.key)).crop(e.cell.crop_ref.as_ref()).arg("raw", e.raw)
}

fn suggest(f: Flag, read: Money, alt: Money, text: Option<String>) -> Flag {
    let f = f.impact(read.checked_sub(alt).map(|d| d.minor_string()).unwrap_or_default());
    match text {
        Some(s) => f.suggest(s).arg("suggestion_minor", alt.minor).arg("suggestion_scale", alt.scale),
        None => f,
    }
}

/// Peers of an entry for size comparisons: well-formed amounts of the same row type (at least 3),
/// else of the whole column (at least `whole_min`, and within ×`spread` of each other if given).
fn peers(es: &[Entry<'_>], me: usize, d: u8, whole_min: usize, spread: Option<f64>) -> Option<Vec<f64>> {
    let ok = |i: usize| i != me && es[i].form.money.scale == d && es[i].form.money.minor != 0;
    let kind = &es[me].kind;
    if !kind.is_empty() {
        let same: Vec<f64> = (0..es.len()).filter(|&i| ok(i) && es[i].kind == *kind).map(|i| as_f64(es[i].form.money)).collect();
        if same.len() >= 3 {
            return Some(same);
        }
    }
    let all: Vec<f64> = (0..es.len()).filter(|&i| ok(i)).map(|i| as_f64(es[i].form.money)).collect();
    if all.len() < whole_min {
        return None;
    }
    let (lo, hi) = all.iter().fold((f64::MAX, 0f64), |(l, h), v| (l.min(*v), h.max(*v)));
    match spread {
        Some(s) if hi > lo * s => None,
        _ => Some(all),
    }
}

/// The column's data cells that read as well-formed amounts.
fn entries<'a>(t: &'a Table, col: &Column) -> Vec<Entry<'a>> {
    t.rows
        .iter()
        .filter(|r| r.kind == RowKind::Data)
        .filter_map(|r| {
            let cell = r.cell(&col.key)?;
            let raw = display_text(cell).trim();
            if raw.is_empty() {
                return None;
            }
            Some(Entry { row: r, cell, raw, form: read(raw, col.role)?, kind: row_type(t, r) })
        })
        .collect()
}

fn column_forms(t: &Table, col: &Column, out: &mut Vec<Flag>) {
    let es = entries(t, col);
    if es.len() < 3 || es.iter().any(|e| separator_use(e.raw) == SepUse::European) {
        return; // a European column is the numbers check's question
    }
    let cur_decimals = col.cur.as_deref().map(|c| CurrencyRules::for_code(Some(c)).decimals);
    // Written in whole units: no minor unit (JPY), or one not used in practice (IQD has 3
    // fils digits by ISO 4217, but Iraqi amounts are whole dinars). Its '.' and ',' group.
    let whole = cur_decimals == Some(0) || CurrencyRules::whole_units_in_practice(col.cur.as_deref());
    let mut by_scale = std::collections::BTreeMap::<u8, usize>::new();
    for e in &es {
        *by_scale.entry(e.form.money.scale).or_insert(0) += 1;
    }
    let (d, n_d) = by_scale.iter().filter(|(s, _)| **s > 0).max_by_key(|(_, n)| **n).map_or((0, 0), |(s, n)| (*s, *n));
    let n_plain = by_scale.get(&0).copied().unwrap_or(0);
    // The column's decimal mark as printed, else the script's.
    let dec = {
        let mut seen = std::collections::BTreeMap::<char, usize>::new();
        for e in es.iter().filter(|e| e.form.money.scale > 0) {
            if let Some(c) = e.form.dec {
                *seen.entry(c).or_insert(0) += 1;
            }
        }
        seen.into_iter().max_by_key(|(_, n)| *n).map(|(c, _)| c)
    };
    let decimal_column = n_d >= 2 && n_d * 2 > es.len();
    // The currency alone makes a 3-decimal column only when its fils are in use (KWD, BHD);
    // IQD fils need the column's own evidence (most amounts printed with 3 decimals).
    // The numbers check reads the column the same way (`CurrencyRules::minor_in_use`).
    let scales: Vec<u8> = es.iter().map(|e| e.form.money.scale).collect();
    let three = CurrencyRules { decimals: 3 }.minor_in_use(&scales) || (cur_decimals == Some(3) && !whole && n_d >= 1 && d == 3);
    let grouped = es.iter().filter(|e| e.form.money.scale == 0 && e.form.group.is_some()).count();
    // "Probably" for an Arabic-Indic cell only when evidence that is not a hard pair itself says
    // that mark («٫» when `decimal`); else the flag asks.
    let sure = |i: usize, decimal: bool| es[i].form.script == DigitScript::Western || hard_pair::column_settles(&es, i, col) == Some(decimal);
    for (i, e) in es.iter().enumerate() {
        let f = &e.form;
        let dec_here = dec.unwrap_or_else(|| dec_glyph_for(f.script));
        // ٣٫١٠٧ read ٣٬١٠٧: the last group mark is the decimal one.
        if three && f.money.scale == 0 && f.group.is_some() && f.last_group == 3 {
            let chars: Vec<char> = e.raw.chars().collect();
            let idx = (0..chars.len()).rev().find(|j| GROUPS.contains(&chars[*j]) && *j < f.digits[f.digits.len() - 1]);
            if let Some(idx) = idx
                && let Some((alt, text)) = point_at(e.raw, idx, dec_here, col.role)
            {
                let key = if sure(i, true) { "sep_group_for_decimal" } else { "sep_group_for_decimal_ask" };
                out.push(suggest(flag(key, t, e, col).arg("read", f.money).arg("alt", &text), f.money, alt, Some(text)));
                continue;
            }
        }
        // ١٢٫٥٠٠ in a column of whole, grouped amounts: the mark groups.
        // The only cell with decimals at all.
        if n_d == 1 && n_plain * 4 >= es.len() * 3 && grouped >= 2 && f.money.scale == 3 && f.seps == 1 && !(whole && f.dec == Some('.')) {
            let g = es.iter().find_map(|x| x.form.group).unwrap_or(',');
            let chars: Vec<char> = e.raw.chars().collect();
            if let Some(idx) = (0..chars.len()).rev().find(|j| Some(chars[*j]) == f.dec) {
                let key = if sure(i, false) { "sep_decimal_for_group" } else { "sep_decimal_for_group_ask" };
                // Same digits, no fraction: ×1000.
                let alt = Money::new(f.money.minor, 0);
                let text = checked(swap_char(e.raw, idx, g), alt, col.role);
                out.push(suggest(flag(key, t, e, col).arg("read", f.money).arg("alt", numparse::show_like_in(e.raw, alt, col.role)), f.money, alt, text));
                continue;
            }
        }
        if !decimal_column || f.money.scale != 0 || f.money.minor == 0 {
            continue;
        }
        let v = as_f64(f.money);
        // ٨.٤٣ read ٨٠٤٣: a '0' sits where the point would be.
        let l = f.digits.len();
        if l > usize::from(d) + 1 {
            let idx = f.digits[l - usize::from(d) - 1];
            let zero = e.raw.chars().nth(idx).and_then(digit_value).is_some_and(|x| x.0 == 0);
            if zero
                && let Some((alt, text)) = point_at(e.raw, idx, dec_here, col.role)
                && alt.scale == d
                && let Some(mut p) = peers(&es, i, d, 3, None)
            {
                let med = median(&mut p);
                // The point version sits closer (by ratio) to the peers than the read one.
                if med * med < as_f64(alt) * v {
                    out.push(suggest(flag("sep_dot_as_zero", t, e, col).arg("alt", &text), f.money, alt, Some(text)));
                    continue;
                }
            }
        }
        // 8.43 read 843: no point and about ×10^k the same row type.
        let Some(mut p) = peers(&es, i, d, 4, Some(10.0)) else { continue };
        let hi = p.iter().copied().fold(0f64, f64::max);
        let lo = p.iter().copied().fold(f64::MAX, f64::min);
        let med = median(&mut p);
        let ratio = v / med;
        if ratio < 7.0 || v <= 2.0 * hi {
            continue;
        }
        let factor = 10f64.powi(ratio.log10().round().clamp(1.0, 3.0) as i32) as u32;
        let alt = Money::new(f.money.minor, d);
        let text = if f.group.is_none() && f.seps == 0 && l > usize::from(d) && (lo / 2.0..=hi * 2.0).contains(&as_f64(alt)) {
            let s: String = e.raw.chars().enumerate().flat_map(|(j, c)| if j == f.digits[l - usize::from(d)] { vec![dec_here, c] } else { vec![c] }).collect();
            checked(s, alt, col.role)
        } else {
            None
        };
        let fl = flag("sep_missing_decimal", t, e, col)
            .arg("factor", factor)
            .arg("median", numparse::show_like_in(e.raw, Money::new((med * 10f64.powi(i32::from(d))).round() as i128, d), col.role));
        out.push(match text {
            Some(s) => suggest(fl, f.money, alt, Some(s)),
            None => fl,
        });
    }
}

/// A cell whose separator misread would explain a gap: (cell, read, alternative, text).
struct Cand {
    r: CellRef,
    crop: Option<model::CropRef>,
    raw: String,
    read: Money,
    alt: Money,
    text: Option<String>,
    role: Role,
}

/// The column's decimal mark for building alternatives.
fn column_dec(t: &Table, col: &Column) -> Option<char> {
    t.rows.iter().filter_map(|r| r.cell(&col.key)).find_map(|c| read(display_text(c).trim(), col.role).and_then(|f| f.dec))
}

/// Values the readers already offered for this cell (the totals/balance checks suggest those).
fn read_alts(c: &Cell, role: Role) -> Vec<Money> {
    c.reads
        .iter()
        .flat_map(|r| std::iter::once(&r.raw).chain(r.alts.iter()))
        .filter_map(|s| parse_amount_in(s, CurrencyRules { decimals: MAX_SCALE }, Sides::column(role, true)).ok())
        .map(|a| a.money)
        .collect()
}

fn cell_alts(t: &Table, row: &model::Row, col: &Column) -> Vec<Cand> {
    let Some(c) = row.cell(&col.key) else { return vec![] };
    let raw = display_text(c).trim();
    let Some(f) = read(raw, col.role) else { return vec![] };
    let Some(cur) = c.effective().and_then(|v| v.money()) else { return vec![] };
    if !cur.same_value(f.money) {
        return vec![];
    }
    let dec = column_dec(t, col).unwrap_or_else(|| dec_glyph_for(f.script));
    let offered = read_alts(c, col.role);
    alternatives(raw, &f, dec, col.role)
        .into_iter()
        .filter(|(m, _)| !offered.iter().any(|o| o.same_value(*m)))
        .map(|(alt, text)| Cand {
            r: CellRef::new(&t.id, &row.id, &col.key),
            crop: c.crop_ref.clone(),
            raw: raw.to_string(),
            read: f.money,
            alt,
            text,
            role: col.role,
        })
        .collect()
}

fn emit(out: &mut Vec<Flag>, cands: Vec<Cand>, one: &str, many: &str, diff: Option<Money>) {
    let n = cands.len();
    for c in cands {
        let mut f = Flag::new("separators", if n == 1 { one } else { many })
            .at(&c.r)
            .crop(c.crop.as_ref())
            .arg("raw", &c.raw)
            .arg("alt", c.text.clone().unwrap_or_else(|| numparse::show_like_in(&c.raw, c.alt, c.role)))
            .arg("n", n);
        if let Some(d) = diff {
            f = f.arg("diff", d);
        }
        out.push(suggest(f, c.read, c.alt, c.text));
    }
}

fn totals(t: &Table, out: &mut Vec<Flag>) {
    let Some(p) = &t.printed_total else { return };
    let Some(diff) = table_diff(t) else { return };
    if diff.is_zero() {
        return;
    }
    let role = p.col.as_deref().and_then(|k| t.columns.iter().find(|c| c.key == k)).map_or(Role::Amount, |c| c.role);
    let Some(col) = t.column(role) else { return };
    let mut cands = Vec::new();
    for r in t.rows.iter().filter(|r| r.kind == RowKind::Data) {
        cands.extend(cell_alts(t, r, col).into_iter().filter(|c| c.read.checked_sub(c.alt).is_ok_and(|d| d.same_value(diff))));
    }
    emit(out, cands, "sep_total_cell", "sep_total_candidate", Some(diff));
}

/// Signed movement of one row: credit − debit, or the single amount. `None` if a cell is unreadable.
fn delta(t: &Table, row: &model::Row, swap: Option<(&str, Money)>) -> Option<Money> {
    let get = |role: Role| -> Option<Option<Money>> {
        let Some(col) = t.column(role) else { return Some(None) };
        if let Some((k, m)) = swap
            && k == col.key
        {
            return Some(Some(m));
        }
        match row.cell(&col.key) {
            None => Some(None),
            Some(c) if display_text(c).trim().is_empty() => Some(None),
            Some(c) => c.effective().and_then(|v| v.money()).map(Some),
        }
    };
    if t.column(Role::Debit).is_some() || t.column(Role::Credit).is_some() {
        let d = get(Role::Debit)?.unwrap_or_default();
        let c = get(Role::Credit)?.unwrap_or_default();
        c.checked_sub(d).ok()
    } else {
        get(Role::Amount)?
    }
}

/// The balance in effect on a row.
fn balance_of(bcol: &Column, r: &model::Row) -> Option<Money> {
    r.cell(&bcol.key).and_then(|c| c.effective()).and_then(|v| v.money())
}

fn opening_balance(t: &Table) -> Option<Money> {
    t.opening_balance.as_ref().and_then(|p| Money::from_parts(p.minor.as_deref()?, p.scale).ok())
}

/// Whether a row's movement is subtracted from the balance (`Some(true)`) or added, by the rows
/// (in this order) that add up one way only. Both ways is the balance check's question: `None`.
fn direction(t: &Table, bcol: &Column, rows: &[&model::Row], opening: Option<Money>) -> Option<bool> {
    let (mut plus, mut minus) = (0, 0);
    for i in 0..rows.len() {
        let prev = if i == 0 { opening } else { balance_of(bcol, rows[i - 1]) };
        let (Some(p), Some(d), Some(b)) = (prev, delta(t, rows[i], None), balance_of(bcol, rows[i])) else { continue };
        if d.is_zero() {
            continue;
        }
        if p.checked_add(d).is_ok_and(|x| x.same_value(b)) {
            plus += 1;
        } else if p.checked_sub(d).is_ok_and(|x| x.same_value(b)) {
            minus += 1;
        }
    }
    (plus == 0 || minus == 0).then_some(minus > 0)
}

fn balance(t: &Table, out: &mut Vec<Flag>) {
    let Some(bcol) = t.column(Role::Balance) else { return };
    let rows: Vec<&model::Row> = t.rows.iter().filter(|r| r.kind == RowKind::Data).collect();
    let bal = |r: &model::Row| balance_of(bcol, r);
    let opening = opening_balance(t);
    let Some(sub) = direction(t, bcol, &rows, opening) else { return };
    let step = |p: Money, d: Money| if sub { p.checked_sub(d).ok() } else { p.checked_add(d).ok() };
    let movers: Vec<&Column> = t.columns.iter().filter(|c| matches!(c.role, Role::Debit | Role::Credit | Role::Amount)).collect();
    let mut prev = opening;
    for i in 0..rows.len() {
        let got = bal(rows[i]);
        let (Some(p), Some(d), Some(b)) = (prev, delta(t, rows[i], None), got) else {
            prev = got;
            continue;
        };
        if step(p, d).is_some_and(|x| x.same_value(b)) {
            prev = got;
            continue;
        }
        let next = rows.get(i + 1);
        let next_ok =
            |x: Money| next.is_none_or(|n| matches!((delta(t, n, None), bal(n)), (Some(nd), Some(nb)) if step(x, nd).is_some_and(|y| y.same_value(nb))));
        let mut cands = Vec::new();
        if next.is_none() || !next_ok(b) {
            cands.extend(cell_alts(t, rows[i], bcol).into_iter().filter(|c| step(p, d).is_some_and(|x| x.same_value(c.alt)) && next_ok(c.alt)));
        }
        if next_ok(b) {
            for col in &movers {
                cands.extend(
                    cell_alts(t, rows[i], col)
                        .into_iter()
                        .filter(|c| delta(t, rows[i], Some((&col.key, c.alt))).and_then(|nd| step(p, nd)).is_some_and(|x| x.same_value(b))),
                );
            }
        }
        prev = match cands.as_slice() {
            [c] if c.r.col == bcol.key => Some(c.alt),
            _ => got,
        };
        emit(out, cands, "sep_balance_cell", "sep_balance_candidate", None);
    }
}

impl Check for Separators {
    fn id(&self) -> &'static str {
        "separators"
    }
    fn reasons(&self) -> &'static [Reason] {
        REASONS
    }
    fn run(&self, doc: &Document) -> Vec<Flag> {
        let mut out = Vec::new();
        for t in &doc.tables {
            table_flags(t, &mut out);
        }
        out
    }
}

/// This check's flags on one table.
fn table_flags(t: &Table, out: &mut Vec<Flag>) {
    for col in t.columns.iter().filter(|c| MONEY.contains(&c.role)) {
        column_forms(t, col, out);
    }
    match t.shape {
        Shape::TotalsOnly => totals(t, out),
        Shape::Balance => balance(t, out),
        Shape::NoTotal => {}
    }
}

pub mod hard_pair;

#[cfg(test)]
mod tests;
