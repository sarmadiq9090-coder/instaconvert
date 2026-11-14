//! `sep_hard_pair` (brain decision D-063): a flag and a suggestion, never a repair. Its own
//! check, id `sep_hard_pair` ([`SepHardPair`], in `checks/separators`), so that it runs on a
//! one-cell document (the INDIC_APP_V5 adoption harness) and is told apart from `separators`.
//!
//! «١٬٢٣٤» (1234) and «١٫٢٣٤» (1.234) differ by one small mark, and both Arabic-Indic readers
//! can see the same wrong one: they then agree, and the `agreement` check is silent. The same
//! holds for the last mark of any amount: «١٬٢٣٤٫٥٠٠» (1234.5) read «١٬٢٣٤٬٥٠٠» (1234500).
//! Such a cell is a hard pair ([`tail_swap`]): Arabic-Indic digits, the last separator «٬» or
//! «٫» with exactly 3 digits after it, and the text with that one mark swapped is a well-formed
//! amount of another value. The single-separator «N٬NNN» / «N٫NNN» is its simplest case. With
//! the swap «١٢٣٤٬٥٦٧» (4 digits before a group mark) or «٠٬٥٠٠» (a group mark after a lone
//! leading «٠»), the grouping is malformed, so «١٢٣٤٫٥٦٧» and «٠٫٥٠٠» read one way only. The
//! swap is tried on the digits the value is made of (leading «٠» that the value ignores dropped:
//! «٠٥٥٨٫٥٤٩» is a hard pair, swap «٥٥٨٬٥٤٩»), on the cell's text and on each read of the same
//! value. A cell any of whose reads is a hard pair is never evidence or an anchor.
//!
//! The swap is driven by the font, so the hard pairs of one document are wrong together, not
//! one by one: no hard pair is ever evidence for another. A hard pair is settled, and stays
//! quiet, only when an independent source agrees with the mark as read and none says the other:
//! - the column, read as `column_forms` reads it but over the cell and the column's amounts
//!   that are not hard pairs (amounts with 1–2 decimals, unseparated integers, and amounts
//!   whose last-mark swap is malformed): mostly 3 decimals (a fils column) say «٫»; mostly 1–2
//!   decimals, or mostly whole amounts (at least two unseparated integers besides the cell), say
//!   «٬». The cell's own form counts in the majority but never settles alone. Failing those, a
//!   currency of 0–2 minor digits (USD, JPY; not for a unit price) says «٬»: 3 decimals are not
//!   its money. That rule is dormant while the pipeline sets `Column.cur` to `None`, and it may
//!   only ever use a currency read from the document itself;
//! - the printed total adds up with the cell as read and not with the other reading, or the
//!   reverse, and the printed total is not a hard pair itself;
//! - the running balance steps through the cell as read and not with the other reading, or the
//!   reverse, and the balances it steps between (or the opening balance) are not hard pairs.
//!
//! A cell that the `separators` check flags (`column_forms`, `totals`, `balance`, computed here
//! by the same code) is not flagged twice. A cell whose value comes from a text layer
//! (`reads[0]` is `text-layer`) is skipped: a text layer cannot swap two code points. Ink with
//! no text in the layer (`text-layer-ink`) is read by OCR and is not skipped.
//!
//! Every unsettled hard pair is flagged, whatever the readers say: a pair both readers swap
//! alike, confidently, has no reader evidence at all, and a flag is always safe. What the readers
//! say is recorded in the flag's `evidence` arg, for calibration only: `ctc_alt` when IndicA's own
//! CTC alternatives (`Read::alts`, `K_ALTS` = 4) carry the other mark, `other_reader` when another
//! reader's text or alternatives do, `low_conf` when IndicA's confidence is below
//! [`SEP_CONF_MIN`], else `none`.
//!
//! The separator's own probability is not carried to the checks: `Read::p_min` is the minimum
//! over all of a read's characters (also lowered by a likely dropped character), so it is never
//! above the separator's own, and `p_min < SEP_CONF_MIN` holds whenever the separator's does
//! (and sometimes when it does not: more evidence, never less). Using it needs no change to the
//! cell-read data or to `instaconvert/doc@1`.
//!
//! Not covered: Extended Arabic-Indic digits (۰–۹, Persian and Kurdish), and a swap of any mark
//! but the last one.
//!
//! Inputs read, per table: each money `Column`'s `key`, `role` (Amount, Debit, Credit, Balance,
//! UnitPrice, Tax) and `cur`; the cell of each data row (`RowKind::Data`) in it: `raw`, `fix` (a
//! cell the user decided is skipped), `value` (when present it must be the value of `raw`;
//! `None` does not hide the flag), `crop_ref` (copied to the flag) and `reads` (`reader`, `raw`,
//! `p_min`, `alts`; IndicA by the reader prefix `indic-crnn`, a text-layer value by
//! `reads[0].reader == "text-layer"`); the table's `shape`, `printed_total` and
//! `opening_balance`; the Details column (row types, for `column_forms`). In a one-cell document
//! `Column.role`, `Column.cur`, the cell's `raw` and the `raw` of its reads decide whether it
//! fires (a text-layer value aside); `reads` also decide `evidence`.

