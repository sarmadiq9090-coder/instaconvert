//! Canonical document types. Field names follow ENGINEERING.md §4.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::SCHEMA;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub schema: String,
    pub source: Source,
    pub mode: Mode,
    /// Online provider id when `mode == online`, else `None`.
    #[serde(default)]
    pub provider: Option<String>,
    /// Where page images went: local unless an online provider was used (added in doc@1, optional).
    #[serde(default)]
    pub privacy: Privacy,
    #[serde(default)]
    pub readers: Vec<ReaderInfo>,
    #[serde(default)]
    pub pages: Vec<Page>,
    #[serde(default)]
    pub tables: Vec<Table>,
    #[serde(default)]
    pub flags: Vec<Flag>,
    #[serde(default)]
    pub summary: Summary,
    /// Non-table content (letters, memos, invoices) in reading order. Empty = tables only;
    /// docx/pptx then fall back to the tables. Added in doc@1, optional.
    #[serde(default)]
    pub blocks: Vec<Block>,
    /// Named values found on the page (reference number, invoice totals…). Added in doc@1, optional.
    #[serde(default)]
    pub fields: Vec<Field>,
}

impl Document {
    pub fn new(source: Source, mode: Mode) -> Self {
        Self {
            schema: SCHEMA.to_string(),
            source,
            mode,
            provider: None,
            privacy: Privacy::Local,
            readers: Vec::new(),
            pages: Vec::new(),
            tables: Vec::new(),
            flags: Vec::new(),
            summary: Summary::default(),
            blocks: Vec::new(),
            fields: Vec::new(),
        }
    }

    /// Parse and check the schema id.
    pub fn from_json(s: &str) -> Result<Self, String> {
        let d: Document = serde_json::from_str(s).map_err(|e| e.to_string())?;
        if d.schema != SCHEMA {
            return Err(format!("unsupported schema {:?}", d.schema));
        }
        Ok(d)
    }

    pub fn table(&self, id: &str) -> Option<&Table> {
        self.tables.iter().find(|t| t.id == id)
    }

    /// Resolve a `t0/r17/amount` reference.
    pub fn cell(&self, r: &CellRef) -> Option<&Cell> {
        self.table(&r.table)?.rows.iter().find(|row| row.id == r.row)?.cells.iter().find(|c| c.col == r.col)
    }

