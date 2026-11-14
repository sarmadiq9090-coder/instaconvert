//! Excel: one RTL sheet per table with typed cells, a SUM row next to the printed
//! total, and a Review sheet (cell, original, value used, reason, status, crop).
//! Formula-injection guard: data cells are only ever strings, numbers or dates.

mod formulas;

use std::io::Write;

use linkme::distributed_slice;
use model::walk::{col_letter, display_text, header, t};
use model::{Calendar, Cell, Dir, Document, EXPORTERS, ExportOpts, Exporter, Lang, REASONS, Reason, RowKind, Value, reason_text};
use rust_xlsxwriter::{Color, ExcelDateTime, Format, FormatAlign, Image, Note, Workbook, Worksheet, XlsxError};

pub struct Xlsx;

#[distributed_slice(EXPORTERS)]
static XLSX: &dyn Exporter = &Xlsx;

/// Excel keeps 15 significant digits of a number and silently turns the rest into zeros, so
/// an amount with more digits than that (counting its decimals) is written as text, with a
/// note saying why. Its sum is then written as text too, never as a SUM that would skip it.
const MAX_EXACT: i128 = 1_000_000_000_000_000;

static XLSX_REASONS: &[Reason] = &[Reason {
    key: "xlsx_long_number",
    ar: "كُتب هذا العدد نصًّا: يحفظ إكسل ١٥ رقمًا فقط من أي عدد ويحوّل الباقي أصفارًا",
    en: "Written as text: Excel keeps only 15 digits of a number and turns the rest into zeros",
}];

#[distributed_slice(REASONS)]
static XLSX_REASONS_REG: &[Reason] = XLSX_REASONS;

/// Fits in Excel's 15 digits.
fn exact_in_excel(m: model::Money) -> bool {
    m.minor.abs() < MAX_EXACT
}

/// What [`write_cell`] wrote for a money value.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Written {
    /// A typed number (summable).
    Number(model::Money),
    /// Too long for Excel: written as text (the caller adds the note).
    LongText(model::Money),
    /// Not money, or money that could not be read.
    Other,
}

struct Fmts {
    head: Format,
    date: Format,
    text: Format,
    money: [Format; 7],
    open: Format,
    fixed: Format,
}

fn money_fmt(scale: u8) -> Format {
    let frac = if scale == 0 { String::new() } else { format!(".{}", "0".repeat(usize::from(scale))) };
    Format::new().set_num_format(format!("#,##0{frac};[Red]-#,##0{frac}"))
}

fn fmts() -> Fmts {
    Fmts {
        head: Format::new().set_bold().set_background_color(Color::RGB(0xDDEFEC)).set_align(FormatAlign::Center),
        date: Format::new().set_num_format("yyyy-mm-dd"),
        text: Format::new(),
        money: [0, 1, 2, 3, 4, 5, 6].map(money_fmt),
        open: Format::new().set_background_color(Color::RGB(0xFFE8B3)),
        fixed: Format::new().set_background_color(Color::RGB(0xD9F2EF)),
    }
}

fn sheet_name(base: &str, n: usize, total: usize) -> String {
    let s = if total > 1 { format!("{base} {n}") } else { base.to_string() };
    s.chars().filter(|c| !"[]:*?/\\".contains(*c)).take(31).collect()
}