use linkme::distributed_slice;
use model::walk::display_text;
use model::{CHECKS, Cell, CellRef, Check, Column, Document, Flag, Money, Reason, Role, Row, RowKind, Shape, Table, newest_first, printed_total_diff};
use numparse::{CurrencyRules, DigitScript, Sides, digit_value, parse_amount_in};

use crate::{Entry, Form, MAX_SCALE, MONEY, balance_of, delta, direction, entries, opening_balance, read as read_form, suggest, swap_char, table_flags};

pub struct SepHardPair;

#[distributed_slice(CHECKS)]
static SEP_HARD_PAIR: &dyn Check = &SepHardPair;

/// The check id, also the flags' `check` and their reason key.
pub const ID: &str = "sep_hard_pair";

static REASONS: &[Reason] = &[Reason {
    key: "sep_hard_pair",
    ar: "في «{raw}» بعد آخر فاصلة ثلاث مراتب، فقد تكون فاصلة آلاف أو فاصلة عشرية، ولا يحسم العمود ولا المجموع ولا الرصيد أيّهما: قُرئ {read}، والقراءة الأخرى {alt}",
    en: "In “{raw}” the last separator is followed by 3 digits, so it may be a thousands separator or a decimal mark, and neither the column, the total nor the balance settles which: read as {read}, the other reading is {alt}",
}];

impl Check for SepHardPair {
    fn id(&self) -> &'static str {
        ID
    }
    fn reasons(&self) -> &'static [Reason] {
        REASONS
    }
    fn run(&self, doc: &Document) -> Vec<Flag> {
        let mut out = Vec::new();
        for t in &doc.tables {
            // What `separators` flags on this table: those cells have a flag already.
            let mut theirs = Vec::new();
            table_flags(t, &mut theirs);
            table(t, &theirs, &mut out);
        }
        out
    }
}

/// IndicA's separator confidence below which a hard pair has reader evidence (`low_conf`).
///
/// TODO(INDIC_APP_V5): set this on a selection set under INDIC_APP_V5, never on a sealed set
/// (gateB, gateB_num, gateB_vocab, calibB). It starts conservative (high), so that more cells
/// count as unsure rather than fewer. It only labels the evidence today: the flag does not
/// depend on it.
pub const SEP_CONF_MIN: f32 = 0.99;

/// IndicA (`engine_indic_digits::CRNN_TAG`, "indic-crnn@v1"), by prefix.
const INDIC_A: &str = "indic-crnn";

const GROUP: char = '\u{066C}';
const DECIMAL: char = '\u{066B}';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mark {
    Group,
    Decimal,
}

impl Mark {
    fn other(self) -> Self {
        match self {
            Mark::Group => Mark::Decimal,
            Mark::Decimal => Mark::Group,
        }
    }
}

/// A hard pair: the last mark as read, the other reading's value and its text.
pub(crate) struct Pair {
    mark: Mark,
    alt: Money,
    text: String,
}

