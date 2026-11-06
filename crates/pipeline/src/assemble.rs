//! Turning pages into tables.

use std::collections::{BTreeMap, HashMap};

use image::GrayImage;
use layout::{Grid, deskew_angle, detect, rotate, tight_ink};
use model::{
    Cell, CellJob, Column, CropRef, Digits, Dir, Document, Flag, Mode, Page, PrintedTotal, Read, Role, Row, RowKind, Shape, Slot, Source, SourceKind, Table,
    TextChar, TextOrder,
};
use numparse::{CurrencyRules, parse_amount};
use rayon::prelude::*;

use crate::read;
use crate::roles::{Keywords, has_keyword, near_keyword, role_from_header, same_header};
use crate::text::cell_text;
use crate::validate::{column_dmy, parse_value, revalidate};

pub(crate) static REASONS: &[model::Reason] = &[
    model::Reason {
        key: "pipe_engine_missing",
        ar: "قارئ «{slot}» غير متوفر؛ لم تُقرأ بعض الخلايا",
        en: "The “{slot}” reader is not available; some cells were not read",
    },
    model::Reason {
        key: "pipe_page_turned",
        ar: "الصفحة {page} ممسوحة بزاوية، فأُديرت {turn}° لقراءتها",
        en: "Page {page} was scanned at an angle, so it was turned {turn}° to read it",
    },
    model::Reason {
        key: "pipe_read_poor",
        ar: "قُرئ القليل من الصفحة {page} مقارنة بما فيها من كتابة؛ راجعها مع الأصل",
        en: "Little was read from page {page} compared with the writing on it; check it against the original",
    },
    model::Reason {
        key: "pipe_no_grid", ar: "لم يُعثر على جدول مسطّر في الصفحة {page}", en: "No ruled table was found on page {page}"
    },
    model::Reason {
        key: "pipe_text_order",
        ar: "طبقة النص في الصفحة {page} غير سليمة؛ قُرئت الصفحة بالتعرف الضوئي",
        en: "The text layer on page {page} is broken; the page was read with OCR",
    },
    model::Reason {
        key: "pipe_text_unclear", ar: "النص «{raw}» غير واضح؛ قارنه بالأصل", en: "The text “{raw}” is unclear; compare it with the original"
    },
    model::Reason {
        key: "pipe_text_stamp",
        ar: "نص تحت ختم في الصفحة {page}: «{raw}»؛ لم يُخمَّن، قارنه بالأصل",
        en: "Text under a stamp on page {page}: “{raw}”; not guessed, compare it with the original",
    },
    model::Reason {
        key: "pipe_digits_mixed",
        ar: "أرقام الصفحة {page} قد تكون هندية أو عربية؛ قُرئت بالطريقتين",
        en: "The digits on page {page} may be Arabic-Indic or Western; they were read both ways",
    },
    model::Reason { key: "pipe_total_issue", ar: "المجموع المطبوع «{raw}» غير واضح", en: "The printed total “{raw}” is unclear" },
    model::Reason {
        key: "pipe_second_read",
        ar: "القراءة الأولى «{a}» والقراءة الثانية «{b}» مختلفتان؛ قارنه بالأصل",
        en: "The first reading “{a}” and the second “{b}” differ; compare it with the original",
    },
    model::Reason {
        key: "pipe_text_unseen",
        ar: "«{a}» موجود في طبقة النص لكنه لا يظهر في الصفحة؛ قارنه بالأصل",
        en: "“{a}” is in the PDF's text but does not show on the page; compare it with the original",
    },
    model::Reason {
        key: "pipe_second_missing",
        ar: "قارئ «{slot}» غير متوفر؛ بعض أرقام الصفحة {page} قُرئت مرة واحدة فقط",
        en: "The “{slot}” reader is not available; some numbers on page {page} were read only once",
    },
    model::Reason {
        key: "pipe_page_unread",
        ar: "الصفحة {page} فيها حبر ولم يُقرأ منها شيء؛ راجعها في الأصل",
        en: "Page {page} has ink but nothing was read from it; check it in the original",
    },
    model::Reason {
        key: "pipe_third_read_skipped",
        ar: "لم تتسع الذاكرة لمراجعة أرقام الصفحة {page} بأرقام الصفحة نفسها؛ قارنها بالأصل",
        en: "Page {page} did not fit in memory, so its numbers were not checked against the page's own digits; compare them with the original",
    },
    model::Reason {
        key: "pipe_column_mixed",
        ar: "قُرئ العمود «{column}» بنوع مختلف في الصفحة {pages} من صفحات الجدول، فخرجت خلاياها من فحوص ذلك النوع؛ قارنها بالأصل",
        en: "Column “{column}” reads as another type on page {pages} of this table, so those cells left that type's checks; compare them with the original",
    },
    model::Reason {
        key: "pipe_third_read",
        ar: "قرأ القارئان «{a}»، لكن أرقام الصفحة نفسها تقرؤه «{b}»؛ قارنه بالأصل",
        en: "The readers read “{a}”, but the page's own digits read it as “{b}”; compare it with the original",
    },
];

#[linkme::distributed_slice(model::REASONS)]
static PIPE_REASONS: &[model::Reason] = REASONS;

/// Below this minimum character probability an OCR'd text cell is flagged.
/// Calibrated on the synthetic calib split (ocr_gate `text_right_p_below`, 2026-11-05):
/// 0.90 flags 25 of ~270 right cells and catches 4 of 7 wrong ones (dot confusions).
pub const TAU_TEXT: f32 = 0.90;

/// One page as delivered by the PDF/image stage.
pub struct PageData {
    pub i: u32,
    pub dpi: u32,
    /// Rendered page (always present: the grid is found on pixels).
    pub image: GrayImage,
    /// Text-layer characters in page pixels; empty for scans and images.
    pub chars: Vec<TextChar>,
}

pub struct Options {
    pub mode: Mode,
    pub source: Source,
}

struct PCell {
    raw: String,
    reads: Vec<Read>,
    bbox: [u32; 4],
    /// High accuracy: the text layer has a number here, but the page shows no ink.
    unseen: bool,
    /// The page shows ink in this cell.
    ink: bool,
}

struct PTable {
    page: u32,
    /// Grid box on the page (for the table block).
    bbox: [u32; 4],
    rtl: bool,
    roles: Vec<Role>,
    headers: Vec<Option<String>>,
    /// Printed header texts with their cell boxes (they are not rows, but the searchable
    /// PDF needs their words, or a re-read finds a blank header row).
    header_words: Vec<(String, [u32; 4])>,
    rows: Vec<(RowKind, Vec<PCell>)>,
    /// The printed total row in `rows`, if this segment ends with one. Which of its cells is the
    /// total depends on the column roles, which a merge can still change.
    total_row: Option<usize>,
    opening: Option<(String, [u32; 4])>,
    /// Column rulings on the page, left to right, in pixels at `dpi`.
    xs: Vec<u32>,
    dpi: u32,
    /// Read from the text layer: every cell is the same read whatever its column's role.
    text_layer: bool,
}

struct PageOut {
    text: crate::blocks::PageText,
    page: Page,
    tables: Vec<PTable>,
    flags: Vec<Flag>,
    image: GrayImage,
}

fn is_arabic_text(s: &str) -> bool {
    s.chars().any(|c| ('\u{0600}'..='\u{06FF}').contains(&c) && !('\u{0660}'..='\u{066C}').contains(&c) && !('\u{06F0}'..='\u{06F9}').contains(&c))
}

/// Grid columns are left→right; logical order for RTL is right→left.
fn logical_cols(g: &Grid, rtl: bool) -> Vec<usize> {
    let mut v: Vec<usize> = (0..g.cols()).collect();
    if rtl {
        v.reverse();
    }
    v
}

fn profile_role(raws: &[String]) -> Role {
    let filled: Vec<&String> = raws.iter().filter(|r| !r.trim().is_empty()).collect();
    if filled.is_empty() {
        return Role::Other;
    }
    let n = filled.len();
    let dates = filled.iter().filter(|r| numparse::parse_date(r, true).is_ok() && r.contains(['/', '-'])).count();
    let ints = filled.iter().filter(|r| numparse::parse_int(r).is_some_and(|(v, _)| v < 100_000)).count();
    let money = filled.iter().filter(|r| parse_amount(r, CurrencyRules { decimals: 6 }).is_ok()).count();
    if dates * 2 > n {
        Role::Date
    } else if ints * 10 >= n * 9 && filled.len() > 2 {
        Role::Serial
    } else if money * 2 > n {
        Role::Amount
    } else {
        Role::Details
    }
}

/// Per-stage timings on stderr when `INSTACONVERT_PROFILE` is set (speed work only).
pub(crate) fn prof(page: u32, stage: &str, t: std::time::Instant) {
    if std::env::var_os("INSTACONVERT_PROFILE").is_some() {
        eprintln!("profile page {} {stage}: {} ms", page + 1, t.elapsed().as_millis());
    }
}