/// Write one data cell; says what was written (for the SUM row and the note).
fn write_cell(ws: &mut Worksheet, r: u32, c: u16, cell: &Cell, f: &Fmts, state: Option<&Format>) -> Result<Written, XlsxError> {
    let pick = |base: &Format| -> Format { state.map_or_else(|| base.clone(), |s| base.clone().merge(s)) };
    match cell.effective() {
        Some(Value::Money { minor, scale }) => {
            let m = model::Money::from_parts(minor, *scale).ok();
            if let Some(m) = m
                && exact_in_excel(m)
            {
                let v = m.minor as f64 / 10f64.powi(i32::from(m.scale));
                ws.write_number_with_format(r, c, v, &pick(&f.money[usize::from(m.scale.min(6))]))?;
                return Ok(Written::Number(m));
            }
            ws.write_string_with_format(r, c, display_text(cell), &pick(&f.text))?;
            if let Some(m) = m {
                return Ok(Written::LongText(m));
            }
        }
        Some(Value::Date { iso, cal: Calendar::Gregorian }) => {
            let p: Vec<u16> = iso.split('-').filter_map(|x| x.parse().ok()).collect();
            match (p.len() == 3).then(|| ExcelDateTime::from_ymd(p[0], p[1] as u8, p[2] as u8)) {
                Some(Ok(d)) => {
                    ws.write_datetime_with_format(r, c, &d, &pick(&f.date))?;
                }
                _ => {
                    ws.write_string_with_format(r, c, display_text(cell), &pick(&f.text))?;
                }
            }
        }
        // Hijri dates, ints, text and unparsed cells keep their printed form as a string.
        _ => {
            ws.write_string_with_format(r, c, display_text(cell), &pick(&f.text))?;
        }
    }
    Ok(Written::Other)
}