/// The swap of a hard pair: Arabic-Indic digits, the last separator «٬» or «٫» with exactly 3
/// digits after it, and the text with that one mark swapped reads (as [`read_form`] reads, so
/// with no bad grouping) as another value. «٠٬٥٠٠» (a group mark after a lone leading «٠») is
/// malformed grouping, so «٠٫٥٠٠» has no swap.
///
/// The swap is tried on the digits the value is made of: leading «٠» that the value ignores are
/// dropped first («٠٥٥٨٫٥٤٩» is 558.549, whose swap is «٥٥٨٬٥٤٩»; with the zero kept it would be
/// bad grouping, and the cell would pass for one that reads one way only: app5-0001033). The
/// suggestion is that text.
pub(crate) fn tail_swap(raw: &str, role: Role) -> Option<Pair> {
    let text = without_leading_zeros(raw.trim());
    let f = read_form(&text, role)?;
    if f.script != DigitScript::ArabicIndic || f.seps == 0 || f.last_group != 3 {
        return None;
    }
    let chars: Vec<char> = text.chars().collect();
    let idx = (f.digits[0]..*f.digits.last()?).rev().find(|i| digit_value(chars[*i]).is_none())?;
    let (mark, other) = match chars[idx] {
        GROUP => (Mark::Group, DECIMAL),
        DECIMAL => (Mark::Decimal, GROUP),
        _ => return None,
    };
    let swapped = swap_char(&text, idx, other);
    if lone_zero_group(&swapped) {
        return None;
    }
    let g = read_form(&swapped, role)?;
    (!g.money.same_value(f.money)).then_some(Pair { mark, alt: g.money, text: swapped })
}

/// The text without the leading «٠» (or '0') that its value ignores: those followed by another
/// digit. «٠٫٥٠٠» keeps its zero.
fn without_leading_zeros(raw: &str) -> String {
    let mut cs: Vec<char> = raw.chars().collect();
    if let Some(i) = cs.iter().position(|c| digit_value(*c).is_some()) {
        while digit_value(cs[i]).is_some_and(|d| d.0 == 0) && cs.get(i + 1).is_some_and(|c| digit_value(*c).is_some()) {
            cs.remove(i);
        }
    }
    cs.into_iter().collect()
}

/// «٠٬…»: a group mark right after a lone leading «٠».
fn lone_zero_group(text: &str) -> bool {
    let cs: Vec<char> = text.chars().collect();
    cs.iter().position(|c| digit_value(*c).is_some()).is_some_and(|i| digit_value(cs[i]).is_some_and(|d| d.0 == 0) && cs.get(i + 1) == Some(&GROUP))
}

/// The hard pair of a cell: its text (the value's source), else any read of the same value (a
/// reader can see «٠٥٥٨٫٥٤٩» where the other sees «٥٥٨٫٥٤٩»).
fn cell_pair(c: &Cell, raw: &str, value: Money, role: Role) -> Option<Pair> {
    tail_swap(raw, role)
        .or_else(|| c.reads.iter().filter(|r| read_form(r.raw.trim(), role).is_some_and(|f| f.money.same_value(value))).find_map(|r| tail_swap(&r.raw, role)))
}

fn pair(e: &Entry<'_>, role: Role) -> Option<Pair> {
    cell_pair(e.cell, e.raw, e.form.money, role)
}

/// Whether a printed amount is a hard pair (and so no anchor for another).
fn pair_shaped(raw: &str, role: Role) -> bool {
    tail_swap(raw, role).is_some()
}

/// Whether a cell is a hard pair, by its text or by any of its reads (and so no anchor or
/// evidence for another, whatever value the reads give).
fn cell_shaped(c: &Cell, role: Role) -> bool {
    pair_shaped(display_text(c), role) || c.reads.iter().any(|r| pair_shaped(&r.raw, role))
}

