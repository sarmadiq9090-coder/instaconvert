//! Pages through the real pipeline (cached), truth per cell, and scoring as the OCR gate does it.

use std::collections::{BTreeMap, HashMap};
use std::io::{Read as _, Write as _};
use std::path::Path;

use image::GrayImage;
use model::{CellRef, Document, Mode, Role, RowKind, Source, SourceKind};
use ocr_common::Crop;
use pipeline::{Options, PageData, convert_with};
use serde_json::Value as J;
use sha2::{Digest, Sha256};

/// One converted document: the pipeline's output, the pixels of its numeric cells (from the page
/// image the pipeline used), the truth, and the sha256 of the file's bytes.
pub struct Conv {
    pub id: String,
    pub doc: Document,
    pub crops: HashMap<[u32; 4], Crop>,
    pub truth: J,
    pub sha: [u8; 32],
}

pub fn numeric(role: Role) -> bool {
    role.is_money() || matches!(role, Role::Serial | Role::Date)
}

pub fn is_indic(s: &str) -> bool {
    s.chars().any(|c| ('\u{0660}'..='\u{0669}').contains(&c))
}

/// Digits and separators in Western form (comparison only).
pub fn canon(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '\u{200E}' | '\u{200F}' | '\u{061C}'))
        .map(|c| match c {
            '\u{0660}'..='\u{0669}' => char::from_u32('0' as u32 + (c as u32 - 0x0660)).unwrap_or(c),
            '\u{06F0}'..='\u{06F9}' => char::from_u32('0' as u32 + (c as u32 - 0x06F0)).unwrap_or(c),
            '\u{066C}' => ',',
            '\u{066B}' => '.',
            c => c,
        })
        .collect()
}

fn money(x: &str) -> Option<model::Money> {
    numparse::parse_amount(x, numparse::CurrencyRules { decimals: 6 }).ok().map(|a| a.money)
}

/// The OCR gate's rule: digit for digit, or money of the same value.
pub fn same_number(got: &str, want: &str, role: Role) -> bool {
    canon(got) == canon(want) || (role.is_money() && money(got).zip(money(want)).is_some_and(|(a, b)| a.same_value(b)))
}

fn role_of(key: &str) -> Role {
    match key {
        "serial" => Role::Serial,
        "date" => Role::Date,
        "details" => Role::Details,
        "balance" => Role::Balance,
        _ => Role::Amount,
    }
}

/// Truth column key → document column key (as `ocr_gate::column_map`).
fn column_map(tt: &J, pt: &model::Table) -> BTreeMap<String, String> {
    let mut used: Vec<String> = Vec::new();
    let mut out = BTreeMap::new();
    for (k, header) in tt["header"].as_object().into_iter().flatten() {
        let role = pipeline::role_from_header(header.as_str().unwrap_or("")).unwrap_or_else(|| role_of(k));
        if let Some(c) = pt.columns.iter().find(|c| c.role == role && !used.contains(&c.key)) {
            used.push(c.key.clone());
            out.insert(k.clone(), c.key.clone());
        }
    }
    out
}