fn page_tables(p: &PageData, mode: Mode, text_layer: bool) -> (Vec<PTable>, Vec<Flag>, GrayImage) {
    let mut flags = Vec::new();
    let t = std::time::Instant::now();
    let img = if text_layer {
        p.image.clone()
    } else {
        let a = deskew_angle(&p.image);
        if a.abs() > 0.05 { rotate(&p.image, a) } else { p.image.clone() }
    };
    prof(p.i, "deskew", t);
    let t = std::time::Instant::now();
    let grids = detect(&img);
    prof(p.i, "grid", t);
    if grids.is_empty() {
        flags.push(Flag::new("pipeline", "pipe_no_grid").arg("page", p.i + 1));
    }
    let mut out = Vec::new();
    for g in grids.iter().filter(|g| g.rows() >= 1 && g.cols() >= 1) {
        // Cell boxes: tight ink (None = empty cell).
        let t = std::time::Instant::now();
        let boxes: Vec<Vec<Option<[u32; 4]>>> = (0..g.rows()).map(|r| (0..g.cols()).map(|c| tight_ink(&img, g.cell(r, c)).or(None)).collect()).collect();
        prof(p.i, "crops", t);
        let t = std::time::Instant::now();
        let text_of = |r: usize, c: usize| -> String { cell_text(&p.chars, g.cell(r, c)) };
        // Read a set of (row, col) cells with the given slots.
        let read_cells = |cells: &[(usize, usize)], role: Role, script: Script| -> (Vec<Vec<Read>>, Vec<Slot>) {
            if text_layer {
                let v = cells
                    .iter()
                    .map(|&(r, c)| {
                        let t = text_of(r, c);
                        if !t.is_empty() {
                            vec![Read { reader: "text-layer".into(), raw: t, p_min: 1.0, alts: vec![] }]
                        } else if (role.is_money() || role == Role::Other) && boxes[r][c].is_some() {
                            // No text there, but the page shows ink: a number drawn as a picture.
                            // Without this the cell would look like one with nothing in it. `Other`
                            // is a column with no known header and no text at all, which is what a
                            // whole column of such numbers looks like.
                            vec![Read { reader: "text-layer-ink".into(), raw: String::new(), p_min: 0.0, alts: vec![] }]
                        } else {
                            vec![]
                        }
                    })
                    .collect();
                return (v, vec![]);
            }
            let jobs: Vec<CellJob> = cells.iter().enumerate().filter_map(|(i, &(r, c))| boxes[r][c].map(|b| CellJob { idx: i, bbox: b, role })).collect();
            let passes: &[Digits] = match script {
                Script::Western => &[Digits::Western],
                Script::Indic => &[Digits::Indic],
                // Ambiguous script: numbers are read by both reader pairs (Indic first), so
                // any disagreement in value flags the cell itself.
                Script::Both if read::slots_for(role, Digits::Western) != read::slots_for(role, Digits::Indic) => &[Digits::Indic, Digits::Western],
                Script::Both => &[Digits::Western],
            };
            let mut by_cell: Vec<Vec<Read>> = vec![Vec::new(); cells.len()];
            let mut missing = Vec::new();
            for &d in passes {
                let mut res = read::run(read::slots_for(role, d), p.i, p.dpi, &img, &jobs, d);
                res.by_cell.resize(cells.len(), Vec::new());
                for (all, mut r) in by_cell.iter_mut().zip(res.by_cell) {
                    all.append(&mut r);
                }
                missing.extend(res.missing);
            }
            (by_cell, missing)
        };
        let mut missing: Vec<Slot> = Vec::new();
        // Header row → roles and direction.
        let hdr: Vec<(usize, usize)> = (0..g.cols()).map(|c| (0, c)).collect();
        let (hreads, m) = read_cells(&hdr, Role::Details, Script::Western);
        missing.extend(m);
        let htext: Vec<String> = hreads.iter().map(|r| r.first().map(|x| x.raw.clone()).unwrap_or_default()).collect();
        let hroles: Vec<Option<Role>> = htext.iter().map(|h| role_from_header(h)).collect();
        let has_header = hroles.iter().filter(|r| r.is_some()).count() >= 2;
        let rtl = if has_header { htext.iter().any(|h| is_arabic_text(h)) } else { true };
        let order = logical_cols(g, rtl);
        let first = usize::from(has_header);
        // Unknown columns: profile them from a text read of their cells.
        let mut roles: Vec<Role> = Vec::new();
        for &c in &order {
            let r = if has_header { hroles[c] } else { None };
            let r = r.unwrap_or_else(|| {
                let cells: Vec<(usize, usize)> = (first..g.rows()).map(|r| (r, c)).collect();
                let (reads, m) = read_cells(&cells, Role::Details, Script::Western);
                missing.extend(m);
                profile_role(&reads.iter().map(|r| r.first().map(|x| x.raw.clone()).unwrap_or_default()).collect::<Vec<_>>())
            });
            roles.push(r);
        }
        // Digits: Western unless an Indic reader parses clearly more numeric cells.
        prof(p.i, "header+roles", t);
        let t = std::time::Instant::now();
        let (digits, cache) = if text_layer { (Script::Western, ReadCache::new()) } else { detect_digits(&img, p, g, &order, &roles, &boxes, first) };
        if digits == Script::Both {
            flags.push(Flag::new("pipeline", "pipe_digits_mixed").arg("page", p.i + 1).warn());
        }
        prof(p.i, "digits", t);
        let t = std::time::Instant::now();
        // Read every column with its readers.
        let mut cols_reads: Vec<Vec<Vec<Read>>> = Vec::new();
        for (li, &c) in order.iter().enumerate() {
            let cells: Vec<(usize, usize)> = (first..g.rows()).map(|r| (r, c)).collect();
            // Cells read while choosing the script are not read again (money columns only:
            // those are the cells it read, with the same box, role and readers).
            let cached = |rc: &(usize, usize)| if roles[li].is_money() { cache.get(rc) } else { None };
            let todo: Vec<(usize, usize)> = cells.iter().copied().filter(|rc| cached(rc).is_none()).collect();
            let (fresh, m) = read_cells(&todo, roles[li], digits);
            missing.extend(m);
            let mut fresh = fresh.into_iter();
            let reads: Vec<Vec<Read>> = cells.iter().map(|rc| cached(rc).cloned().unwrap_or_else(|| fresh.next().unwrap_or_default())).collect();
            cols_reads.push(reads);
        }
        prof(p.i, "read columns", t);
        // Same place in `cols_reads`: grid row - first, logical column.
        let mut unseen: Vec<(usize, usize)> = Vec::new();
        if mode == Mode::Accurate {
            let t = std::time::Instant::now();
            let second = second_reads(&img, p, &order, &roles, &boxes, first, digits, text_layer, &mut cols_reads);
            unseen = second.unseen;
            let mut slots = second.missing;
            slots.sort_by_key(|s| format!("{s:?}"));
            slots.dedup();
            for s in slots {
                flags.push(Flag::new("pipeline", "pipe_second_missing").arg("slot", format!("{s:?}")).arg("page", p.i + 1).warn());
            }
            prof(p.i, "second reads", t);
        }
        let mut rows = Vec::new();
        for ri in 0..g.rows() - first {
            let gr = ri + first;
            let cells: Vec<PCell> = order
                .iter()
                .enumerate()
                .map(|(li, &c)| {
                    let reads = cols_reads[li][ri].clone();
                    PCell {
                        raw: reads.first().map(|r| r.raw.clone()).unwrap_or_default(),
                        reads,
                        bbox: boxes[gr][c].unwrap_or_else(|| g.cell(gr, c)),
                        unseen: unseen.contains(&(ri, li)),
                        ink: boxes[gr][c].is_some(),
                    }
                })
                .collect();
            rows.push((RowKind::Data, cells));
        }
        // Special rows: opening (first), total / carried (last).
        let label = |cells: &Vec<PCell>| -> String {
            cells.iter().zip(&roles).filter(|(_, r)| !r.is_money()).map(|(c, _)| c.raw.as_str()).collect::<Vec<_>>().join(" ")
        };
        let money_of = |cells: &Vec<PCell>, want: Role| -> Option<(String, [u32; 4])> {
            let i = roles.iter().position(|r| *r == want).or_else(|| roles.iter().position(|r| r.is_money()))?;
            Some((cells[i].raw.clone(), cells[i].bbox))
        };
        let mut total_row = None;
        let mut opening = None;
        if let Some((_, cells)) = rows.first()
            && has_keyword(&label(cells), Keywords::OPENING)
        {
            opening = money_of(cells, Role::Balance);
            rows[0].0 = RowKind::Subtotal;
        }
        for (kind, cells) in rows.iter_mut() {
            if *kind == RowKind::Data && has_keyword(&label(cells), Keywords::CARRIED) {
                *kind = RowKind::Subtotal;
            }
        }
        let amount_col = roles.iter().position(|r| *r == Role::Amount).or_else(|| roles.iter().position(|r| r.is_money()));
        if let Some(last) = rows.iter().rposition(|(k, c)| *k == RowKind::Data && c.iter().any(|x| !x.raw.is_empty())) {
            let cells = &rows[last].1;
            let l: String = cells.iter().zip(&roles).filter(|(_, r)| !r.is_money()).map(|(c, _)| c.raw.as_str()).collect::<Vec<_>>().join(" ");
            // A total row: its label (tolerating one OCR slip), or, with no serial and no
            // date, an amount that is exactly the sum of the rows above it.
            let sums_up = || -> bool {
                let Some(ai) = amount_col else { return false };
                let ids_empty = cells.iter().zip(&roles).filter(|(_, r)| matches!(r, Role::Serial | Role::Date)).all(|(c, _)| c.raw.trim().is_empty());
                let parse = |s: &str| parse_amount(s, CurrencyRules { decimals: 6 }).ok().filter(|a| a.issues.is_empty()).map(|a| a.money);
                let Some(want) = parse(&cells[ai].raw) else { return false };
                let mut sum = model::Money::default();
                for (k, c) in &rows[..last] {
                    if *k != RowKind::Data || c[ai].raw.trim().is_empty() {
                        continue;
                    }
                    match parse(&c[ai].raw).and_then(|m| sum.checked_add(m).ok()) {
                        Some(s) => sum = s,
                        None => return false,
                    }
                }
                ids_empty && last > 1 && sum.same_value(want)
            };
            if near_keyword(&l, Keywords::TOTAL) || sums_up() {
                rows[last].0 = RowKind::Subtotal;
                total_row = Some(last);
            }
        }
        // Drop trailing fully empty rows (ruled but unused lines on the form).
        while rows.last().is_some_and(|(_, c)| c.iter().all(|x| x.raw.trim().is_empty() && x.reads.is_empty())) {
            rows.pop();
        }
        missing.sort_by_key(|s| format!("{s:?}"));
        missing.dedup();
        for s in missing {
            flags.push(Flag::new("pipeline", "pipe_engine_missing").arg("slot", format!("{s:?}")).arg("page", p.i + 1));
        }
        let headers = if has_header { order.iter().map(|&c| Some(htext[c].clone()).filter(|s| !s.is_empty())).collect() } else { vec![None; order.len()] };
        let header_words: Vec<(String, [u32; 4])> = if has_header {
            (0..g.cols()).filter(|&c| !htext[c].trim().is_empty()).map(|c| (htext[c].clone(), boxes[0][c].unwrap_or_else(|| g.cell(0, c)))).collect()
        } else {
            vec![]
        };
        out.push(PTable { page: p.i, bbox: g.bbox, rtl, roles, headers, header_words, rows, total_row, opening, xs: g.xs.clone(), dpi: p.dpi, text_layer });
    }
    (out, flags, img)
}