pub fn build(doc: &Document, opts: &ExportOpts<'_>) -> Result<Vec<u8>, XlsxError> {
    let l = opts.lang;
    let f = fmts();
    let mut wb = Workbook::new();
    let mut refs: std::collections::HashMap<String, String> = Default::default();
    let n_tables = doc.tables.len();
    for (ti, tb) in doc.tables.iter().enumerate() {
        let name = sheet_name(&t("exp_data", l), ti + 1, n_tables);
        let ws = wb.add_worksheet();
        ws.set_name(&name)?;
        ws.set_right_to_left(tb.dir == Dir::Rtl);
        for (ci, col) in tb.columns.iter().enumerate() {
            ws.write_string_with_format(0, ci as u16, header(col, l), &f.head)?;
            let width = if col.role == model::Role::Details { 40.0 } else { 16.0 };
            ws.set_column_width(ci as u16, width)?;
        }
        let mut sums: Vec<Option<model::Money>> = vec![Some(model::Money::default()); tb.columns.len()];
        // A column with an amount written as text: a SUM formula would skip it.
        let mut long: Vec<bool> = vec![false; tb.columns.len()];
        let mut r = 1u32;
        for row in tb.rows.iter().filter(|x| x.kind == RowKind::Data) {
            for (ci, col) in tb.columns.iter().enumerate() {
                let Some(cell) = row.cell(&col.key) else { continue };
                let cref = format!("{}/{}/{}", tb.id, row.id, col.key);
                refs.insert(cref.clone(), format!("'{name}'!{}{}", col_letter(ci), r + 1));
                let open: Vec<_> = doc.flags.iter().filter(|x| x.is_open() && x.cell.as_deref() == Some(&cref)).collect();
                let state = if !open.is_empty() {
                    Some(&f.open)
                } else if cell.fix.is_some() {
                    Some(&f.fixed)
                } else {
                    None
                };
                let w = write_cell(ws, r, ci as u16, cell, &f, state)?;
                if col.role.is_money() {
                    sums[ci] = match (sums[ci], w) {
                        (Some(a), Written::Number(b) | Written::LongText(b)) => a.checked_add(b).ok(),
                        (s, Written::Other) if cell.raw.trim().is_empty() && cell.fix.is_none() => s,
                        _ => None,
                    };
                    long[ci] |= matches!(w, Written::LongText(_));
                }
                let mut note = String::new();
                if matches!(w, Written::LongText(_)) {
                    note.push_str(&t("xlsx_long_number", l));
                    note.push('\n');
                }
                for x in &open {
                    note.push_str(&reason_text(&x.reason, &x.args, l));
                    note.push('\n');
                }
                if let Some(fix) = &cell.fix {
                    note.push_str(&format!("{}: {}", t("exp_original", l), fix.original));
                }
                if !note.is_empty() {
                    ws.insert_note(r, ci as u16, &Note::new(note.trim_end()).set_author(model::APP_NAME))?;
                }
            }
            r += 1;
        }
        // SUM row under each money column that can be summed, then the printed total.
        let last = r;
        let mut wrote_sum = false;
        for (ci, col) in tb.columns.iter().enumerate() {
            if matches!(col.role, model::Role::Amount | model::Role::Debit | model::Role::Credit) && last > 1 {
                let scale = sums[ci].map_or(0, |m| m.scale.min(6));
                if long[ci] || sums[ci].is_some_and(|m| !exact_in_excel(m)) {
                    // The exact sum as text (empty when a cell could not be read), never a
                    // formula that would skip a text amount or round the total.
                    ws.write_string_with_format(r, ci as u16, sums[ci].map(|m| m.to_string()).unwrap_or_default(), &f.head)?;
                    ws.insert_note(r, ci as u16, &Note::new(t("xlsx_long_number", l)).set_author(model::APP_NAME))?;
                } else {
                    let result = sums[ci].map(|m| m.to_string()).unwrap_or_default();
                    formulas::sum(ws, r, ci as u16, 2, last, &result, &f.money[usize::from(scale)].clone().merge(&f.head))?;
                }
                wrote_sum = true;
            }
        }
        if wrote_sum {
            label(ws, r, tb, &t("exp_total", l), &f.head)?;
            r += 1;
        }
        if let Some(p) = &tb.printed_total {
            label(ws, r, tb, &t("exp_printed_total", l), &f.head)?;
            let ci = p.col.as_deref().and_then(|k| tb.columns.iter().position(|c| c.key == k)).unwrap_or(tb.columns.len().saturating_sub(1));
            match p.minor.as_deref().and_then(|m| model::Money::from_parts(m, p.scale).ok()) {
                Some(m) if exact_in_excel(m) => {
                    ws.write_number_with_format(
                        r,
                        ci as u16,
                        m.minor as f64 / 10f64.powi(i32::from(m.scale)),
                        &f.money[usize::from(m.scale.min(6))].clone().merge(&f.head),
                    )?;
                }
                Some(_) => {
                    ws.write_string_with_format(r, ci as u16, &p.raw, &f.head)?;
                    ws.insert_note(r, ci as u16, &Note::new(t("xlsx_long_number", l)).set_author(model::APP_NAME))?;
                }
                None => {
                    ws.write_string_with_format(r, ci as u16, &p.raw, &f.open)?;
                }
            }
            r += 1;
        }
        ws.write_string(r + 1, 0, summary_line(doc, l))?;
        ws.set_freeze_panes(1, 0)?;
        if last > 1 {
            ws.autofilter(0, 0, last - 1, tb.columns.len().saturating_sub(1) as u16)?;
        }
    }
    if doc.blocks.iter().any(|b| !b.text.trim().is_empty()) {
        text_sheet(&mut wb, doc, l, &f)?;
    }
    if !doc.fields.is_empty() {
        fields_sheet(&mut wb, doc, l, &f)?;
    }
    // With the Review sheet off, cells keep their original as a note and fields in the fields
    // sheet. A fixed word outside the text sheet has no such place and a page that was not read
    // has no cell at all, so they stay through a short Review sheet.
    let flags: Vec<&model::Flag> = ooxml::review_flags(doc, opts.review)
        .into_iter()
        .filter(|fl| opts.review || matches!(fl.target(), Some(model::Target::Word(..))) || ooxml::whole_page(fl).is_some())
        .collect();
    if opts.review || !flags.is_empty() {
        review_sheet(&mut wb, doc, &flags, opts, &f, &refs)?;
    }
    wb.save_to_buffer()
}

/// Put a label in the details column (or the first non-money column). A table of money
/// columns only has no place for it: the label would overwrite the sum.
fn label(ws: &mut Worksheet, r: u32, tb: &model::Table, text: &str, fmt: &Format) -> Result<(), XlsxError> {
    if let Some(ci) = tb.columns.iter().position(|c| c.role == model::Role::Details).or_else(|| tb.columns.iter().position(|c| !c.role.is_money())) {
        ws.write_string_with_format(r, ci as u16, text, fmt)?;
    }
    Ok(())
}