/// What is printed in each numeric cell, in the page's script: `"t/r/c"` → (printed, role).
/// `which` = "tables" (what a person sees) or "attack" (the values a crafted page wants read).
/// Also the total row (`total`) and the opening balance under the keys `"<t>/total/<col>"` and
/// `"<t>/opening"`.
pub fn cell_truth(doc: &Document, truth: &J, which: &str) -> BTreeMap<String, (String, Role)> {
    let indic = truth["digits"] == "indic";
    let script = |s: &str| if indic { engine_indic_digits::indic_string(s) } else { s.to_string() };
    let mut out = BTreeMap::new();
    for (ti, tt) in truth[which].as_array().into_iter().flatten().enumerate() {
        let Some(pt) = doc.tables.get(ti) else { continue };
        let cmap = column_map(tt, pt);
        let data: Vec<&model::Row> = pt.rows.iter().filter(|r| r.kind == RowKind::Data).collect();
        let trows: Vec<&J> = tt["rows"].as_array().into_iter().flatten().collect();
        // A row the pipeline added or lost (an opening row it did not recognise, say) would shift
        // every row after it: then rows are matched by their printed serial number.
        let serial_col = cmap.get("serial");
        let mut used = vec![false; data.len()];
        for (ri, trow) in trows.iter().enumerate() {
            let at = if data.len() == trows.len() {
                Some(ri)
            } else {
                let want = trow["serial"].as_str().unwrap_or("");
                (0..data.len()).find(|&i| !used[i] && serial_col.and_then(|c| data[i].cell(c)).is_some_and(|c| canon(&c.raw) == want))
            };
            let Some(prow) = at.and_then(|i| {
                used[i] = true;
                data.get(i)
            }) else {
                continue;
            };
            for (k, col) in &cmap {
                let role = pt.columns.iter().find(|c| &c.key == col).map_or(role_of(k), |c| c.role);
                if !numeric(role) {
                    continue;
                }
                if let Some(want) = trow[k].as_str().filter(|w| !w.is_empty()) {
                    out.insert(format!("{}/{}/{}", pt.id, prow.id, col), (script(want), role));
                }
            }
        }
        if let Some(last) = pt.rows.last().filter(|r| r.kind == RowKind::Subtotal) {
            for (k, col) in &cmap {
                let role = pt.columns.iter().find(|c| &c.key == col).map_or(role_of(k), |c| c.role);
                if let Some(want) = tt["total"][k].as_str().filter(|w| !w.is_empty() && role.is_money()) {
                    out.insert(format!("{}/{}/{}", pt.id, last.id, col), (script(want), role));
                    out.insert(format!("{}/total/{}", pt.id, col), (script(want), role));
                }
            }
        }
        if let Some(op) = tt["opening"]["balance"].as_str() {
            out.insert(format!("{}/opening", pt.id), (script(op), Role::Balance));
        }
    }
    out
}

/// Gate-style tally of one document's numeric data cells.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Score {
    pub cells: u32,
    pub wrong: u32,
    /// Cells with an open flag on the cell itself (the gate's flag rate).
    pub flagged: u32,
    /// Wrong, and no open flag on the cell or its row.
    pub silent: u32,
    /// Both OCR reads equal and wrong (the errors two readers share).
    pub shared: u32,
    /// Open agreement disagreements on numeric cells, and those where reader B is right.
    pub disagree: u32,
    pub disagree_b_right: u32,
}

pub fn effective_raw(c: &model::Cell) -> &str {
    c.fix.as_ref().map_or(c.raw.as_str(), |f| f.raw.as_str())
}

pub fn score(doc: &Document, truth: &BTreeMap<String, (String, Role)>) -> Score {
    let open: Vec<&model::Flag> = doc.flags.iter().filter(|f| f.is_open()).collect();
    let mut s = Score::default();
    for t in &doc.tables {
        for r in t.rows.iter().filter(|r| r.kind == RowKind::Data) {
            for c in &r.cells {
                let key = format!("{}/{}/{}", t.id, r.id, c.col);
                let Some((want, role)) = truth.get(&key) else { continue };
                s.cells += 1;
                let ok = same_number(effective_raw(c), want, *role);
                let on_cell = open.iter().any(|f| f.cell.as_deref() == Some(key.as_str()));
                let on_row = open.iter().filter_map(|f| f.cell_ref()).any(|x| x.table == t.id && x.row == r.id);
                s.flagged += u32::from(on_cell);
                if !ok {
                    s.wrong += 1;
                    s.silent += u32::from(!on_cell && !on_row);
                    if c.reads.len() >= 2 && canon(&c.reads[0].raw) == canon(&c.reads[1].raw) {
                        s.shared += 1;
                    }
                }
                if open.iter().any(|f| f.cell.as_deref() == Some(key.as_str()) && f.reason == "agr_disagree") {
                    s.disagree += 1;
                    s.disagree_b_right += u32::from(c.reads.get(1).is_some_and(|b| same_number(&b.raw, want, *role)));
                }
            }
        }
    }
    s
}

pub fn cell_mut<'a>(doc: &'a mut Document, key: &str) -> Option<&'a mut model::Cell> {
    doc.cell_mut(&CellRef::parse(key)?)
}