/// A reading made only of digits and number punctuation: a number, whatever its column says.
fn numeric_text(s: &str) -> bool {
    let s = s.trim();
    s.chars().any(|c| numparse::digit_value(c).is_some())
        && s.chars().all(|c| numparse::digit_value(c).is_some() || matches!(c, ',' | '.' | '/' | '-' | '(' | ')' | ' ' | '\u{066B}' | '\u{066C}'))
}

/// Whether two readings of a number are the same: by value for money, else digit for digit.
fn same_number(role: Role, a: &str, b: &str) -> bool {
    let rules = CurrencyRules { decimals: 6 };
    let digits = |s: &str| -> String { s.chars().filter_map(numparse::digit_value).map(|(d, _)| char::from(b'0' + d)).collect() };
    if role.is_money()
        && let (Ok(x), Ok(y)) = (parse_amount(a, rules), parse_amount(b, rules))
    {
        return x.money.same_value(y.money);
    }
    digits(a) == digits(b) && !digits(a).is_empty() || a.trim() == b.trim()
}

/// A reading that nothing else supports: the first read is the value, and no later read has it.
/// (Two OCR readers failing the same way on a clean text layer say little about it; one of them
/// siding with it says the layer is fine.)
fn unsupported_second_read(role: Role, reads: &[Read]) -> Option<&Read> {
    let (first, rest) = reads.split_first()?;
    let other = rest.first()?;
    (!rest.iter().any(|r| same_number(role, &first.raw, &r.raw))).then_some(other)
}

struct SecondReads {
    /// (row, logical column) in `cols_reads`.
    unseen: Vec<(usize, usize)>,
    missing: Vec<Slot>,
}

/// High accuracy: the number readers also read each numeric cell the column pass read only once.
/// Those are every number in a text layer (Fast trusts the layer) and any cell holding nothing but
/// a number in a text column (Fast reads it as text). The new reads follow the first, which stays
/// the cell's value, and `Cell::reads` shows them. A text-layer cell chooses the pair by its own
/// digits; a scanned one by the script of its table.
#[allow(clippy::too_many_arguments)]
fn second_reads(
    img: &GrayImage,
    p: &PageData,
    order: &[usize],
    roles: &[Role],
    boxes: &[Vec<Option<[u32; 4]>>],
    first: usize,
    script: Script,
    text_layer: bool,
    cols: &mut [Vec<Vec<Read>>],
) -> SecondReads {
    let is_text_role = |r: Role| matches!(r, Role::Details | Role::Other);
    let mut out = SecondReads { unseen: Vec::new(), missing: Vec::new() };
    let mut plan: Vec<(Digits, usize, usize, [u32; 4], Role)> = Vec::new();
    for (li, &c) in order.iter().enumerate() {
        let role = roles[li];
        for (ri, reads) in cols[li].iter().enumerate() {
            let Some(read) = reads.first().filter(|r| !r.raw.trim().is_empty()) else { continue };
            // In a number column of a text layer, a dash or a word is left to the number check.
            let has_digit = read.raw.chars().any(|ch| numparse::digit_value(ch).is_some());
            if !(if is_text_role(role) { numeric_text(&read.raw) } else { text_layer && has_digit }) {
                continue;
            }
            let Some(bbox) = boxes[ri + first][c] else {
                if text_layer {
                    out.unseen.push((ri, li));
                }
                continue;
            };
            // Number readers: a date column's letters need its own role, the rest are plain numbers.
            let job_role = if is_text_role(role) { Role::Amount } else { role };
            let indic = read.raw.chars().any(|ch| numparse::digit_value(ch).is_some() && !ch.is_ascii_digit());
            let passes: &[Digits] = match (text_layer, script) {
                (true, _) if indic => &[Digits::Indic],
                (true, _) | (false, Script::Western) => &[Digits::Western],
                (false, Script::Indic) => &[Digits::Indic],
                (false, Script::Both) => &[Digits::Indic, Digits::Western],
            };
            plan.extend(passes.iter().map(|&d| (d, ri, li, bbox, job_role)));
        }
    }
    for d in [Digits::Indic, Digits::Western] {
        let part: Vec<_> = plan.iter().filter(|x| x.0 == d).collect();
        let jobs: Vec<CellJob> = part.iter().enumerate().map(|(i, x)| CellJob { idx: i, bbox: x.3, role: x.4 }).collect();
        let res = read::run(read::slots_for(Role::Amount, d), p.i, p.dpi, img, &jobs, d);
        out.missing.extend(res.missing);
        for (x, mut reads) in part.iter().zip(res.by_cell) {
            cols[x.2][x.1].append(&mut reads);
        }
    }
    out
}

/// Which digit readers a table's numbers go through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Script {
    Western,
    Indic,
    /// Not clear: both reader pairs read every number (disagreements flag the cell).
    Both,
}

/// Reads made while choosing the script, by grid (row, col), in the order the column pass
/// makes them for the chosen script, which reuses them.
type ReadCache = HashMap<(usize, usize), Vec<Read>>;

