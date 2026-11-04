//! The ONLY file allowed to call `write_formula*` (CI greps for this). Formulas use
//! cell references we generate; no user or document text ever reaches a formula.

use rust_xlsxwriter::{Format, Formula, Worksheet, XlsxError};

/// `=SUM(<col><first>:<col><last>)` (1-based Excel rows) with a cached result.
pub fn sum(ws: &mut Worksheet, row: u32, col: u16, first: u32, last: u32, result: &str, fmt: &Format) -> Result<(), XlsxError> {
    let l = model::walk::col_letter(usize::from(col));
    let f = Formula::new(format!("=SUM({l}{first}:{l}{last})")).set_result(result);
    ws.write_formula_with_format(row, col, f, fmt)?;
    Ok(())
}