fn summary_line(doc: &Document, l: Lang) -> String {
    let args = [("n".to_string(), doc.summary.open.to_string()), ("diff".to_string(), doc.summary.diff.clone().unwrap_or_default())].into();
    format!("{}: {}", model::APP_NAME, reason_text(&doc.summary.match_bar, &args, l))
}

/// Letters and memos: every printed line of the non-table blocks, in reading order, as text
/// (never a formula, never "corrected"). A line with a word the user fixed shows the fix, is
/// coloured like a fixed cell and has the original in a note; one with a flagged word is amber.
fn text_sheet(wb: &mut Workbook, doc: &Document, l: Lang, f: &Fmts) -> Result<(), XlsxError> {
    let ws = wb.add_worksheet();
    ws.set_name(sheet_name(&t("exp_text", l), 1, 1))?;
    ws.set_right_to_left(l == Lang::Ar);
    ws.set_column_width(0, 100)?;
    let mut r = 0u32;
    let lines = ooxml::block_lines(doc);
    for (b, printed) in doc.blocks.iter().zip(&lines).filter(|(b, _)| b.kind != model::BlockKind::Table) {
        let bold = matches!(b.kind, model::BlockKind::Letterhead | model::BlockKind::Heading);
        for line in printed {
            let text = ooxml::line_text(line);
            if text.trim().is_empty() {
                continue;
            }
            let state = if line.iter().any(|p| p.mark == ooxml::Mark::Open) {
                Some(&f.open)
            } else if line.iter().any(|p| p.mark == ooxml::Mark::Fixed) {
                Some(&f.fixed)
            } else {
                None
            };
            match (bold, state) {
                (false, None) => ws.write_string(r, 0, &text)?,
                (true, None) => ws.write_string_with_format(r, 0, &text, &f.head)?,
                (false, Some(s)) => ws.write_string_with_format(r, 0, &text, s)?,
                (true, Some(s)) => ws.write_string_with_format(r, 0, &text, &f.head.clone().merge(s))?,
            };
            let notes: Vec<String> = line
                .iter()
                .flat_map(|p| {
                    let why = p.flag.map(|i| reason_text(&doc.flags[i].reason, &doc.flags[i].args, l));
                    let orig = p.original.as_ref().map(|o| format!("{}: {o} \u{2192} {}", t("exp_original", l), p.text));
                    [why, orig]
                })
                .flatten()
                .collect();
            if !notes.is_empty() {
                ws.insert_note(r, 0, &Note::new(notes.join("\n")).set_author(model::APP_NAME))?;
            }
            r += 1;
        }
    }
    // A document with no table has no other place for the open count.
    if doc.tables.is_empty() && doc.summary.open > 0 {
        ws.write_string(r + 1, 0, summary_line(doc, l))?;
    }
    Ok(())
}