fn detect_digits(
    img: &GrayImage,
    p: &PageData,
    g: &Grid,
    order: &[usize],
    roles: &[Role],
    boxes: &[Vec<Option<[u32; 4]>>],
    first: usize,
) -> (Script, ReadCache) {
    if model::engine(Slot::NumA).is_none() {
        return (Script::Western, ReadCache::new());
    }
    // Indic readers that cannot run give no evidence: read both ways, which flags the slot.
    if model::engine(Slot::IndicA).is_none() || model::engine(Slot::IndicB).is_none() {
        return (Script::Both, ReadCache::new());
    }
    let (jobs, at) = script_sample(g, order, roles, boxes, first);
    if jobs.is_empty() {
        return (Script::Western, ReadCache::new());
    }
    let n = jobs.len();
    // Western agreement counts only confident reads: Western readers forced onto Indic
    // glyphs (the digit mask) lose confidence even when they happen to agree.
    let digits_of = |s: &str| -> String { s.chars().filter_map(numparse::digit_value).map(|(d, _)| char::from(b'0' + d)).collect() };
    // Cells on which a pair agrees, and its reads if both readers ran.
    let score = |a: Slot, b: Slot, d: Digits, min_p: f32| -> (usize, Option<Vec<Vec<Read>>>) {
        let ra = read::run(&[a], p.i, p.dpi, img, &jobs, d);
        let rb = read::run(&[b], p.i, p.dpi, img, &jobs, d);
        let agreed = ra
            .by_cell
            .iter()
            .zip(&rb.by_cell)
            .filter(|(x, y)| match (x.first(), y.first()) {
                (Some(x), Some(y)) => {
                    let dx = digits_of(&x.raw);
                    !dx.is_empty() && dx == digits_of(&y.raw) && x.p_min.min(y.p_min) >= min_p
                }
                _ => false,
            })
            .count();
        let ran = ra.missing.is_empty() && rb.missing.is_empty();
        let reads = ran.then(|| {
            ra.by_cell
                .into_iter()
                .zip(rb.by_cell)
                .map(|(mut x, mut y)| {
                    x.append(&mut y);
                    x
                })
                .collect()
        });
        (agreed, reads)
    };
    // Only when every pass of the chosen script gave every sampled cell one read per reader.
    let cache_of = |passes: &[&Option<Vec<Vec<Read>>>]| -> ReadCache {
        let mut cache = ReadCache::new();
        for (i, rc) in at.iter().enumerate() {
            let mut reads: Vec<Read> = Vec::new();
            for pass in passes {
                match pass.as_ref().and_then(|all| all.get(i)) {
                    Some(r) if r.len() == 2 => reads.extend(r.iter().cloned()),
                    _ => return ReadCache::new(),
                }
            }
            cache.insert(*rc, reads);
        }
        cache
    };
    // Shape probe: the Arabic text reader (unmasked; it knows ٠-٩ ٫ ٬) on sampled number cells,
    // spread over the sample. Any Arabic-Indic digit or Arabic letter means Indic shapes are
    // present. It can only keep a page from counting as Western; a clean probe proves nothing
    // (the reader can see Western digits in Indic glyphs), so it never replaces the Indic score.
    let money_cols = roles.iter().filter(|r| r.is_money()).count();
    let picks = PROBE_CELLS.max(money_cols).min(n);
    // Role::Other: not a Details batch, so every cell is read the full way (v5-ar first).
    let probe: Vec<CellJob> = (0..picks).map(|i| CellJob { idx: i, bbox: jobs[i * n / picks].bbox, role: Role::Other }).collect();
    let pr = read::run(&[Slot::Text], p.i, p.dpi, img, &probe, Digits::Western);
    let indic_shapes = !pr.missing.is_empty()
        || pr.by_cell.iter().flatten().any(|r| {
            r.raw.chars().any(|c| ('\u{0660}'..='\u{066C}').contains(&c) || ('\u{06F0}'..='\u{06F9}').contains(&c) || ('\u{0621}'..='\u{064A}').contains(&c))
        });
    // Both pairs always read the sample. Stopping at Western agreement would be a silent-error
    // path: two Western readers can agree on the same wrong value on Indic digits, and the
    // probe can miss them. tests/indic_guard.rs holds the cases.
    let (sw, rw) = score(Slot::NumA, Slot::NumB, Digits::Western, 0.9);
    // The Indic pair is not masked (its whole vocabulary is digits): agreement alone counts.
    let (si, ri) = score(Slot::IndicA, Slot::IndicB, Digits::Indic, 0.0);
    if std::env::var_os("INSTACONVERT_PROFILE").is_some() {
        eprintln!("profile page {} script: n={n} western={sw} indic={si} indic_shapes={indic_shapes} indic_ran={}", p.i + 1, ri.is_some());
    }
    if si > sw && sw * 2 < n {
        (Script::Indic, cache_of(&[&ri]))
    } else if sw > si && si * 2 < n && !indic_shapes && ri.is_some() {
        (Script::Western, cache_of(&[&rw]))
    } else {
        // The order of the column pass for `Both`: the Indic pair, then the Western one.
        (Script::Both, cache_of(&[&ri, &rw]))
    }
}

/// Money cells read to choose a table's script.
const SCRIPT_SAMPLE: usize = 12;
/// Of those, how many the shape probe reads (at least one per money column).
const PROBE_CELLS: usize = 6;

/// The cells a table's script is chosen from: spread evenly over the filled rows of every
/// money column, so digits of another script in a later column or lower rows are seen too.
/// Also returns each job's grid (row, col).
fn script_sample(g: &Grid, order: &[usize], roles: &[Role], boxes: &[Vec<Option<[u32; 4]>>], first: usize) -> (Vec<CellJob>, Vec<(usize, usize)>) {
    let money: Vec<(usize, Role)> = order.iter().zip(roles).filter(|(_, r)| r.is_money()).map(|(&c, &r)| (c, r)).collect();
    let per_col = (SCRIPT_SAMPLE / money.len().max(1)).max(1);
    let (mut jobs, mut at) = (Vec::new(), Vec::new());
    for (c, role) in money {
        let filled: Vec<(usize, [u32; 4])> = (first..g.rows()).filter_map(|r| boxes[r][c].map(|b| (r, b))).collect();
        let take = per_col.min(filled.len());
        for i in 0..take {
            let (r, bbox) = filled[i * filled.len() / take];
            jobs.push(CellJob { idx: jobs.len(), bbox, role });
            at.push((r, c));
        }
    }
    (jobs, at)
}

/// Text-layer quality: share of non-empty numeric cells that parse strictly.
fn text_order_score(t: &[PTable]) -> f32 {
    let (mut n, mut ok) = (0usize, 0usize);
    for pt in t {
        for (_, cells) in &pt.rows {
            for (c, role) in cells.iter().zip(&pt.roles) {
                if role.is_money() && !c.raw.trim().is_empty() {
                    n += 1;
                    ok += usize::from(parse_amount(&c.raw, CurrencyRules { decimals: 6 }).is_ok_and(|a| a.issues.is_empty()));
                }
            }
        }
    }
    if n == 0 { 1.0 } else { ok as f32 / n as f32 }
}

/// Characters actually read from a page, in its tables and outside them.
fn read_chars(o: &PageOut) -> usize {
    let visible = |s: &str| s.chars().filter(|c| !c.is_whitespace()).count();
    let cells: usize = o.tables.iter().flat_map(|t| &t.rows).flat_map(|(_, cells)| cells).map(|c| visible(&c.raw)).sum();
    cells + o.text.words.iter().map(|w| visible(&w.text)).sum::<usize>()
}

/// Far fewer characters read than glyphs on the page: it is sideways, or unreadable.
fn read_too_little(chars: usize, glyphs: usize) -> bool {
    glyphs >= MIN_GLYPHS && chars * 4 < glyphs
}
const MIN_GLYPHS: usize = 150;

/// Characters read with confidence: a cell whose readers agree, text the readers were sure of.
/// An upside-down page reads as plenty of characters (0, 1 and 8 survive it; 6 and 9 swap), so
/// the number of characters alone cannot choose an angle.
fn confident_chars(o: &PageOut) -> usize {
    let visible = |s: &str| s.chars().filter(|c| !c.is_whitespace()).count();
    let digits = |s: &str| -> String { s.chars().filter(|c| !c.is_whitespace()).collect() };
    let cells: usize = o
        .tables
        .iter()
        .flat_map(|t| &t.rows)
        .flat_map(|(_, cells)| cells)
        .filter(|c| c.reads.first().is_some_and(|r| r.p_min >= SURE) && c.reads.windows(2).all(|w| digits(&w[0].raw) == digits(&w[1].raw)))
        .map(|c| visible(&c.raw))
        .sum();
    let words: usize = o.text.words.iter().map(|w| visible(&w.text)).sum();
    let unclear = o.text.flags.iter().filter(|f| f.reason == "pipe_text_unclear").count();
    let lines = text_lines(o).max(1);
    cells + words * lines.saturating_sub(unclear) / lines
}
const SURE: f32 = 0.8;

/// Lines of text outside tables (a block merges several; each was read and flagged on its own).
fn text_lines(o: &PageOut) -> usize {
    o.text.blocks.iter().map(|b| b.text.lines().filter(|l| !l.trim().is_empty()).count()).sum()
}

/// Most of what was read is in doubt: readers disagree or are unsure. The page may be upside down.
fn mostly_doubtful(o: &PageOut) -> bool {
    let cells: Vec<&PCell> = o.tables.iter().flat_map(|t| &t.rows).flat_map(|(_, c)| c).filter(|c| !c.raw.trim().is_empty()).collect();
    let bad = cells.iter().filter(|c| c.reads.first().is_none_or(|r| r.p_min < SURE) || c.reads.windows(2).any(|w| w[0].raw.trim() != w[1].raw.trim())).count();
    let unclear = o.text.flags.iter().filter(|f| f.reason == "pipe_text_unclear").count();
    let (doubts, total) = (bad + unclear, cells.len() + text_lines(o));
    total >= MIN_READS && doubts * 5 >= total * 2
}
const MIN_READS: usize = 8;

/// A turn replaces the upright reading only when it is at least twice as sure.
fn better_turn(upright: usize, turned: &[(u32, usize)]) -> Option<(u32, usize)> {
    let best = turned.iter().copied().max_by_key(|t| t.1)?;
    (best.1 >= 20 && best.1 >= upright * 2).then_some(best)
}