/// What the independent evidence of the column says of the mark of cell `me` (see
/// [`column_says`]): `Some(true)` for «٫», `Some(false)` for «٬». For `column_forms` wording.
pub(crate) fn column_settles(es: &[Entry<'_>], me: usize, col: &Column) -> Option<bool> {
    column_says(es, me, col).map(|m| m == Mark::Decimal)
}

/// What the column says of the mark, read as `column_forms` reads a column but only over the
/// cell and the amounts that are not hard pairs ([`tail_swap`]) (the cell's own form counts in the majority but
/// never settles alone: at least one independent amount must agree), then what its currency says.
fn column_says(all: &[Entry<'_>], me: usize, col: &Column) -> Option<Mark> {
    // The cell itself first, then the independent amounts.
    let es: Vec<&Entry<'_>> =
        std::iter::once(&all[me]).chain(all.iter().enumerate().filter(|(j, e)| *j != me && !cell_shaped(e.cell, col.role)).map(|(_, e)| e)).collect();
    let cur_decimals = col.cur.as_deref().map(|c| CurrencyRules::for_code(Some(c)).decimals);
    let whole = cur_decimals == Some(0) || CurrencyRules::whole_units_in_practice(col.cur.as_deref());
    let scales: Vec<u8> = es.iter().map(|e| e.form.money.scale).collect();
    let n = scales.len();
    let others = |p: &dyn Fn(&Form) -> bool| es[1..].iter().filter(|e| p(&e.form)).count();
    let mut by_scale = std::collections::BTreeMap::<u8, usize>::new();
    for s in &scales {
        *by_scale.entry(*s).or_insert(0) += 1;
    }
    let (d, n_d) = by_scale.iter().filter(|(s, _)| **s > 0).max_by_key(|(_, n)| **n).map_or((0, 0), |(s, n)| (*s, *n));
    // A fils column, as `column_forms` reads one.
    let fils = CurrencyRules { decimals: 3 }.minor_in_use(&scales) || (cur_decimals == Some(3) && !whole && d == 3);
    if fils && others(&|f| f.money.scale == 3) >= 1 {
        return Some(Mark::Decimal);
    }
    // Mostly 1–2 decimals: 3 cannot be the fraction (the cell has 0 or 3, so these are others).
    if (1..=2).contains(&d) && n_d >= 2 && n_d * 2 > n {
        return Some(Mark::Group);
    }
    // Mostly whole amounts: independent ones are unseparated integers (a swap cannot make one)
    // or grouped amounts whose last-mark swap is malformed. At least two besides the cell.
    // An unseparated integer votes only with at most 3 digits: a 3-decimal amount whose mark
    // was dropped («٣٫١٠٧» read «٣١٠٧») always has at least 4, and is the same misread (B3).
    let n_plain = by_scale.get(&0).copied().unwrap_or(0);
    let whole_voter = |f: &Form| f.money.scale == 0 && (f.seps > 0 || f.digits.len() <= 3);
    if others(&whole_voter) >= 2 && n_plain * 2 > n {
        return Some(Mark::Group);
    }
    // A unit price may have more decimals than its currency's money. Dormant while the pipeline
    // sets `cur` to `None`; only a currency read from the document itself may feed it.
    if col.role != Role::UnitPrice && matches!(cur_decimals, Some(0..=2)) {
        return Some(Mark::Group);
    }
    None
}

/// The mark that one of two readings fits and the other does not.
fn verdict(p: &Pair, fits_read: bool, fits_alt: bool) -> Option<Mark> {
    match (fits_read, fits_alt) {
        (true, false) => Some(p.mark),
        (false, true) => Some(p.mark.other()),
        _ => None,
    }
}

/// A running balance in time order, with its direction.
struct Ledger<'a> {
    rows: Vec<&'a Row>,
    bcol: &'a Column,
    opening: Option<Money>,
    /// The opening balance is printed and not a hard pair.
    opening_solid: bool,
    sub: bool,
}

impl<'a> Ledger<'a> {
    fn of(t: &'a Table) -> Option<Self> {
        if t.shape != Shape::Balance {
            return None;
        }
        let bcol = t.column(Role::Balance)?;
        let mut rows: Vec<&Row> = t.rows.iter().filter(|r| r.kind == RowKind::Data).collect();
        if newest_first(t) {
            rows.reverse();
        }
        let opening = opening_balance(t);
        let opening_solid = t.opening_balance.as_ref().is_some_and(|p| !pair_shaped(&p.raw, Role::Balance));
        let sub = direction(t, bcol, &rows, opening)?;
        Some(Self { rows, bcol, opening, opening_solid, sub })
    }

    fn step(&self, p: Money, d: Money) -> Option<Money> {
        if self.sub { p.checked_sub(d).ok() } else { p.checked_add(d).ok() }
    }

    /// The balance on row `j` is printed and not a hard pair (`None`: the opening balance).
    fn solid(&self, j: Option<usize>) -> bool {
        match j {
            None => self.opening_solid,
            Some(j) => self.rows.get(j).and_then(|r| r.cell(&self.bcol.key)).is_some_and(|x| !cell_shaped(x, Role::Balance)),
        }
    }

    /// Whether the balance steps through row `i` with `v` in column `col`, on anchors that are
    /// not hard pairs themselves.
    fn fits(&self, t: &Table, i: usize, col: &Column, v: Money) -> bool {
        let bal = |j: usize| balance_of(self.bcol, self.rows[j]);
        let prev = if i == 0 { self.opening } else { bal(i - 1) };
        let before = self.solid(i.checked_sub(1));
        if col.key == self.bcol.key {
            let here = before && prev.zip(delta(t, self.rows[i], None)).and_then(|(p, d)| self.step(p, d)).is_some_and(|x| x.same_value(v));
            let next = self.rows.get(i + 1).filter(|_| self.solid(Some(i + 1))).and_then(|n| Some((delta(t, n, None)?, bal(i + 1)?)));
            here || next.is_some_and(|(d, b)| self.step(v, d).is_some_and(|x| x.same_value(b)))
        } else {
            let d = delta(t, self.rows[i], Some((&col.key, v)));
            before && self.solid(Some(i)) && matches!((prev, d, bal(i)), (Some(p), Some(d), Some(b)) if self.step(p, d).is_some_and(|x| x.same_value(b)))
        }
    }
}

/// A cell whose value comes from a text layer (its first read). Ink with no text in the layer
/// (`text-layer-ink`) is read by OCR.
fn from_text_layer(c: &Cell) -> bool {
    c.reads.first().is_some_and(|r| r.reader == "text-layer")
}

/// What the readers say of the other reading (the `evidence` arg).
fn evidence(c: &Cell, alt: Money, role: Role) -> &'static str {
    let is_alt = |s: &String| parse_amount_in(s, CurrencyRules { decimals: MAX_SCALE }, Sides::column(role, true)).is_ok_and(|a| a.money.same_value(alt));
    let a = c.reads.iter().find(|r| r.reader.starts_with(INDIC_A));
    if a.is_some_and(|r| r.alts.iter().any(is_alt)) {
        "ctc_alt"
    } else if c.reads.iter().filter(|r| !r.reader.starts_with(INDIC_A)).any(|r| is_alt(&r.raw) || r.alts.iter().any(is_alt)) {
        "other_reader"
    } else if a.is_some_and(|r| r.p_min < SEP_CONF_MIN) {
        "low_conf"
    } else {
        "none"
    }
}