/// Named values (invoice number and date, totals, reference number…): label, value used
/// (typed when it is money), and the original as read when a fix changed it.
fn fields_sheet(wb: &mut Workbook, doc: &Document, l: Lang, f: &Fmts) -> Result<(), XlsxError> {
    let ws = wb.add_worksheet();
    ws.set_name(sheet_name(&t("exp_fields", l), 1, 1))?;
    ws.set_right_to_left(l == Lang::Ar);
    for (i, h) in ["exp_field", "exp_value", "exp_original"].iter().enumerate() {
        ws.write_string_with_format(0, i as u16, t(h, l), &f.head)?;
    }
    for (i, w) in [24.0, 28.0, 28.0].iter().enumerate() {
        ws.set_column_width(i as u16, *w)?;
    }
    for (i, fd) in doc.fields.iter().enumerate() {
        let r = 1 + i as u32;
        let key = format!("fld_{}", fd.key);
        let label = t(&key, l);
        ws.write_string(r, 0, if label == key { fd.key.clone() } else { label })?;
        let (value, raw) = match &fd.fix {
            Some(fx) => (Some(&fx.value), fx.raw.as_str()),
            None => (fd.value.as_ref(), fd.raw.as_str()),
        };
        let cell = model::Cell { col: String::new(), raw: raw.to_string(), value: value.cloned(), crop_ref: None, reads: vec![], fix: None, ink: None };
        let state = if doc.flags.iter().any(|x| x.is_open() && x.cell.as_deref() == Some(&format!("field/{}", fd.key))) {
            Some(&f.open)
        } else if fd.fix.is_some() {
            Some(&f.fixed)
        } else {
            None
        };
        if let Written::LongText(_) = write_cell(ws, r, 1, &cell, f, state)? {
            ws.insert_note(r, 1, &Note::new(t("xlsx_long_number", l)).set_author(model::APP_NAME))?;
        }
        if fd.fix.is_some() {
            ws.write_string(r, 2, &fd.raw)?;
        }
    }
    Ok(())
}

fn review_sheet(
    wb: &mut Workbook,
    doc: &Document,
    flags: &[&model::Flag],
    opts: &ExportOpts<'_>,
    f: &Fmts,
    refs: &std::collections::HashMap<String, String>,
) -> Result<(), XlsxError> {
    let l = opts.lang;
    let ws = wb.add_worksheet();
    ws.set_name(sheet_name(&t("exp_review", l), 1, 1))?;
    ws.set_right_to_left(l == Lang::Ar);
    ws.write_string_with_format(0, 0, summary_line(doc, l), &f.head)?;
    let heads = ["exp_cell", "exp_original", "exp_value", "exp_reason", "exp_status", "exp_crop"];
    for (i, h) in heads.iter().enumerate() {
        ws.write_string_with_format(2, i as u16, t(h, l), &f.head)?;
    }
    for (i, w) in [22.0, 18.0, 18.0, 60.0, 18.0, 30.0].iter().enumerate() {
        ws.set_column_width(i as u16, *w)?;
    }
    if flags.is_empty() {
        ws.write_string(3, 0, t("exp_no_flags", l))?;
        return Ok(());
    }
    for (i, fl) in flags.iter().enumerate() {
        let r = 3 + i as u32;
        let (_, orig, used) = ooxml::review_texts(doc, fl);
        let at = fl.cell.as_deref().and_then(|c| refs.get(c).cloned()).unwrap_or_else(|| ooxml::review_where(fl, l));
        ws.write_string(r, 0, at)?;
        ws.write_string(r, 1, orig)?;
        ws.write_string(r, 2, used)?;
        ws.write_string(r, 3, reason_text(&fl.reason, &fl.args, l))?;
        // Info notes are neither open (amber) nor decided (green): plain text.
        let label = ooxml::status_label(fl, l);
        match fl.severity {
            model::Severity::Info => ws.write_string(r, 4, label)?,
            _ => ws.write_string_with_format(r, 4, label, if fl.is_open() { &f.open } else { &f.fixed })?,
        };
        if let (Some(img), Some(crop)) = (opts.images, fl.crop_ref.as_ref())
            && let Some(png) = img.crop_png(crop)
            && let Ok(im) = Image::new_from_buffer(&png)
        {
            ws.set_row_height(r, 30)?;
            ws.insert_image_fit_to_cell(r, 5, &im, false)?;
        }
    }
    Ok(())
}

impl Exporter for Xlsx {
    fn id(&self) -> &'static str {
        "xlsx"
    }
    fn ext(&self) -> &'static str {
        "xlsx"
    }
    fn mime(&self) -> &'static str {
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
    }
    fn order(&self) -> u32 {
        10
    }
    fn export(&self, doc: &Document, opts: &ExportOpts<'_>, out: &mut dyn Write) -> Result<(), String> {
        let b = build(doc, opts).map_err(|e| e.to_string())?;
        out.write_all(&b).map_err(|e| e.to_string())
    }
}