/// Read a page. A scan that yields far less than it holds is tried at the other three angles,
/// because sideways text reads as fragments that can look like numbers; one that reads mostly in
/// doubt is tried upside down, where digits still read as digits. Healthy pages pay only for
/// counting their glyphs. The angles run one after another: they would multiply the peak memory.
fn process_page(p: &PageData, mode: Mode) -> PageOut {
    let t0 = std::time::Instant::now();
    let first = process_upright(p, mode);
    if !p.chars.is_empty() || model::engine(Slot::Text).is_none() {
        return first;
    }
    let glyphs = layout::glyph_count(&p.image, p.dpi);
    let sideways = layout::runs_sideways(&p.image, p.dpi);
    // A half turn leaves writing that runs down the page running down it.
    let angles: &[u32] = if sideways {
        &[270, 90]
    } else if read_too_little(read_chars(&first), glyphs) {
        &[270, 90, 180]
    } else if mostly_doubtful(&first) {
        &[180]
    } else {
        return first;
    };
    let turn = |deg: u32| -> GrayImage {
        match deg {
            90 => image::imageops::rotate90(&p.image),
            180 => image::imageops::rotate180(&p.image),
            _ => image::imageops::rotate270(&p.image),
        }
    };
    let upright = confident_chars(&first);
    let upright_chars = read_chars(&first);
    let (mut best, mut best_rank, mut best_deg) = (first, (upright, upright_chars), None);
    for &deg in angles {
        let o = process_upright(&PageData { i: p.i, dpi: p.dpi, image: turn(deg), chars: vec![] }, mode);
        let rank = (confident_chars(&o), read_chars(&o));
        // Writing that runs down the page is not upright, so a turn needs less proof: being surer
        // is enough. On a poor scan its fragments can read surer than the same page the right way
        // up, so finding at least twice as much to read also counts. A page wrongly taken for
        // sideways reads less, and less surely, when turned, and stays.
        let better = better_turn(upright, &[(deg, rank.0)]).is_some() || (sideways && (rank.0 > upright || rank.1 >= upright_chars * 2));
        if better && (best_deg.is_none() || rank > best_rank) {
            (best, best_rank, best_deg) = (o, rank, Some(deg));
        }
    }
    if let Some(deg) = best_deg {
        best.flags.push(Flag::new("pipeline", "pipe_page_turned").arg("page", p.i + 1).arg("turn", deg).info());
    }
    if read_too_little(read_chars(&best), glyphs) {
        best.flags.push(Flag::new("pipeline", "pipe_read_poor").arg("page", p.i + 1).warn());
    }
    best.page.ms = t0.elapsed().as_millis() as u64;
    best
}

fn process_upright(p: &PageData, mode: Mode) -> PageOut {
    let t0 = std::time::Instant::now();
    let text_layer = !p.chars.is_empty();
    let (mut tables, mut flags, mut image) = page_tables(p, mode, text_layer);
    let mut text_order = None;
    if text_layer {
        let score = text_order_score(&tables);
        let fallback = score < 0.9 && model::engine(Slot::NumA).is_some();
        if fallback {
            let (t, f, i) = page_tables(p, mode, false);
            tables = t;
            flags = f;
            image = i;
            flags.push(Flag::new("pipeline", "pipe_text_order").arg("page", p.i + 1).warn());
        }
        text_order = Some(TextOrder { score, fallback_ocr: fallback });
    }
    let grids: Vec<[u32; 4]> = tables.iter().map(|t| t.bbox).collect();
    let use_layer = text_layer && !text_order.as_ref().is_some_and(|t: &TextOrder| t.fallback_ocr);
    let t = std::time::Instant::now();
    let text = crate::blocks::page_text_blocks(p.i, p.dpi, &image, if use_layer { &p.chars } else { &[] }, &grids);
    prof(p.i, "text outside tables", t);
    // A page of prose (a letter) has no table: that is not a problem to flag.
    if text.any_text {
        flags.retain(|f| f.reason != "pipe_no_grid");
    }
    let page = Page { i: p.i, dpi: p.dpi, width: image.width(), height: image.height(), text_order, ms: t0.elapsed().as_millis() as u64, ..Default::default() };
    PageOut { text, page, tables, flags, image }
}

fn columns_of(roles: &[Role], keys: &[String], headers: &[Option<String>]) -> Vec<Column> {
    roles.iter().zip(keys).zip(headers).map(|((r, k), h)| Column { key: k.clone(), role: *r, cur: None, header: h.clone() }).collect()
}

fn col_keys(roles: &[Role]) -> Vec<String> {
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    roles
        .iter()
        .map(|r| {
            let base = format!("{r:?}").to_lowercase();
            let n = seen.entry(base.clone()).or_insert(0);
            *n += 1;
            if *n == 1 { base } else { format!("{base}_{n}") }
        })
        .collect()
}

/// What the second reads of high accuracy found. A number in a number column can change the
/// totals, so it is an error; one in a text column a warning. A number two OCR readers read is
/// left to the agreement check, which skips text-layer cells and text columns.
fn second_read_flags(table: &Table, unseen: &[(String, String)]) -> Vec<Flag> {
    let mut flags = Vec::new();
    for r in &table.rows {
        for (c, col) in r.cells.iter().zip(&table.columns) {
            let is_text = matches!(col.role, Role::Details | Role::Other);
            let level = |f: Flag| if is_text { f.warn() } else { f };
            let at = model::CellRef::new(&table.id, &r.id, &c.col);
            if unseen.iter().any(|(row, col)| *row == r.id && *col == c.col) {
                flags.push(level(Flag::new("pipeline", "pipe_text_unseen").at(&at).crop(c.crop_ref.as_ref()).arg("a", &c.raw)));
            } else if (is_text || c.reads.first().is_some_and(|x| x.reader == "text-layer"))
                && let Some(other) = unsupported_second_read(col.role, &c.reads)
            {
                flags.push(level(Flag::new("pipeline", "pipe_second_read").at(&at).crop(c.crop_ref.as_ref()).arg("a", &c.raw).arg("b", &other.raw)));
            }
        }
    }
    flags
}

/// Convert pages into a validated canonical document. Also returns the page
/// images actually used (deskewed), for crops and exports.
pub fn convert(pages: &[PageData], opts: &Options) -> (Document, Vec<GrayImage>) {
    let (d, i, _) = convert_with(pages, opts, true);
    (d, i)
}

/// Words of table headers and cells (the searchable PDF needs every word with a box), after the
/// words outside tables.
fn add_table_words(o: &mut PageOut) {
    let mut words = std::mem::take(&mut o.text.words);
    for t in &o.tables {
        for (text, bbox) in &t.header_words {
            words.extend(crate::blocks::words_in(&o.image, text, *bbox));
        }
    }
    for t in &o.tables {
        for (_, cells) in &t.rows {
            for c in cells.iter().filter(|c| !c.raw.trim().is_empty()) {
                words.extend(crate::blocks::words_in(&o.image, &c.raw, c.bbox));
            }
        }
    }
    o.page.words = words;
}

/// The pixels of a page's number cells, if the harvest could use them. In the default mode it only
/// answers cells whose readers disagree, with templates from the same page. High accuracy also
/// reads every other number again.
fn crops_to_keep(o: &PageOut, mode: Mode) -> Option<HashMap<[u32; 4], ocr_common::Crop>> {
    let numbers = || {
        o.tables
            .iter()
            .flat_map(|t| t.rows.iter().flat_map(move |(_, cells)| cells.iter().zip(&t.roles)))
            .filter(|(c, r)| crate::harvest::numeric(**r) && (c.reads.len() >= 2 || !c.raw.trim().is_empty()))
    };
    if mode != Mode::Accurate && !numbers().any(|(c, _)| c.reads.len() >= 2 && c.reads[1..].iter().any(|r| r.raw != c.reads[0].raw)) {
        return None;
    }
    // A column of a table with no header can still become a number column when the table's pages
    // are put together, and this page's image is gone by then.
    let may_change_role =
        o.tables.iter().filter(|t| decided_at_the_end(t)).flat_map(|t| t.rows.iter().flat_map(|(_, cells)| cells)).filter(|c| !c.raw.trim().is_empty());
    Some(numbers().map(|(c, _)| c).chain(may_change_role).filter_map(|c| Some((c.bbox, crate::harvest::crop(&o.image, c.bbox)?))).collect())
}

/// One page's result before it joins the document.
struct Done<T> {
    page: Page,
    tables: Vec<PTable>,
    flags: Vec<Flag>,
    text_flags: Vec<Flag>,
    blocks: Vec<model::Block>,
    fields: Vec<model::Field>,
    crops: Option<HashMap<[u32; 4], ocr_common::Crop>>,
    output: T,
}

/// Read `pages` in parallel. The page image ends in `finish`, on the same thread, so it is
/// released as soon as the page is done. A panic while reading a page fails that page.
fn run_pages<T: Send>(pages: &[PageData], mode: Mode, keep_crops: bool, finish: &(dyn Fn(GrayImage) -> T + Sync)) -> Result<Vec<Done<T>>, PageFailure> {
    let outs: Vec<Result<Done<T>, PageFailure>> = pages
        .par_iter()
        .map(|p| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut o = process_page(p, mode);
                add_table_words(&mut o);
                let crops = if keep_crops { crops_to_keep(&o, mode) } else { None };
                let PageOut { text, page, tables, flags, image } = o;
                let output = finish(image);
                Done { page, tables, flags, text_flags: text.flags, blocks: text.blocks, fields: text.fields, crops, output }
            }))
            .map_err(|e| PageFailure { page: p.i, detail: panic_text(e.as_ref()) })
        })
        .collect();
    outs.into_iter().collect()
}

fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    let m = p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_else(|| "unknown".into());
    format!("panic: {}", m.chars().take(300).collect::<String>())
}

/// A page could not be read: the conversion fails, no document is made without it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageFailure {
    /// Page index, from 0.
    pub page: u32,
    pub detail: String,
}

impl std::fmt::Display for PageFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "page {}: {}", self.page + 1, self.detail)
    }
}

/// A row of a finished page, as the progress stream shows it: its id in the final document, and
/// `(column key, raw text)` per cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageRow {
    pub id: String,
    pub cells: Vec<(String, String)>,
}