/// `sep_hard_pair` on every unsettled hard pair of the table that `theirs` does not flag.
fn table(t: &Table, theirs: &[Flag], out: &mut Vec<Flag>) {
    let ledger = Ledger::of(t);
    // The printed total, unless it is a hard pair itself.
    let total_key = (t.shape == Shape::TotalsOnly)
        .then_some(t.printed_total.as_ref())
        .flatten()
        .filter(|p| !pair_shaped(&p.raw, Role::Amount))
        .map(|p| p.col.as_deref().and_then(|k| t.columns.iter().find(|c| c.key == k)).map_or(Role::Amount, |c| c.role))
        .and_then(|role| t.column(role))
        .map(|c| c.key.clone());
    let diff = total_key.as_ref().and_then(|_| printed_total_diff(t));
    for col in t.columns.iter().filter(|c| MONEY.contains(&c.role)) {
        let es = entries(t, col);
        for (i, e) in es.iter().enumerate() {
            let Some(p) = pair(e, col.role) else { continue };
            let read = e.form.money;
            // No decision yet, and a value (if any) that is the text's.
            let as_read = e.cell.fix.is_none() && e.cell.value.as_ref().is_none_or(|v| v.money().is_some_and(|m| m.same_value(read)));
            if !as_read || from_text_layer(e.cell) {
                continue;
            }
            let cref = CellRef::new(&t.id, &e.row.id, &col.key);
            let name = cref.to_string();
            if theirs.iter().any(|f| f.cell.as_deref() == Some(name.as_str())) {
                continue;
            }
            let total = diff.filter(|_| total_key.as_deref() == Some(col.key.as_str())).and_then(|d| {
                let fits = |v: Money| read.checked_sub(v).ok().and_then(|x| d.checked_sub(x).ok()).is_some_and(|x| x.is_zero());
                verdict(&p, fits(read), fits(p.alt))
            });
            let balance = ledger.as_ref().and_then(|l| {
                let i = l.rows.iter().position(|r| r.id == e.row.id)?;
                verdict(&p, l.fits(t, i, col, read), l.fits(t, i, col, p.alt))
            });
            let says = [column_says(&es, i, col), total, balance];
            if says.contains(&Some(p.mark)) && !says.contains(&Some(p.mark.other())) {
                continue;
            }
            let fl = Flag::new(ID, "sep_hard_pair")
                .at(&cref)
                .crop(e.cell.crop_ref.as_ref())
                .arg("raw", e.raw)
                .arg("read", read)
                .arg("alt", &p.text)
                .arg("evidence", evidence(e.cell, p.alt, col.role))
                .warn();
            out.push(suggest(fl, read, p.alt, Some(p.text)));
        }
    }
}
