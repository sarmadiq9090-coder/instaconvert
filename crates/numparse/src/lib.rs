//! Strict parsers. They never guess: anything unusual is reported as an
//! [`Issue`] (the value is still returned so the user sees it) or as an error
//! (the cell stays raw text and is red-flagged).

mod amount;
mod cldr;
mod cldr_symbols;
mod date;
mod format;
mod normalize;
mod script;
mod side;

pub use amount::{Amount, AmountError, CurrencyRules, Issue, SepUse, parse_amount, parse_amount_in, parse_int, separator_use};
pub use cldr::{Charset, Symbols, System, locales_for, number_charset, symbols};
pub use date::{DateError, DateIssue, ParsedDate, parse_date};
pub use format::{format_like, format_like_in, show_like, show_like_in};
pub use normalize::{MAX_INTEGER_DIGITS, NormError, Normalized, normalize_number};
pub use script::{DigitScript, digit_value, has_bidi_marks, is_bidi_mark, script_of};
pub use side::{ColumnMarks, MarkFamily, Side, SideMark, Sides, side_mark};