/// A page that left [`Stream::push`].
pub struct FinishedPage<T> {
    pub i: u32,
    /// What the caller's `finish` made of the page image.
    pub output: T,
    /// The columns of the first table with rows on this page, as far as they are known: when a
    /// table with no header runs on, its roles and keys are decided from all of its pages at the end.
    pub columns: Vec<Column>,
    /// The page's rows, with the ids they have in the final document.
    pub rows: Vec<PageRow>,
    /// Cells on this page already in doubt: number readers that disagree, text read unclearly.
    /// A progress figure only. The document-level checks run at the end, and can add more.
    pub doubts: u32,
}

/// Rulings of the same table on two pages, on the route for tables with equal roles: how far apart
/// each may be, as a share of the table's width, measured from the table's own left edge. Loose,
/// since this route also takes scans and photos, and it asks for equal roles besides.
const SAME_WIDTHS: f32 = 0.03;
/// On the route for tables with no header whose roles differ: how far apart each ruling may be on
/// the page, as a share of the table's width. Text-layer pages come from one program, so their
/// rulings differ by rounding only.
const SAME_PLACE: f32 = 0.01;
/// With fewer columns on that route, too few rulings are left to compare.
const MIN_COLUMNS_ACROSS_PAGES: usize = 4;
/// A heading the app does not know takes at most this many rows.
const MAX_HEADING_ROWS: usize = 2;

/// Each ruling's distance from the table's left edge, as a share of the width.
fn column_shares(xs: &[u32]) -> Option<Vec<f32>> {
    let (first, last) = (*xs.first()?, *xs.last()?);
    let width = last.checked_sub(first).filter(|w| *w > 0)? as f32;
    Some(xs.iter().map(|x| x.saturating_sub(first) as f32 / width).collect())
}

fn same_widths(a: &PTable, b: &PTable) -> bool {
    match (column_shares(&a.xs), column_shares(&b.xs)) {
        (Some(x), Some(y)) => x.len() == y.len() && x.iter().zip(&y).all(|(p, q)| (p - q).abs() <= SAME_WIDTHS),
        _ => false,
    }
}

/// The same rulings at the same place on the page, whatever the resolution of each page.
fn same_place(a: &PTable, b: &PTable) -> bool {
    let inches = |t: &PTable| -> Vec<f32> { t.xs.iter().map(|x| *x as f32 / t.dpi.max(1) as f32).collect() };
    let (x, y) = (inches(a), inches(b));
    let width = x.last().zip(x.first()).map_or(0.0, |(l, f)| l - f);
    x.len() == y.len() && x.iter().zip(&y).all(|(p, q)| (p - q).abs() <= SAME_PLACE * width)
}

/// Printed headers that differ: another table. OCR may misread a header on one page, a text layer
/// does not.
fn different_headers(a: &PTable, b: &PTable) -> bool {
    let exact = a.text_layer && b.text_layer;
    a.headers.iter().zip(&b.headers).any(|(x, y)| matches!((x, y), (Some(x), Some(y)) if !same_header(x, y, exact)))
}

/// A number, an integer or a date: what a row of words does not hold.
fn reads_as_number(s: &str) -> bool {
    parse_amount(s, CurrencyRules { decimals: 6 }).is_ok()
        || numparse::parse_int(s).is_some()
        || (s.contains(['/', '-']) && numparse::parse_date(s, true).is_ok())
}

/// Rows at the top of a text-layer segment with no recognised header that hold words and no number
/// in at least half of their cells: a printed heading the app does not know, if the table turns out
/// to hold money under it.
fn heading_rows(t: &PTable) -> usize {
    if !decided_at_the_end(t) {
        return 0;
    }
    let is_heading = |cells: &[PCell]| {
        let filled: Vec<&str> = cells.iter().map(|c| c.raw.trim()).filter(|s| !s.is_empty()).collect();
        !filled.is_empty() && filled.len() * 2 >= cells.len() && !filled.iter().any(|s| reads_as_number(s))
    };
    let n = t.rows.iter().take(MAX_HEADING_ROWS).take_while(|(k, c)| *k == RowKind::Data && is_heading(c)).count();
    if n == t.rows.len() { 0 } else { n }
}

fn heading_text(t: &PTable) -> Vec<Vec<&str>> {
    t.rows[..heading_rows(t)].iter().map(|(_, cells)| cells.iter().map(|c| c.raw.trim()).collect()).collect()
}

/// A text-layer segment with no recognised header: the page's profile of its columns is only a first
/// guess, since cells read the same whatever the role is.
fn decided_at_the_end(t: &PTable) -> bool {
    t.text_layer && t.headers.iter().all(Option::is_none)
}

/// The first and last number of a column that counts up by one in every row of its segment. Small
/// whole numbers in any other order profile as a serial too, and those say nothing here.
fn serial_run(t: &PTable, col: usize) -> Option<(u64, u64)> {
    let cells = t.rows[heading_rows(t)..].iter().filter(|(k, _)| *k == RowKind::Data).map(|(_, c)| c[col].raw.trim()).filter(|s| !s.is_empty());
    let values: Vec<u64> = cells.map(|s| numparse::parse_int(s).map(|(v, _)| v)).collect::<Option<_>>()?;
    let counts_up = values.len() >= 2 && values.windows(2).all(|w| w[0].checked_add(1) == Some(w[1]));
    if counts_up { Some((values[0], values[values.len() - 1])) } else { None }
}

/// The evidence for one table when the roles differ: nothing short of all of it is enough.
fn continues_across_pages(prev: &PTable, s: &PTable) -> bool {
    let n = s.roles.len();
    // Roles of a column with nothing in it on one of the pages are no evidence either way.
    let compared = prev.roles.iter().zip(&s.roles).filter(|(a, b)| **a != Role::Other && **b != Role::Other);
    let (mut seen, mut agree) = (0, 0);
    for (a, b) in compared {
        seen += 1;
        agree += usize::from(a == b);
    }
    let starts_again = (0..n)
        .filter(|&c| prev.roles[c] == Role::Serial && s.roles[c] == Role::Serial)
        .any(|c| matches!((serial_run(prev, c), serial_run(s, c)), (Some((_, last)), Some((first, _))) if first <= last));
    decided_at_the_end(prev)
        && decided_at_the_end(s)
        && s.page == prev.page + 1
        && prev.total_row.is_none()
        && n >= MIN_COLUMNS_ACROSS_PAGES
        && same_place(prev, s)
        && agree * 2 > seen
        && !starts_again
}

/// Whether segment `s` continues the table whose first segment is `first` and last is `prev`.
/// Decided from these segments alone, so that a table comes out the same however pages are batched.
fn continues(prev: &PTable, first: &PTable, s: &PTable) -> bool {
    if prev.page >= s.page || prev.roles.len() != s.roles.len() || prev.rtl != s.rtl || !same_widths(prev, s) || different_headers(prev, s) {
        return false;
    }
    // A heading of its own starts another table; the same heading again is the same table.
    let own = heading_text(s);
    if !own.is_empty() && own != heading_text(first) {
        return false;
    }
    prev.roles == s.roles || continues_across_pages(prev, s)
}

/// What a whole table's columns turned out to be.
struct Decided {
    roles: Vec<Role>,
    headers: Vec<Option<String>>,
    /// Per segment: rows at its top that were its heading, not data.
    heading: Vec<usize>,
}

/// One role per column from the cells of all pages, by the same profile that looks at one page.
/// `heading[i]` rows of segment `i` are not the column's cells.
fn roles_of_all_pages(group: &[PTable], heading: &[usize]) -> Vec<Role> {
    (0..group[0].roles.len())
        .map(|c| {
            let raws: Vec<String> = group.iter().zip(heading).flat_map(|(s, h)| s.rows[*h..].iter().map(move |(_, cells)| cells[c].raw.clone())).collect();
            profile_role(&raws)
        })
        .collect()
}

fn decide_columns(group: &[PTable]) -> Decided {
    let same = |g: &PTable| Decided { roles: g.roles.clone(), headers: g.headers.clone(), heading: vec![0; group.len()] };
    if group.len() < 2 || !group.iter().all(decided_at_the_end) {
        return same(&group[0]);
    }
    let unanimous = group.windows(2).all(|w| w[0].roles == w[1].roles);
    let heading: Vec<usize> = group.iter().map(heading_rows).collect();
    if unanimous && heading.iter().all(|h| *h == 0) {
        return same(&group[0]);
    }
    let roles = roles_of_all_pages(group, &heading);
    if !roles.iter().any(|r| r.is_money()) {
        // No money under it: rows of words are the table's own rows.
        let none = vec![0; group.len()];
        if unanimous {
            return same(&group[0]);
        }
        return Decided { roles: roles_of_all_pages(group, &none), headers: group[0].headers.clone(), heading: none };
    }
    let headers = (0..roles.len())
        .map(|c| {
            let words: Vec<&str> = group[0].rows[..heading[0]].iter().map(|(_, cells)| cells[c].raw.trim()).filter(|s| !s.is_empty()).collect();
            (!words.is_empty()).then(|| words.join(" "))
        })
        .collect();
    Decided { roles, headers, heading }
}