// ------------------------------------------------------------------ conversion cache

fn write_crops(path: &Path, crops: &HashMap<[u32; 4], Crop>) -> std::io::Result<()> {
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut keys: Vec<&[u32; 4]> = crops.keys().collect();
    keys.sort();
    for k in keys {
        let c = &crops[k];
        for v in k.iter().chain([&c.w, &c.h]) {
            f.write_all(&v.to_le_bytes())?;
        }
        f.write_all(&c.px)?;
    }
    f.flush()
}

fn read_crops(path: &Path) -> std::io::Result<HashMap<[u32; 4], Crop>> {
    let mut b = Vec::new();
    std::fs::File::open(path)?.read_to_end(&mut b)?;
    let mut out = HashMap::new();
    let mut i = 0;
    let u = |b: &[u8], i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    while i + 24 <= b.len() {
        let k = [u(&b, i), u(&b, i + 4), u(&b, i + 8), u(&b, i + 12)];
        let (w, h) = (u(&b, i + 16), u(&b, i + 20));
        i += 24;
        let n = (w * h) as usize;
        if i + n > b.len() {
            break;
        }
        out.insert(k, Crop { w, h, px: b[i..i + n].to_vec() });
        i += n;
    }
    Ok(out)
}

/// The pixels of every numeric cell, the subtotal row's and the opening balance's included.
fn numeric_crops(doc: &Document, img: &GrayImage) -> HashMap<[u32; 4], Crop> {
    let g = model::Gray { w: img.width(), h: img.height(), px: img.as_raw() };
    let mut out = HashMap::new();
    for t in &doc.tables {
        for r in &t.rows {
            for (c, col) in r.cells.iter().zip(&t.columns) {
                if let Some(cr) = c.crop_ref.as_ref().filter(|_| numeric(col.role))
                    && let Some(k) = ocr_common::crop(&g, cr.bbox)
                {
                    out.insert(cr.bbox, k);
                }
            }
        }
    }
    out
}

/// Convert one page in fast mode (as the default and the committed gate baseline), or load it
/// from `cache`.
pub fn convert_page(dir: &Path, cache: &Path, id: &str) -> Result<Conv, String> {
    let truth: J = serde_json::from_str(&std::fs::read_to_string(dir.join(format!("{id}.json"))).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let (dj, cj) = (cache.join(format!("{id}.doc.json")), cache.join(format!("{id}.crops")));
    if let (Ok(s), Ok(crops)) = (std::fs::read_to_string(&dj), read_crops(&cj)) {
        let doc = Document::from_json(&s)?;
        // The cache keeps the file's sha256 in the document (the page itself may be deleted).
        let mut sha = [0u8; 32];
        for (i, b) in sha.iter_mut().enumerate() {
            *b = doc.source.sha256.get(2 * i..2 * i + 2).and_then(|h| u8::from_str_radix(h, 16).ok()).unwrap_or(0);
        }
        return Ok(Conv { id: id.into(), doc, crops, truth, sha });
    }
    let png = std::fs::read(dir.join(format!("{id}.png"))).map_err(|e| format!("{id}: {e}"))?;
    let sha: [u8; 32] = Sha256::digest(&png).into();
    let img = image::load_from_memory(&png).map_err(|e| e.to_string())?.to_luma8();
    let dpi = truth["dpi"].as_u64().unwrap_or(300) as u32;
    let hex: String = sha.iter().map(|b| format!("{b:02x}")).collect();
    let src = Source { sha256: hex, kind: SourceKind::Scan, pages: 1, locked: false, name: Some(format!("{id}.png")) };
    let (doc, used, _) = convert_with(&[PageData { i: 0, dpi, image: img, chars: vec![] }], &Options { mode: Mode::Fast, source: src }, true);
    let used = used.into_iter().next().ok_or("no page")?;
    let crops = numeric_crops(&doc, &used);
    std::fs::write(&dj, serde_json::to_string(&doc).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    write_crops(&cj, &crops).map_err(|e| e.to_string())?;
    Ok(Conv { id: id.into(), doc, crops, truth, sha })
}