    pub fn cell_mut(&mut self, r: &CellRef) -> Option<&mut Cell> {
        self.tables.iter_mut().find(|t| t.id == r.table)?.rows.iter_mut().find(|row| row.id == r.row)?.cells.iter_mut().find(|c| c.col == r.col)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Source {
    pub sha256: String,
    pub kind: SourceKind,
    pub pages: u32,
    #[serde(default)]
    pub locked: bool,
    /// File name only (never the full path: documents may be shared).
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    Text,
    Scan,
    Image,
}

/// Privacy class of the active mode (ENGINEERING §6): the UI pill and privacy text follow it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Privacy {
    /// Nothing left the PC.
    #[default]
    Local,
    /// Sent to a provider that keeps it private under its terms (paid Gemini, Azure).
    Private,
    /// Sent to a provider that may train on it and let humans read it (free Gemini).
    Public,
    /// Chat hand-off: depends on the user's own account settings.
    Depends,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Fast,
    Accurate,
    Online,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReaderInfo {
    pub id: String,
    #[serde(default)]
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Page {
    pub i: u32,
    pub dpi: u32,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    #[serde(default)]
    pub text_order: Option<TextOrder>,
    #[serde(default)]
    pub ms: u64,
    /// Every OCR token or text-layer word on the page (the searchable PDF draws them one by one).
    /// Added in doc@1, optional.
    #[serde(default)]
    pub words: Vec<Word>,
}

/// One word in logical order, with its box in page pixels at the page's dpi.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Word {
    pub text: String,
    pub bbox: [u32; 4],
    /// Written ONLY by `apply_decision` (ref `word/<page>/<index>`). Added in doc@1, optional.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix: Option<Fix>,
}

/// A piece of non-table content, in reading order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    pub page: u32,
    pub kind: BlockKind,
    /// Logical-order text (empty for images and stamps).
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub bbox: Option<[u32; 4]>,
    #[serde(default)]
    pub align: BlockAlign,
    /// For `kind == table`: the id of the table in `Document::tables`.
    #[serde(default)]
    pub table: Option<String>,
    #[serde(default)]
    pub crop_ref: Option<CropRef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockKind {
    Letterhead,
    Heading,
    RefLine,
    Paragraph,
    Signature,
    Stamp,
    Image,
    Table,
    Footer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BlockAlign {
    #[default]
    Start,
    Center,
    End,
    Justify,
}

/// A named value: `ref_no`, `doc_date`, `invoice_no`, `invoice_date`, `subtotal`, `vat`,
/// `vat_rate`, `total`, `words`. `raw` is exactly what was read; `value` is parsed or `None`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Field {
    pub key: String,
    pub raw: String,
    #[serde(default)]
    pub value: Option<Value>,
    #[serde(default)]
    pub crop_ref: Option<CropRef>,
    /// Written ONLY by `apply_decision` (ref `field/<key>`). Added in doc@1, optional.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix: Option<Fix>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextOrder {
    pub score: f32,
    pub fallback_ocr: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    Balance,
    TotalsOnly,
    #[default]
    NoTotal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Dir {
    #[default]
    Rtl,
    Ltr,
}

/// `Default` lets producers write `Table { …, ..Default::default() }` so additive fields never break them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Table {
    pub id: String,
    #[serde(default)]
    pub shape: Shape,
    #[serde(default)]
    pub dir: Dir,
    #[serde(default)]
    pub mirrored: bool,
    pub columns: Vec<Column>,
    #[serde(default)]
    pub rows: Vec<Row>,
    #[serde(default)]
    pub printed_total: Option<PrintedTotal>,
    /// Opening balance for `shape == balance` (row before the first data row).
    #[serde(default)]
    pub opening_balance: Option<PrintedTotal>,
    /// The total written in words, as printed (for the words-vs-figures check). Added in doc@1, optional.
    #[serde(default)]
    pub words: Option<PrintedTotal>,
}

impl Table {
    pub fn column(&self, role: Role) -> Option<&Column> {
        self.columns.iter().find(|c| c.role == role)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Column {
    pub key: String,
    pub role: Role,
    #[serde(default)]
    pub cur: Option<String>,
    /// Header text as printed.
    #[serde(default)]
    pub header: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Hash, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Serial,
    Date,
    Details,
    Debit,
    Credit,
    Amount,
    Balance,
    Other,
    /// Invoice line items (added in doc@1).
    Quantity,
    UnitPrice,
    Tax,
}

impl Role {
    pub fn is_money(self) -> bool {
        matches!(self, Role::Debit | Role::Credit | Role::Amount | Role::Balance | Role::UnitPrice | Role::Tax)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub id: String,
    #[serde(default)]
    pub page: u32,
    #[serde(default)]
    pub kind: RowKind,
    pub cells: Vec<Cell>,
}

impl Row {
    pub fn cell(&self, col: &str) -> Option<&Cell> {
        self.cells.iter().find(|c| c.col == col)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum RowKind {
    #[default]
    Data,
    /// A printed page subtotal ("carried forward"): never summed as data.
    Subtotal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cell {
    pub col: String,
    /// Exactly what the reader saw (after Unicode NFC only).
    pub raw: String,
    /// Parsed value; `None` when it could not be parsed (then a flag exists).
    #[serde(default)]
    pub value: Option<Value>,
    #[serde(default)]
    pub crop_ref: Option<CropRef>,
    #[serde(default)]
    pub reads: Vec<Read>,
    /// Written ONLY by `apply_decision`.
    #[serde(default)]
    pub fix: Option<Fix>,
    /// OCR cells only: the tight box around the ink the readers were given (x, y, w, h in page
    /// pixels, 3 px of original pixels around it; ruling-line remains and specks are not ink,
    /// `layout::tight_ink`). `None` for a text-layer cell and for a cell with no ink. Lets a check
    /// tell an inked cell that every reader returned empty from a blank one (added in doc@1,
    /// optional).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ink: Option<[u32; 4]>,
}

impl Cell {
    /// The value in effect: the fix if any, else the parsed value.
    pub fn effective(&self) -> Option<&Value> {
        match &self.fix {
            Some(f) => Some(&f.value),
            None => self.value.as_ref(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Value {
    /// Integer minor units as a decimal string (no floats anywhere), `scale` fraction digits.
    Money {
        minor: String,
        scale: u8,
    },
    /// ISO `YYYY-MM-DD` in the given calendar; `original` keeps the printed form.
    Date {
        iso: String,
        cal: Calendar,
    },
    Int {
        v: String,
    },
    Text {
        s: String,
    },
}

impl Value {
    pub fn money(&self) -> Option<crate::Money> {
        match self {
            Value::Money { minor, scale } => crate::Money::from_parts(minor, *scale).ok(),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Calendar {
    #[default]
    Gregorian,
    Hijri,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CropRef {
    pub page: u32,
    /// x, y, w, h in page pixels at the page's dpi.
    pub bbox: [u32; 4],
    #[serde(default)]
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Read {
    pub reader: String,
    pub raw: String,
    /// Minimum per-character probability (1.0 for a text layer).
    pub p_min: f32,
    #[serde(default)]
    pub alts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fix {
    pub original: String,
    pub value: Value,
    /// Raw text of the new value as shown to the user.
    pub raw: String,
    pub reason: String,
    pub by: FixBy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FixBy {
    /// The user accepted a suggestion.
    Accepted,
    /// The user typed a value.
    User,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrintedTotal {
    pub raw: String,
    #[serde(default)]
    pub minor: Option<String>,
    #[serde(default)]
    pub scale: u8,
    #[serde(default)]
    pub col: Option<String>,
    #[serde(default)]
    pub crop_ref: Option<CropRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Blocks green: a number may be wrong.
    #[default]
    Error,
    /// Needs a look but cannot change a number (e.g. details text).
    Warn,
    /// A note shown in Review (e.g. «افتُرض أن الفاصلة للآلاف»): never open, never blocks green.
    /// Added in doc@1.
    Info,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FlagStatus {
    #[default]
    Open,
    Accepted,
    Kept,
    Edited,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Flag {
    pub id: String,
    pub check: String,
    /// `t0/r17/amount`, or `t0` for a table-level flag, or `None` for the document.
    #[serde(default)]
    pub cell: Option<String>,
    #[serde(default)]
    pub impact_minor: Option<String>,
    /// Reason key (see `Check::reasons`); the UI and exporters translate it.
    pub reason: String,
    /// Values interpolated into the reason text (`{expected}` …).
    #[serde(default)]
    pub args: BTreeMap<String, String>,
    #[serde(default)]
    pub confusable: Vec<String>,
    #[serde(default)]
    pub suggestion: Option<String>,
    #[serde(default)]
    pub crop_ref: Option<CropRef>,
    #[serde(default)]
    pub severity: Severity,
    #[serde(default)]
    pub status: FlagStatus,
}

impl Flag {
    /// A new open flag; the pipeline assigns the final `id`.
    pub fn new(check: &str, reason: &str) -> Self {
        Self {
            id: String::new(),
            check: check.to_string(),
            cell: None,
            impact_minor: None,
            reason: reason.to_string(),
            args: BTreeMap::new(),
            confusable: Vec::new(),
            suggestion: None,
            crop_ref: None,
            severity: Severity::Error,
            status: FlagStatus::Open,
        }
    }
    pub fn at(mut self, r: &CellRef) -> Self {
        self.cell = Some(r.to_string());
        self
    }
    pub fn on_table(mut self, table: &str) -> Self {
        self.cell = Some(table.to_string());
        self
    }
    pub fn arg(mut self, k: &str, v: impl ToString) -> Self {
        self.args.insert(k.to_string(), v.to_string());
        self
    }
    pub fn warn(mut self) -> Self {
        self.severity = Severity::Warn;
        self
    }
    pub fn suggest(mut self, s: impl Into<String>) -> Self {
        self.suggestion = Some(s.into());
        self
    }
    pub fn crop(mut self, c: Option<&CropRef>) -> Self {
        self.crop_ref = c.cloned();
        self
    }
    pub fn impact(mut self, minor: impl ToString) -> Self {
        self.impact_minor = Some(minor.to_string());
        self
    }
    /// Open and needing a decision. Info notes are never "open".
    pub fn is_open(&self) -> bool {
        self.status == FlagStatus::Open && self.severity != Severity::Info
    }
    pub fn info(mut self) -> Self {
        self.severity = Severity::Info;
        self
    }
    /// The table cell this flag is on (`None` for fields, words and table-level flags).
    pub fn cell_ref(&self) -> Option<CellRef> {
        match self.target()? {
            Target::Cell(c) => Some(c),
            _ => None,
        }
    }
    pub fn target(&self) -> Option<Target> {
        self.cell.as_deref().and_then(Target::parse)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Printed total present, difference 0, no open flags.
    Consistent,
    /// Some flags are open.
    Open,
    /// Total or balance does not match.
    Mismatch,
    /// Nothing to reconcile against: every amount read twice, grey state.
    #[default]
    NoTotal,
    /// No rows found: hard failure.
    Empty,
    /// A document without tables (letter, memo): nothing to reconcile, not a failure.
    Document,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Summary {
    pub rows: u32,
    /// Sum of data rows minus the printed total, in minor units (`None` if not checkable).
    #[serde(default)]
    pub diff: Option<String>,
    pub open: u32,
    pub state: State,
    /// Reason key for the Match bar line; the UI translates it.
    #[serde(default)]
    pub match_bar: String,
}

/// What a flag points at: a table cell, a named field, or a page word.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Target {
    Cell(CellRef),
    /// `field/<key>`
    Field(String),
    /// `word/<page>/<index>`
    Word(u32, usize),
}

impl Target {
    pub fn parse(s: &str) -> Option<Self> {
        if let Some(k) = s.strip_prefix("field/") {
            return (!k.is_empty()).then(|| Target::Field(k.to_string()));
        }
        if let Some(rest) = s.strip_prefix("word/") {
            let (p, i) = rest.split_once('/')?;
            return Some(Target::Word(p.parse().ok()?, i.parse().ok()?));
        }
        CellRef::parse(s).map(Target::Cell)
    }
}

/// `t0/r17/amount`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CellRef {
    pub table: String,
    pub row: String,
    pub col: String,
}

impl CellRef {
    pub fn new(table: &str, row: &str, col: &str) -> Self {
        Self { table: table.into(), row: row.into(), col: col.into() }
    }
    pub fn parse(s: &str) -> Option<Self> {
        let mut it = s.splitn(3, '/');
        let (t, r, c) = (it.next()?, it.next()?, it.next()?);
        (!t.is_empty() && !r.is_empty() && !c.is_empty()).then(|| Self::new(t, r, c))
    }
}

impl std::fmt::Display for CellRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}/{}", self.table, self.row, self.col)
    }
}