/// A column some page read as one type and the whole table as another, when that takes its cells
/// out of checks they had: one open warning. Cells that become money need none, since the number
/// check flags each one that is not a number.
fn mixed_column_flags(group: &[PTable], heading: &[usize], table_id: &str, columns: &[Column]) -> Vec<Flag> {
    let mut flags = Vec::new();
    if group.len() < 2 || !group.iter().all(decided_at_the_end) {
        return flags;
    }
    for (c, col) in columns.iter().enumerate() {
        let lost =
            |p: Role| (p.is_money() && !col.role.is_money()) || (matches!(p, Role::Serial | Role::Date) && matches!(col.role, Role::Details | Role::Other));
        let ink = |s: &PTable| s.rows.iter().filter(|(_, cells)| cells[c].reads.iter().any(|r| r.reader == "text-layer-ink")).count();
        let inked = if col.role == Role::Other { 0 } else { group.iter().map(ink).sum::<usize>() };
        // What its page says without the heading: one word can make a page's serials look like money.
        let on_its_page = |s: &PTable, h: usize| profile_role(&s.rows[h..].iter().map(|(_, cells)| cells[c].raw.clone()).collect::<Vec<_>>());
        let differs = |s: &PTable, h: usize| {
            let role = on_its_page(s, h);
            role != col.role && (lost(role) || (inked >= 2 && ink(s) > 0))
        };
        let pages: Vec<&PTable> = group.iter().zip(heading).filter(|(s, h)| differs(s, **h)).map(|(s, _)| s).collect();
        let Some(first) = pages.first() else { continue };
        let list = pages.iter().map(|s| (s.page + 1).to_string()).collect::<Vec<_>>().join(", ");
        let crop = CropRef { page: first.page, bbox: first.bbox, sha256: None };
        flags.push(
            Flag::new("pipeline", "pipe_column_mixed")
                .on_table(table_id)
                .arg("col", &col.key)
                .arg("column", model::walk::header(col, model::Lang::Ar))
                .arg("pages", list)
                .crop(Some(&crop))
                .warn(),
        );
    }
    flags
}

/// The table the next page's first segment may continue. What the progress stream needs of it: its
/// columns and how many rows it has, so that a row shows under its final id.
struct OpenTable {
    columns: Vec<Column>,
    rows: usize,
}

/// What a document keeps of its finished pages: no page images.
#[derive(Default)]
struct Collected {
    pages: Vec<Page>,
    segments: Vec<PTable>,
    /// Per segment: it starts a table, rather than continuing the one before it.
    starts: Vec<bool>,
    /// The first segment of the table open now.
    open_from: usize,
    flags: Vec<Flag>,
    blocks: Vec<model::Block>,
    fields: Vec<model::Field>,
    open: Option<OpenTable>,
}

impl Collected {
    /// Add the next page, in page order. Returns its rows under their final ids.
    fn add<T>(&mut self, d: Done<T>) -> FinishedPage<T> {
        let i = d.page.i;
        let doubts = doubts_on(&d.tables);
        let (mut columns, mut rows): (Option<Vec<Column>>, Vec<PageRow>) = (None, Vec::new());
        let before = self.segments.len();
        for (k, s) in d.tables.iter().enumerate() {
            // A later table on this page follows one on the same page: never a continuation.
            let more = k == 0 && self.segments.last().is_some_and(|prev| continues(prev, &self.segments[self.open_from], s));
            self.starts.push(!more);
            let mut open = match self.open.take() {
                Some(o) if more => o,
                _ => {
                    self.open_from = before + k;
                    let keys = col_keys(&s.roles);
                    let columns = s
                        .roles
                        .iter()
                        .zip(&keys)
                        .zip(&s.headers)
                        .map(|((r, k), h)| Column { key: k.clone(), role: *r, cur: None, header: h.clone() })
                        .collect();
                    OpenTable { columns, rows: 0 }
                }
            };
            if !s.rows.is_empty() && columns.is_none() {
                columns = Some(open.columns.clone());
            }
            for (_, cells) in &s.rows {
                let cells = cells.iter().zip(&open.columns).map(|(c, k)| (k.key.clone(), c.raw.clone())).collect();
                rows.push(PageRow { id: format!("r{}", open.rows), cells });
                open.rows += 1;
            }
            self.open = Some(open);
        }
        self.pages.push(d.page);
        self.flags.extend(d.flags);
        self.flags.extend(d.text_flags);
        self.blocks.extend(d.blocks);
        for f in d.fields {
            if !self.fields.iter().any(|x: &model::Field| x.key == f.key) {
                self.fields.push(f);
            }
        }
        self.segments.extend(d.tables);
        FinishedPage { i, output: d.output, columns: columns.unwrap_or_default(), rows, doubts }
    }

    /// The document from every page added. Page images are not needed here.
    fn finish(self, opts: &Options) -> Document {
        let Collected { pages, segments, starts, open_from: _, mut flags, mut blocks, fields, open: _ } = self;
        let mut doc = Document::new(opts.source.clone(), opts.mode);
        doc.pages = pages;
        // Segments that continue a table, as `add` decided (a statement over several pages).
        let mut merged: Vec<Vec<PTable>> = Vec::new();
        for (s, starts) in segments.into_iter().zip(starts) {
            match merged.last_mut() {
                Some(g) if !starts => g.push(s),
                _ => merged.push(vec![s]),
            }
        }
        let mut readers: Vec<String> = Vec::new();
        for (ti, group) in merged.into_iter().enumerate() {
            let Decided { roles, headers, heading } = decide_columns(&group);
            let keys = col_keys(&roles);
            let rtl = group[0].rtl;
            let first_money = roles.iter().position(|r| *r == Role::Amount).or_else(|| roles.iter().position(|r| r.is_money()));
            let columns = columns_of(&roles, &keys, &headers);
            flags.extend(mixed_column_flags(&group, &heading, &format!("t{ti}"), &columns));
            // A row's id counts the rows above it, a heading's too: the progress stream gave it
            // before the table's heading was known.
            let mut next_row = 0;
            let last = group.len() - 1;
            let mut rows = Vec::new();
            let mut printed_total = None;
            let mut opening = None;
            let mut unseen: Vec<(String, String)> = Vec::new();
            for (si, seg) in group.into_iter().enumerate() {
                if si == 0 {
                    opening = seg.opening.clone();
                }
                if si == last {
                    let amount = |i: usize| first_money.map(|c| (seg.rows[i].1[c].raw.clone(), seg.rows[i].1[c].bbox));
                    printed_total = seg.total_row.and_then(amount).map(|t| (t, seg.page));
                }
                blocks.push(model::Block {
                    page: seg.page,
                    kind: model::BlockKind::Table,
                    text: String::new(),
                    bbox: Some(seg.bbox),
                    align: model::BlockAlign::Start,
                    table: Some(format!("t{ti}")),
                    crop_ref: Some(CropRef { page: seg.page, bbox: seg.bbox, sha256: None }),
                });
                for (ri, (kind, cells)) in seg.rows.into_iter().enumerate() {
                    let id = format!("r{next_row}");
                    next_row += 1;
                    if ri < heading[si] {
                        continue;
                    }
                    let cells = cells
                        .into_iter()
                        .zip(keys.iter().zip(&roles))
                        .map(|(mut c, (k, role))| {
                            // On its page no reader was asked about this ink: that column was text.
                            if seg.text_layer && c.ink && c.reads.is_empty() && (role.is_money() || *role == Role::Other) {
                                c.reads.push(Read { reader: "text-layer-ink".into(), raw: String::new(), p_min: 0.0, alts: vec![] });
                            }
                            for r in &c.reads {
                                if !readers.contains(&r.reader) {
                                    readers.push(r.reader.clone());
                                }
                            }
                            if c.unseen {
                                unseen.push((id.clone(), k.clone()));
                            }
                            Cell {
                                col: k.clone(),
                                raw: c.raw,
                                value: None,
                                crop_ref: Some(CropRef { page: seg.page, bbox: c.bbox, sha256: None }),
                                reads: c.reads,
                                fix: None,
                            }
                        })
                        .collect();
                    rows.push(Row { id, page: seg.page, kind, cells });
                }
            }
            let total_col = first_money.map(|i| keys[i].clone());
            let mk_total = |(raw, bbox): (String, [u32; 4]), page: u32, col: Option<String>| -> PrintedTotal {
                let a = parse_amount(&raw, CurrencyRules { decimals: 6 }).ok();
                PrintedTotal {
                    minor: a.as_ref().map(|a| a.money.minor_string()),
                    scale: a.as_ref().map_or(0, |a| a.money.scale),
                    raw,
                    col,
                    crop_ref: Some(CropRef { page, bbox, sha256: None }),
                }
            };
            let first_page = rows.first().map_or(0, |r| r.page);
            let shape = if roles.contains(&Role::Balance) {
                Shape::Balance
            } else if printed_total.is_some() {
                Shape::TotalsOnly
            } else {
                Shape::NoTotal
            };
            let printed_total = printed_total.map(|(t, page)| mk_total(t, page, total_col.clone()));
            if let Some(p) = &printed_total
                && parse_amount(&p.raw, CurrencyRules { decimals: 6 }).is_ok_and(|a| !a.issues.is_empty())
            {
                flags.push(Flag::new("pipeline", "pipe_total_issue").on_table(&format!("t{ti}")).arg("raw", &p.raw).crop(p.crop_ref.as_ref()));
            }
            let opening_balance = opening.map(|o| mk_total(o, first_page, keys.get(roles.iter().position(|r| *r == Role::Balance).unwrap_or(0)).cloned()));
            let mut table = Table {
                id: format!("t{ti}"),
                shape,
                dir: if rtl { Dir::Rtl } else { Dir::Ltr },
                mirrored: false,
                columns,
                rows,
                printed_total,
                opening_balance,
                ..Default::default()
            };
            // Typed values.
            for (ci, col) in table.columns.clone().iter().enumerate() {
                let dmy = column_dmy(table.rows.iter().filter_map(|r| r.cells.get(ci)).map(|c| c.raw.as_str()));
                for r in &mut table.rows {
                    if let Some(c) = r.cells.get_mut(ci) {
                        c.value = parse_value(col.role, &c.raw, col.cur.as_deref(), dmy);
                    }
                }
            }
            // Text the OCR is unsure of is flagged with its crop, never guessed (warn: it cannot
            // change a number).
            for r in &table.rows {
                for (c, col) in r.cells.iter().zip(&table.columns) {
                    if matches!(col.role, Role::Details | Role::Other)
                        && let Some(rd) = c.reads.first()
                        && rd.reader != "text-layer"
                        && !c.raw.trim().is_empty()
                        && rd.p_min < TAU_TEXT
                    {
                        let at = model::CellRef::new(&table.id, &r.id, &c.col);
                        flags.push(Flag::new("pipeline", "pipe_text_unclear").at(&at).crop(c.crop_ref.as_ref()).arg("raw", &c.raw).warn());
                    }
                }
            }
            if opts.mode == Mode::Accurate {
                flags.extend(second_read_flags(&table, &unseen));
            }
            doc.tables.push(table);
        }
        let rtl = doc.tables.first().map_or_else(
            || {
                blocks.iter().filter(|b| b.text.chars().any(|c| ('\u{0621}'..='\u{064A}').contains(&c))).count() * 2
                    >= blocks.iter().filter(|b| !b.text.is_empty()).count()
            },
            |t| t.dir == Dir::Rtl,
        );
        crate::blocks::sort_blocks(&mut blocks, rtl);
        doc.blocks = blocks;
        doc.fields = fields;
        doc.readers = readers.into_iter().map(|id| model::ReaderInfo { id, sha256: None }).collect();
        if matches!(opts.source.kind, SourceKind::Text) && doc.pages.iter().any(|p| p.text_order.as_ref().is_some_and(|t| t.fallback_ocr)) {
            doc.source.kind = SourceKind::Scan;
        }
        for (i, f) in flags.iter_mut().enumerate() {
            f.id = format!("p{i}");
        }
        doc.flags = flags;
        revalidate(&mut doc);
        doc
    }
}

