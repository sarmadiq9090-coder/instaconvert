//! The conversion pipeline. Runs inside the sandboxed `--worker` process.
//!
//! page → (deskew) → ruled grid → header roles → readers per cell → rows →
//! tables merged across pages → typed values (strict parsers) → checks → summary.
//! Nothing here "corrects" a value: values come from readers, checks add flags.

mod assemble;
mod blocks;
pub mod harvest;
mod ink;
mod read;
mod roles;
mod text;
mod validate;

pub use assemble::{FinishedPage, Options, PageData, PageFailure, PageRow, Stream, TAU_TEXT, convert, convert_with, ink_stats};
pub use ink::InkStats;
pub use roles::{Keywords, role_from_header};
pub use text::cell_text;
pub use validate::{parse_value, revalidate};