/// Cells of a page already known to be in doubt (see [`FinishedPage::doubts`]).
fn doubts_on(tables: &[PTable]) -> u32 {
    let digits = |s: &str| -> String { s.chars().filter_map(numparse::digit_value).map(|(d, _)| char::from(b'0' + d)).collect() };
    let mut n = 0;
    for t in tables {
        for (_, cells) in &t.rows {
            for (c, role) in cells.iter().zip(&t.roles) {
                let Some(first) = c.reads.first() else { continue };
                let doubt = if crate::harvest::numeric(*role) {
                    c.reads[1..].iter().any(|r| digits(&r.raw) != digits(&first.raw))
                } else {
                    first.reader != "text-layer" && !c.raw.trim().is_empty() && first.p_min < TAU_TEXT
                };
                n += u32::from(doubt);
            }
        }
    }
    n
}

/// [`convert`], then method 3 (`harvest`): same-page templates give flagged numbers a
/// third read and, when it sides with reader B, a suggestion (never applied). In high
/// accuracy they read the other numeric cells too, and can add a flag.
pub fn convert_with(pages: &[PageData], opts: &Options, harvest: bool) -> (Document, Vec<GrayImage>, crate::harvest::HarvestStats) {
    let done = run_pages(pages, opts.mode, false, &|image| image).unwrap_or_else(|e| panic!("{e}"));
    let mut collected = Collected::default();
    let images: Vec<GrayImage> = done.into_iter().map(|d| collected.add(d).output).collect();
    let mut doc = collected.finish(opts);
    let st = match (harvest, opts.mode) {
        (false, _) => Default::default(),
        (true, Mode::Accurate) => crate::harvest::apply_accurate(&mut doc, &images),
        (true, _) => crate::harvest::apply(&mut doc, &images),
    };
    (doc, images, st)
}

/// A long document, page batches at a time: only the batch being read is in memory. Give it every
/// page, in order, then [`Stream::finish`]. The document is the one [`convert`] makes from the same
/// pages, whatever the batches were (`crates/pdf/tests/batches.rs`).
pub struct Stream {
    mode: Mode,
    collected: Collected,
    kept: crate::harvest::KeptCrops,
}

impl Stream {
    pub fn new(mode: Mode) -> Self {
        Self { mode, collected: Collected::default(), kept: Default::default() }
    }

    /// Read the next pages. `finish` receives each page's final image, on the page's own thread;
    /// no image stays here. A failed page fails the whole call: there is no document without it.
    pub fn push<T: Send>(&mut self, pages: &[PageData], finish: &(dyn Fn(GrayImage) -> T + Sync)) -> Result<Vec<FinishedPage<T>>, PageFailure> {
        let next = self.collected.pages.len() as u32;
        if let Some((k, p)) = pages.iter().enumerate().find(|(k, p)| p.i != next + *k as u32) {
            return Err(PageFailure { page: next + k as u32, detail: format!("page {} came in its place", p.i + 1) });
        }
        let done = run_pages(pages, self.mode, true, finish)?;
        Ok(done
            .into_iter()
            .map(|mut d| {
                if let Some(crops) = d.crops.take() {
                    self.kept.add(d.page.i, crops);
                }
                self.collected.add(d)
            })
            .collect())
    }

    /// How many pages joined the document so far.
    pub fn pages(&self) -> u32 {
        self.collected.pages.len() as u32
    }

    /// The document, with the checks and the harvest run.
    pub fn finish(self, opts: &Options) -> (Document, crate::harvest::HarvestStats) {
        let t = std::time::Instant::now();
        let mut doc = self.collected.finish(opts);
        let assembled = t.elapsed().as_millis();
        let mut kept = self.kept;
        let st = crate::harvest::apply_from(&mut doc, &mut kept, self.mode == Mode::Accurate);
        if std::env::var_os("INSTACONVERT_PROFILE").is_some() {
            eprintln!("profile document: assemble+checks {assembled} ms, harvest {st:?}");
        }
        (doc, st)
    }
}

#[cfg(test)]
mod across_pages_tests {
    use super::*;

    fn cell(raw: &str, bbox: [u32; 4]) -> PCell {
        PCell { raw: raw.into(), reads: vec![], bbox, unseen: false, ink: false }
    }

    fn page_out(text_layer: bool, header: Option<&str>) -> PageOut {
        let text = crate::blocks::PageText { blocks: vec![], words: vec![], fields: vec![], flags: vec![], any_text: false };
        let table = PTable {
            page: 0,
            bbox: [0, 0, 100, 100],
            rtl: true,
            roles: vec![Role::Details],
            headers: vec![header.map(String::from)],
            header_words: vec![],
            rows: vec![(RowKind::Data, vec![cell("1,250.00", [10, 10, 40, 20])])],
            total_row: None,
            opening: None,
            xs: vec![0, 100],
            dpi: 150,
            text_layer,
        };
        PageOut { text, page: Page::default(), tables: vec![table], flags: vec![], image: GrayImage::from_pixel(100, 100, image::Luma([255])) }
    }

    /// High accuracy reads every number again after the page image is gone, and on this page the
    /// cell's column is text: its pixels are kept only because the table's pages may change that.
    #[test]
    fn high_accuracy_keeps_the_pixels_of_a_column_that_may_become_numbers() {
        let keeps = |o: &PageOut| crops_to_keep(o, Mode::Accurate).is_some_and(|c| c.contains_key(&[10, 10, 40, 20]));
        assert!(keeps(&page_out(true, None)));
        assert!(!keeps(&page_out(true, Some("Details"))), "its role came from its header");
        assert!(!keeps(&page_out(false, None)), "a scan's roles do not change");
    }
}

#[cfg(test)]
mod orientation_tests {
    use super::*;

    #[test]
    fn only_a_page_that_read_far_too_little_is_retried() {
        assert!(!read_too_little(0, MIN_GLYPHS - 1), "almost nothing on the page");
        assert!(read_too_little(0, MIN_GLYPHS));
        assert!(read_too_little(100, 1000));
        assert!(!read_too_little(250, 1000));
        assert!(!read_too_little(800, 1000));
    }

    #[test]
    fn a_turn_must_read_at_least_twice_as_much() {
        assert_eq!(better_turn(121, &[(270, 2274), (90, 608), (180, 146)]), Some((270, 2274)));
        assert_eq!(better_turn(100, &[(270, 150), (90, 199), (180, 10)]), None, "not twice as sure");
        assert_eq!(better_turn(0, &[(270, 5), (90, 3), (180, 0)]), None, "too little to mean anything");
        assert_eq!(better_turn(10, &[]), None);
    }
}
