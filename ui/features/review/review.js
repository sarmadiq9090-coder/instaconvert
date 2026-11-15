// Review: the scan with cell boxes and numbered pins, the linked table, the flag card
// (original → suggestion → reason, Accept / Keep / Edit) and the Match bar «شريط المطابقة».
// Nothing changes until the user decides; every decision goes to the server
// (model::apply_decision keeps the original) and all checks re-run.
// The header and the Match bar always show the WORST state; never green with open flags.
// Keymap (ENGINEERING.md §8): arrows, F8/Shift+F8, Enter, Esc, F2, Ctrl+Shift+Enter,
// Space (hold) lens, Ctrl+C, Ctrl+Z/Y, Ctrl+E, Ctrl+B, Ctrl+±/0, F6, Ctrl+F, F1.
// Cross-feature: listens to "doc" and "review-next"; emits "export" (export dialog) and
// "doc-changed"; home/modes.js modePill/syncNavPrivacy.
import { api } from "../../core/api.js";
import { state, on, emit } from "../../core/state.js";
import { registerStrings, t, reason, n, getLang } from "../../core/i18n.js";
import { h, toast, modal } from "../../core/dom.js";
import { icon } from "../../core/icons.js";
import { modePill, syncNavPrivacy } from "../home/modes.js";
import strings from "./strings.js";

registerStrings("review", strings);

const MONEY = new Set(["amount", "debit", "credit", "balance", "unit_price", "tax"]);
const NUMERIC = new Set([...MONEY, "serial", "date", "quantity"]);
/** Column widths (px) for the fixed grid; details/other take the rest. */
const WIDTH = { serial: 56, date: 128, quantity: 80 };
const SVG = "http://www.w3.org/2000/svg";
const PAGE_W = 520;

let root, ctx;
let doc = null, id = null;
let focus = { ti: 0, ri: 0, ci: 0 };
let anchor = null; // selection anchor for Shift+arrows
let page = 0, zoom = 0, boxes = true, filter = "all";
// selFlag: the flag the user (or F8) selected; it always wins over "the focused cell's first flag".
let editing = false, selFlag = null, cardHidden = false, paneView = "table";
let docSel = null; // doc view: the selected field target (F2 edits it, flagged or not)
const undo = [], redo = [];
const pageUrls = new Map(), cropUrls = new Map();
let els = {};
// This document follows a layout saved on this PC: the characters confused there before
// (null: it does not, or learning is off). Shown as a hint; nothing acts on it.
let layoutHint = null;

// ---------------------------------------------------------------- data helpers

const dataRows = (tb) => tb.rows.filter((r) => r.kind !== "subtotal");
const cellRef = (tb, row, col) => `${tb.id}/${row.id}/${col.key}`;
const shown = (c) => (c?.fix ? c.fix.raw : c?.raw ?? "");
/** The original beside a fix, as read: on screen, because a tooltip is out of reach for keyboard and touch. */
const origBeside = (original, num) => h("small", { class: "orig" }, h("span", { class: "k" }, t("rv_orig_k")), " ", h("bdi", { dir: num ? "ltr" : "auto" }, original || "—"));
/** A flag's target (doc@1 `cell`): cell ref | field/<key> | word/<page>/<index> | table id | none. */
function targetOf(f) {
  const c = f?.cell;
  if (!c) return null;
  if (c.startsWith("field/")) return { kind: "field", key: c.slice(6) };
  if (c.startsWith("word/")) { const [pg, i] = c.slice(5).split("/").map(Number); return { kind: "word", page: pg, i }; }
  return c.split("/").length === 3 ? { kind: "cell", ref: c } : { kind: "table", id: c };
}
const isCellFlag = (f) => targetOf(f)?.kind === "cell";
/** The page (0-based) of a flag about a whole page: no target and no crop, its page in the
 *  arguments (pipe_page_unread, pipe_page_turned, pipe_read_poor…). Otherwise null.
 *  The same rule as `ooxml::whole_page`. */
export function wholePage(f) {
  if (!f || f.cell || f.crop_ref) return null;
  const p = Number(f.args?.page);
  return Number.isInteger(p) && p >= 1 ? p - 1 : null;
}
/** Info notes (severity "info", doc@1): shown in Review, never open, never a pin, never in F8,
 *  never in the counts or the worst state (the same rule as model `Flag::is_open`). */
export const isInfo = (f) => f?.severity === "info";
const isOpen = (f) => f?.status === "open" && !isInfo(f);
// One index per document version (the server returns a new object after every decision):
// review order, flags by target, flag -> page, flag -> block, and each block's words.
let idx = { doc: null };
const push = (m, k, v) => (m.get(k) || m.set(k, []).get(k)).push(v);
function index() {
  if (idx.doc !== doc) {
    const { words, wordBlock } = blockWords();
    idx = { doc, open: orderFlags(doc), byCell: new Map(), page: new Map(), block: new Map(), byBlock: new Map(), words, wordBlock,
      notes: doc.flags.filter(isInfo), noteBy: new Map() };
    for (const f of idx.notes) if (f.cell) push(idx.noteBy, f.cell, f);
    for (const f of idx.open) {
      if (f.cell) push(idx.byCell, f.cell, f);
      idx.page.set(f.id, pageOfFlag(f));
      const bi = blockOfFlag(f);
      idx.block.set(f.id, bi);
      if (bi >= 0) push(idx.byBlock, bi, f);
    }
  }
  return idx;
}
const NONE = [];
function openAt(ref) { return index().byCell.get(ref) || NONE; }
function notesAt(ref) { return index().noteBy.get(ref) || NONE; }
const colName = (c) => c.header || reason(`col_${c.role}`);

function absBig(s) { try { const b = BigInt(s || "0"); return b < 0n ? -b : b; } catch { return 0n; } }
/** Open flags in review order: an unread page (an error about a whole page) first, it can hide
 *  any number; then errors, by impact on the total, then document order.
 *  Exported: the export preview numbers its pins the same way. */
export function orderFlags(d) {
  const o = d.flags.map((f, i) => [f, i]).filter(([f]) => isOpen(f));
  const rank = (f) => (f.severity !== "error" ? 2 : wholePage(f) !== null ? 0 : 1);
  o.sort(([a, i], [b, j]) => rank(a) - rank(b)
    || (absBig(b.impact_minor) > absBig(a.impact_minor) ? 1 : absBig(b.impact_minor) < absBig(a.impact_minor) ? -1 : 0) || i - j);
  return o.map(([f]) => f);
}
const openFlags = () => index().open;
/** Pin numbers (cell ref → 1-based), the same on the scan, the table and the Match bar. */
function pins() {
  const m = new Map();
  openFlags().forEach((f, i) => { if (f.cell && !m.has(f.cell)) m.set(f.cell, i + 1); });
  return m;
}

function focused() {
  const tb = doc.tables[focus.ti];
  if (!tb) return null;
  const row = dataRows(tb)[focus.ri];
  const col = tb.columns[focus.ci];
  if (!row || !col) return null;
  return { tb, row, col, cell: row.cells.find((c) => c.col === col.key), ref: cellRef(tb, row, col) };
}

/** The flag's own cell, wherever it is (data or subtotal row); ri = -1 for a subtotal row. */
function cellOf(ref) {
  const [tid, rid, ck] = (ref || "").split("/");
  const tb = doc.tables.find((x) => x.id === tid);
  const row = tb?.rows.find((r) => r.id === rid);
  const col = tb?.columns.find((c) => c.key === ck);
  if (!row || !col) return null;
  return { tb, row, col, ri: dataRows(tb).indexOf(row), ref, cell: row.cells.find((c) => c.col === ck) };
}

function locate(ref) {
  const [tid, rid, ck] = (ref || "").split("/");
  const ti = doc.tables.findIndex((x) => x.id === tid);
  if (ti < 0) return null;
  const tb = doc.tables[ti];
  const ri = dataRows(tb).findIndex((r) => r.id === rid);
  const ci = tb.columns.findIndex((c) => c.key === ck);
  return ri < 0 ? null : { ti, ri, ci: Math.max(ci, 0) };
}

// Non-cell targets. Fields and words carry their own `fix` (written only by apply_decision).
const overlap = (a, b) => a && b && a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3];
const pageOf = (p) => doc.pages.find((pg) => pg.i === p);
function fieldOf(f) {
  const tg = targetOf(f);
  return tg?.kind === "field" ? (doc.fields || []).find((x) => x.key === tg.key) || null : null;
}
function wordOf(f) {
  const tg = targetOf(f);
  return tg?.kind === "word" ? pageOf(tg.page)?.words?.[tg.i] || null : null;
}
/** Where a non-cell flag is on the page: the word's box, the field's crop, or the flag's crop. */
function cropOf(f) {
  const tg = targetOf(f);
  if (tg?.kind === "word") { const w = wordOf(f); return f.crop_ref || (w ? { page: tg.page, bbox: w.bbox } : null); }
  return f.crop_ref || fieldOf(f)?.crop_ref || null;
}
const TEXT_BLOCK = (b) => !["stamp", "image", "table"].includes(b.kind) && b.bbox;
const inside = (w, b) => { const cx = w[0] + w[2] / 2, cy = w[1] + w[3] / 2; return cx >= b[0] && cx < b[0] + b[2] && cy >= b[1] && cy < b[1] + b[3]; };
/** Each text block's words (page word indices, in logical order): a word belongs to the first
 *  block of its page that holds its box's centre. Never matched by text. */
function blockWords() {
  const words = new Map(), wordBlock = new Map();
  (doc.blocks || []).forEach((b, bi) => {
    if (!TEXT_BLOCK(b)) return;
    const ws = [];
    (pageOf(b.page)?.words || []).forEach((w, i) => {
      const key = `${b.page}/${i}`;
      if (!wordBlock.has(key) && w.bbox && inside(w.bbox, b.bbox)) { wordBlock.set(key, bi); ws.push(i); }
    });
    words.set(bi, ws);
  });
  return { words, wordBlock };
}
/** The block that shows a word flag (by the word's own box), or a document-level flag with a crop. */
function blockOfFlag(f) {
  const tg = targetOf(f);
  if (tg?.kind === "word") return idx.wordBlock?.get(`${tg.page}/${tg.i}`) ?? -1;
  if (tg) return -1;
  const cr = cropOf(f);
  if (!cr) return -1;
  return (doc.blocks || []).findIndex((b) => b.page === cr.page && b.bbox && overlap(b.bbox, cr.bbox));
}
function blockOf(f) {
  const ix = index();
  return ix.block.has(f.id) ? ix.block.get(f.id) : blockOfFlag(f);
}
function flagPage(f) {
  const ix = index();
  return f?.id && ix.page.has(f.id) ? ix.page.get(f.id) : pageOfFlag(f);
}
function pageOfFlag(f) {
  if (isCellFlag(f)) {
    const l = locate(f.cell);
    if (l) { const tb = doc.tables[l.ti], row = dataRows(tb)[l.ri]; return row.cells.find((c) => c.col === tb.columns[l.ci]?.key)?.crop_ref?.page ?? row.page; }
    return f.crop_ref?.page ?? null;
  }
  return cropOf(f)?.page ?? wholePage(f);
}
const pinIds = () => new Map(openFlags().map((f, i) => [f.id, i + 1]));
const hasDocView = () => (doc.blocks?.length || 0) > 0 || (doc.fields?.length || 0) > 0;
const docOnly = () => doc.summary.state === "document" || (!doc.tables.length && hasDocView());

function rowState(tb, row) {
  const refs = tb.columns.map((c) => cellRef(tb, row, c));
  if (refs.some((r) => openAt(r).length)) return "flag";
  if (row.cells.some((c) => c.fix)) return "edited";
  return "ok";
}
function visibleRows(ti) {
  const tb = doc.tables[ti];
  return dataRows(tb).map((r, ri) => [r, ri]).filter(([r]) => filter === "all" || rowState(tb, r) === filter).map(([, ri]) => ri);
}

/** Group an ASCII decimal ("-1234567.50") as 1,234,567.50; numbers always render LTR. */
function money(s) {
  if (s === null || s === undefined || s === "") return "—";
  const m = /^(-?)(\d+)(\.\d+)?$/.exec(String(s));
  if (!m) return String(s);
  return `${m[1]}${m[2].replace(/\B(?=(\d{3})+(?!\d))/g, ",")}${m[3] || ""}`;
}
function minorToDec(minor, scale) {
  const b = BigInt(minor), neg = b < 0n, d = (neg ? -b : b).toString().padStart(scale + 1, "0");
  return `${neg ? "-" : ""}${scale ? `${d.slice(0, -scale)}.${d.slice(-scale)}` : d}`;
}
/** Isolate an LTR run (numbers, dates, codes) inside RTL prose so "-1,000" never reads "1,000-". */
export const ltr = (v) => `\u2066${v}\u2069`;
/** Flag reason text with its numeric/date arguments isolated. */
export const why = (f) => reason(f.reason, Object.fromEntries(Object.entries(f.args || {}).map(([k, v]) => [k, k === "slot" ? readerName(v) : /[\d٠-٩]/.test(v) ? ltr(v) : v])));
/** A reader in words, not by its slot (`slot_*` reasons; `model::reason_text` does the same). */
function readerName(slot) {
  const key = `slot_${slot}`, name = reason(key);
  return name === key ? slot : name;
}
/** "1 page" / "{n} pages" (singular when n is 1). */
const count = (key, k) => (k === 1 ? t(`${key}_1`) : t(key, { n: n(k) }));
const isZero = (s) => /^-?0+(\.0+)?$/.test(String(s ?? ""));

/** Sum of the reconciled column for a totals-only table (effective values; integers only). */
function sumEntries(tb) {
  const pt = tb.printed_total;
  const col = (pt?.col && tb.columns.find((c) => c.key === pt.col)) || tb.columns.find((c) => c.role === "amount");
  if (!col) return null;
  let sum = 0n, scale = pt?.scale ?? 0, k = 0;
  const rows = dataRows(tb);
  for (const r of rows) {
    const c = r.cells.find((x) => x.col === col.key);
    const v = c?.fix ? c.fix.value : c?.value;
    if (v?.t !== "money") continue;
    k++;
    let m = BigInt(v.minor);
    if (v.scale < scale) m *= 10n ** BigInt(scale - v.scale);
    else if (v.scale > scale) { sum *= 10n ** BigInt(v.scale - scale); scale = v.scale; }
    sum += m;
  }
  return { sum: minorToDec(sum, scale), k, n: rows.length };
}

// ---------------------------------------------------------------- images

async function pageUrl(p) {
  const k = `${id}/${p}`;
  if (!pageUrls.has(k)) pageUrls.set(k, api.imageUrl(`/docs/${id}/page/${p}`));
  return pageUrls.get(k);
}
async function cropUrl(cr) {
  const [x, y, w, hh] = cr.bbox;
  const k = `${id}/${cr.page}/${x}/${y}/${w}/${hh}`;
  if (!cropUrls.has(k)) cropUrls.set(k, api.imageUrl(`/docs/${id}/crop/${cr.page}/${x}/${y}/${w}/${hh}`));
  return cropUrls.get(k);
}

// ---------------------------------------------------------------- state wording (worst first)

/** "ok" | "warn" | "bad" | "grey": never ok while anything is open. */
function worst() {
  const s = doc.summary;
  if (docOnly()) return s.open > 0 ? "warn" : "grey";
  if (s.state === "empty" || s.state === "mismatch") return "bad";
  if (s.open > 0 || s.state === "open") return "warn";
  if (s.state === "consistent") return "ok";
  return "grey";
}
function consistentText() {
  return t(doc.summary.match_bar === "mb_consistent_balance" ? "rv_state_consistent_balance" : "rv_state_consistent");
}
function chipText() {
  const s = doc.summary, rows = count("rv_rows", s.rows);
  if (docOnly()) return s.open ? t("rv_chip_doc_open", { n: n(s.open) }) : reason("mb_document");
  if (s.state === "mismatch") return t("rv_chip_mismatch", { diff: ltr(money(s.diff)) });
  if (s.state === "empty") return t("rv_state_empty");
  if (s.open > 0) return t("rv_chip_open", { rows, n: n(s.open) });
  if (s.state === "consistent") return t("rv_chip_consistent", { state: consistentText(), rows });
  return t("rv_state_no_total");
}
const STATE_ICON = { ok: "checkmark_circle_f", warn: "warning_f", bad: "warning_f", grey: "info" };

// ---------------------------------------------------------------- render

function render() {
  root.textContent = "";
  if (!doc) return;
  const s = doc.summary, tb0 = doc.tables[0];
  const cur = tb0?.columns.find((c) => c.cur)?.cur;
  const meta = [count("rv_pages", doc.source.pages), docOnly() ? null : count("rv_rows", s.rows), tb0 ? t(`shape_${tb0.shape}`) : null, cur].filter(Boolean).join(" · ");
  els = {};
  els.layoutNote = h("span");
  els.state = h("span", { class: "chip state", role: "status" });
  els.undoBtn = h("button", { class: "btn icon subtle", title: `${t("rv_undo")} (Ctrl+Z)`, "aria-label": t("rv_undo"), onclick: undoLast, html: icon("arrow_undo") });
  els.redoBtn = h("button", { class: "btn icon subtle", title: `${t("rv_redo")} (Ctrl+Y)`, "aria-label": t("rv_redo"), onclick: redoLast, html: icon("arrow_redo") });
  const rtl = getLang() === "ar";
  const cmd = h("div", { class: "cmd" },
    h("button", { class: "btn subtle", onclick: () => ctx.show("home") }, h("span", { html: icon(rtl ? "arrow_right" : "arrow_left") }), " ", t("rv_back")),
    h("span", { class: "divider-v" }),
    h("div", { class: "file" }, h("span", { class: "fi", html: icon(doc.source.kind === "image" ? "image" : "document_pdf", 20) }),
      h("span", {}, h("b", {}, h("bdi", {}, doc.source.name || "—")), h("small", {}, meta, els.layoutNote))),
    h("span", { class: "grow" }), modePill(doc.mode, doc.privacy || "local", doc.provider), els.state,
    h("span", { class: "divider-v" }), els.undoBtn, els.redoBtn,
    h("button", { class: "btn primary", onclick: () => emit("export", id) }, h("span", { html: icon(rtl ? "arrow_export_rtl" : "arrow_export_ltr") }), " ", t("rv_export"), " ", h("kbd", {}, "Ctrl+E")));

  // Page pane: thumbnails, the page with boxes and pins, zoom.
  els.pageBox = h("div", { class: "page" });
  els.sheet = h("div", { class: "sheetwrap", tabindex: "0", "aria-label": t("rv_page", { i: n(1), n: n(doc.pages.length) }) }, els.pageBox);
  els.thumbs = h("div", { class: "thumbs" });
  els.pageLbl = h("span", { class: "lbl" });
  els.boxSw = h("button", { class: "ex-switch", role: "switch", "aria-checked": String(boxes), title: "Ctrl+B", onclick: toggleBoxes });
  els.zoomLbl = h("span", { class: "zl num" });
  const ipane = h("div", { class: "pane ipane" },
    h("div", { class: "bar" },
      h("button", { class: "btn icon subtle", "aria-label": t("rv_prev_page"), onclick: () => showPage(page - 1), html: icon(rtl ? "chevron_right" : "chevron_left") }),
      els.pageLbl,
      h("button", { class: "btn icon subtle", "aria-label": t("rv_next_page"), onclick: () => showPage(page + 1), html: icon(rtl ? "chevron_left" : "chevron_right") }),
      h("span", { class: "grow" }), h("label", { class: "boxsw" }, els.boxSw, " ", t("rv_boxes"))),
    h("div", { class: "canvas" }, els.thumbs, els.sheet),
    h("div", { class: "zoom" },
      h("button", { class: "btn icon", title: "Ctrl+-", "aria-label": t("rv_zoom_out"), onclick: () => setZoom(zoomNow() / 1.2), html: icon("zoom_out") }), els.zoomLbl,
      h("button", { class: "btn icon", title: "Ctrl+=", "aria-label": t("rv_zoom_in"), onclick: () => setZoom(zoomNow() * 1.2), html: icon("zoom_in") }),
      h("button", { class: "btn", title: "Ctrl+0", onclick: () => setZoom(0) }, h("span", { html: icon("page_fit") }), " ", t("rv_fit"))));

  // Table pane.
  els.find = h("input", { class: "search text", type: "search", placeholder: t("rv_find"), "aria-label": t("rv_find"), onkeydown: (e) => { if (e.key === "Enter") { e.preventDefault(); findNext(els.find.value); } } });
  els.filters = h("div", { class: "seg small rv-filter", role: "tablist" });
  els.layout = h("span", { class: "rv-layout" });
  els.tbl = h("div", { class: "tbl", tabindex: "0", role: "region", "aria-label": t("rv_table") });
  els.tbl.addEventListener("scroll", () => positionFly());
  els.legend = h("div", { class: "legend" });
  els.tpane = h("div", { class: "pane tpane" });
  els.stage = h("div", { class: "stage" }, ipane, els.tpane);
  els.match = h("div", { class: "match", role: "region", "aria-label": t("rv_match") });
  els.notes = h("div", { class: "rv-notes", role: "note", "aria-label": t("rv_notes_label") });
  els.live = h("div", { class: "sr", "aria-live": "polite" });
  root.append(cmd, els.stage, els.match, els.notes, els.live);
  paintHeader();
  renderPane();
  renderMatch();
  renderNotes();
  renderThumbs();
  showPage((paneView === "table" ? focusedPage() : flagPage(currentFlag() || {})) ?? 0);
  placeFly();
}

/** The right pane: the table grid, or the document view (blocks + fields) for letters/invoices. */
function renderPane() {
  const tp = els.tpane;
  tp.textContent = "";
  els.fly = null;
  const views = doc.tables.length && hasDocView() ? h("div", { class: "seg small rv-filter rv-views", role: "tablist" },
    ...[["table", "rv_v_table", "table"], ["doc", "rv_v_doc", "document_text"]].map(([k, lbl, ic]) => h("button", { class: paneView === k ? "on" : "", role: "tab", "aria-selected": String(paneView === k),
      onclick: () => { if (paneView !== k) { paneView = k; paintHeader(); renderPane(); drawBoxes(); } } }, h("span", { html: icon(ic) }), t(lbl)))) : null;
  if (paneView === "doc") {
    els.docv = h("div", { class: "docview", tabindex: "0", role: "document", "aria-label": t("rv_v_doc") });
    els.docv.addEventListener("scroll", () => positionFly());
    tp.append(h("div", { class: "bar" }, views || h("span", { class: "lbl", html: icon("document_text") }, " ", t("rv_v_doc")), h("span", { class: "grow" }), h("span", { class: "hint" }, t("rv_doc_hint"))), els.docv, els.legend);
    renderDoc();
  } else {
    tp.append(h("div", { class: "bar" }, views, els.filters, h("span", { class: "grow" }), els.layout, els.find), els.tbl, els.legend);
    renderGrid();
  }
  placeFly();
}

const FIELDS = ["ref_no", "doc_date", "invoice_no", "invoice_date", "subtotal", "vat", "vat_rate", "total", "words"];
const BLOCKS = ["letterhead", "heading", "ref_line", "paragraph", "signature", "stamp", "image", "table", "footer"];
export const fieldLabel = (k) => (FIELDS.includes(k) ? t(`fld_${k}`) : k);
const NUMLIKE = /^[-+]?[\d٠-٩][\d٠-٩.,٫٬/\s-]*$/;

const RTL_CH = /[֐-ࣿיִ-﷿ﹰ-﻿]/, LTR_CH = /[A-Za-zÀ-ɏ]/;
/** The block's base direction: its first strong character. */
function rtlText(text) {
  for (const ch of text) { if (RTL_CH.test(ch)) return true; if (LTR_CH.test(ch)) return false; }
  return true;
}
/** Block words in reading order on the scan: line by line (top to bottom), then right to left in
 *  an RTL block, left to right in an LTR one. Independent of the order the page lists them in. A
 *  word joins a line while its centre is within half a height of the line's first word. The
 *  exports match words the same way (`ooxml::block_lines`): keep the two the same. */
function readingOrder(wi, words, rtl) {
  const cy = (i) => words[i].bbox[1] + words[i].bbox[3] / 2;
  const hh = (i) => words[i].bbox[3];
  const byY = [...wi].sort((a, b) => cy(a) - cy(b));
  const out = [];
  let line = [];
  const flush = () => { out.push(...line.sort((a, b) => (rtl ? words[b].bbox[0] - words[a].bbox[0] : words[a].bbox[0] - words[b].bbox[0]))); line = []; };
  for (const i of byY) {
    if (line.length && cy(i) - cy(line[0]) >= Math.min(hh(line[0]), hh(i)) / 2) flush();
    line.push(i);
  }
  flush();
  return out;
}

/** Block text with its flagged words (pin + amber, anchoring the card) and fixed words (final
 *  value, original beside it). A word is matched to a whole token of the text by its own
 *  text AND its occurrence: the k-th "150" on the scan (reading order) is the k-th "150" token.
 *  Never by position alone, never by substring. A flag whose word is not found gets its pin at
 *  the end of the block; a fix that is not found is shown there too. */
function marked(b, bi, flags, ids, cur) {
  const text = b.text || "";
  const words = pageOf(b.page)?.words || [];
  const wi = (index().words.get(bi) || NONE).filter((i) => words[i]?.bbox);
  const byWord = new Map();
  for (const f of flags) { const tg = targetOf(f); if (tg?.kind === "word" && tg.page === b.page && !byWord.has(tg.i)) byWord.set(tg.i, f); }
  const flagEl = (f, txt) => h("mark", { class: `flagw${cur?.id === f.id ? " cur" : ""}`, "data-anchor": f.id, "data-word": targetOf(f).i, onclick: (e) => { e.stopPropagation(); selectFlag(f); } }, h("span", { class: "pin" }, n(ids.get(f.id))), h("bdi", {}, txt));
  const fixedEl = (w) => h("span", { class: "fixedw", title: `${t("rv_original")}: ${w.fix.original}` }, h("bdi", {}, w.fix.raw), origBeside(w.fix.original, false));
  // The words worth marking, keyed by "text#occurrence" (occurrence in reading order).
  const seen = new Map(), want = new Map();
  for (const i of readingOrder(wi, words, rtlText(text))) {
    const w = words[i], k = seen.get(w.text) || 0;
    seen.set(w.text, k + 1);
    if (byWord.has(i) || w.fix) want.set(`${w.text}#${k}`, i);
  }
  const parts = text.split(/(\s+)/);
  const tokSeen = new Map(), out = [], used = new Set();
  for (const tok of parts) {
    if (!tok || /^\s+$/.test(tok)) { out.push(tok); continue; }
    const k = tokSeen.get(tok) || 0;
    tokSeen.set(tok, k + 1);
    const i = want.get(`${tok}#${k}`);
    if (i === undefined) { out.push(tok); continue; }
    used.add(i);
    const f = byWord.get(i);
    out.push(f ? flagEl(f, tok) : fixedEl(words[i]));
  }
  for (const i of want.values()) if (!used.has(i) && !byWord.has(i)) out.push(" ", fixedEl(words[i]));
  const inText = (f) => { const tg = targetOf(f); return tg?.kind === "word" && used.has(tg.i) && byWord.get(tg.i) === f; };
  for (const f of flags) if (!inText(f)) out.push(" ", h("button", { class: "pin flagw-pin", "data-anchor": f.id, onclick: (e) => { e.stopPropagation(); selectFlag(f); } }, n(ids.get(f.id))));
  return out;
}

function renderDoc() {
  if (!els.docv) return;
  const ids = pinIds(), cur = currentFlag();
  els.docv.textContent = "";
  const fs = doc.fields || [];
  if (fs.length) {
    els.docv.append(h("section", { class: "fields", "aria-label": t("rv_fields") }, h("h5", {}, t("rv_fields")),
      h("dl", {}, ...fs.flatMap((fd) => {
        const tg = `field/${fd.key}`;
        const fl = openAt(tg);
        const val = fd.fix ? fd.fix.raw : fd.raw;
        const num = (fd.fix?.value || fd.value)?.t === "money" || NUMLIKE.test(val || "");
        const sel = docSel === tg || fl.some((f) => f.id === cur?.id);
        const notes = fl.length ? NONE : notesAt(tg);
        return [h("dt", {}, fieldLabel(fd.key)),
          h("dd", { class: `${fl.length ? "flag" : ""}${fd.fix ? " fixed" : ""}${notes.length ? " note" : ""}${sel ? " cur" : ""}`, "data-anchor": fl[0]?.id, "data-target": tg, tabindex: "-1",
            title: [fd.fix ? `${t("rv_original")}: ${fd.fix.original}` : "", ...notes.map((f) => `${t("rv_note")}: ${why(f)}`)].filter(Boolean).join("\n") || null,
            onclick: () => { docSel = tg; if (fl.length) selectFlag(fl[0]); else { cardHidden = true; placeFly(); renderDoc(); if (fd.crop_ref) showPage(fd.crop_ref.page); } } },
            fl.length ? h("span", { class: "pin" }, n(ids.get(fl[0].id))) : notes.length ? h("span", { class: "ni", html: icon("info", 12) }) : null, h("span", { class: num ? "num" : "", dir: num ? "ltr" : "auto" }, val || "—"), fd.fix ? origBeside(fd.fix.original, num) : null)];
      }))));
  }
  (doc.blocks || []).forEach((b, bi) => {
    const kind = BLOCKS.includes(b.kind) ? b.kind : "paragraph";
    const fl = index().byBlock.get(bi) || NONE;
    const el = h("div", { class: `blk ${kind} al-${b.align || "start"}${els.selBlock === bi ? " on" : ""}`, onclick: () => { els.selBlock = bi; for (const x of els.docv.querySelectorAll(".blk.on")) x.classList.remove("on"); el.classList.add("on"); if (b.page !== page) showPage(b.page); else drawBoxes(); } });
    if (kind === "stamp" || kind === "image") {
      const box = h("span", { class: "blk-img", title: t(`blk_${kind}`) }, t(`blk_${kind}`));
      el.append(box);
      const cr = b.crop_ref || (b.bbox ? { page: b.page, bbox: b.bbox } : null);
      if (cr) cropUrl(cr).then((u) => { box.textContent = ""; box.append(h("img", { src: u, alt: t(`blk_${kind}`) })); }).catch(() => {});
      for (const f of fl) el.append(h("button", { class: "pin flagw-pin", "data-anchor": f.id, onclick: (e) => { e.stopPropagation(); selectFlag(f); } }, n(ids.get(f.id))));
    } else if (kind === "table") {
      const tb = doc.tables.find((x) => x.id === b.table);
      el.append(h("button", { class: "btn", onclick: () => { paneView = "table"; renderPane(); } }, h("span", { html: icon("table") }), " ", t("rv_open_table", { rows: t("rv_rows", { n: n(tb ? dataRows(tb).length : 0) }) })));
    } else {
      el.setAttribute("dir", "auto");
      el.append(...marked(b, bi, fl, ids, cur));
    }
    els.docv.append(el);
  });
}

function paintHeader() {
  const w = worst();
  els.state.className = `chip state ${w === "grey" ? "" : w}`;
  els.state.textContent = "";
  els.state.append(h("span", { html: icon(STATE_ICON[w]) }), " ", chipText());
  els.undoBtn.disabled = !undo.length;
  els.redoBtn.disabled = !redo.length;
  const counts = { all: 0, flag: 0, edited: 0 };
  for (const tb of doc.tables) for (const r of dataRows(tb)) { counts.all++; counts[rowState(tb, r)] = (counts[rowState(tb, r)] || 0) + 1; }
  paintLayout();
  els.filters.textContent = "";
  for (const [k, lbl, cls] of [["all", "rv_f_all", ""], ["flag", "rv_f_flag", "warn"], ["edited", "rv_f_edited", "ok"]]) {
    els.filters.append(h("button", { class: filter === k ? "on" : "", role: "tab", "aria-selected": String(filter === k), onclick: () => setFilter(k) }, t(lbl), " ", h("b", { class: cls }, n(counts[k] || 0))));
  }
  const keys = paneView === "doc" ? [["F8", "rv_next"], ["Enter", "rv_accept"], ["Esc", "rv_keep"]] : [["F8", "rv_next"], ["Enter", "rv_accept"], ["F2", "rv_edit"], ["Esc", "rv_keep"], ["Ctrl+C", "k_copy"]];
  els.legend.textContent = "";
  els.legend.append(h("span", {}, h("i", { class: "sw" }), t("rv_leg_flag")), h("span", {}, h("i", { class: "sw fx" }), t("rv_leg_fix")), h("span", { class: "grow" }),
    w === "ok" ? h("span", { class: "faint", html: icon("info", 12) }, " ", t("rv_auth_note"))
      : h("span", { class: "keys" }, ...keys.map(([k, s]) => h("span", {}, h("kbd", {}, k), t(s)))));
}

function setFilter(k) {
  filter = k;
  const vis = visibleRows(focus.ti);
  if (vis.length && !vis.includes(focus.ri)) focus = { ...focus, ri: vis[0] };
  paintHeader();
  renderGrid();
  placeFly();
}

function renderGrid() {
  const pinMap = pins();
  els.tbl.textContent = "";
  doc.tables.forEach((tb, ti) => {
    const table = h("table", { class: "grid", role: "grid", dir: tb.dir === "ltr" ? "ltr" : "rtl", "aria-rowcount": String(dataRows(tb).length) });
    const head = h("tr", {}, h("th", { class: "idx" }, "#"),
      ...tb.columns.map((c) => h("th", { class: MONEY.has(c.role) ? "amt" : "" }, h("span", { dir: "auto" }, colName(c)),
        h("small", {}, [colName(c) !== reason(`col_${c.role}`) ? reason(`col_${c.role}`) : null, c.cur].filter(Boolean).join(" · ")))),
      h("th", { class: "chk", "aria-label": t("rv_row_state") }));
    const fixedW = 46 + 36 + tb.columns.reduce((a, c) => a + (MONEY.has(c.role) ? 124 : WIDTH[c.role] || 0), 0);
    const flexCols = tb.columns.filter((c) => !MONEY.has(c.role) && !WIDTH[c.role]).length;
    table.style.minWidth = `${fixedW + flexCols * 170}px`; // details keep a readable width; the pane scrolls
    table.append(h("colgroup", {}, h("col", { style: "width:46px" }),
      ...tb.columns.map((c) => h("col", { style: MONEY.has(c.role) ? "width:124px" : WIDTH[c.role] ? `width:${WIDTH[c.role]}px` : "" })), h("col", { style: "width:36px" })),
    h("thead", {}, head));
    const body = h("tbody");
    const rows = dataRows(tb);
    const vis = visibleRows(ti);
    for (const ri of vis) {
      const row = rows[ri];
      const st = rowState(tb, row);
      const tr = h("tr", { class: ti === focus.ti && ri === focus.ri ? "sel" : "", "aria-rowindex": String(ri + 1) }, h("td", { class: "idx" }, n(ri + 1)));
      tb.columns.forEach((col, ci) => {
        const cell = row.cells.find((c) => c.col === col.key);
        const ref = cellRef(tb, row, col);
        const open = openAt(ref);
        const cls = [MONEY.has(col.role) ? "amt" : NUMERIC.has(col.role) ? "num" : "txt"];
        if (open.length) cls.push("flag");
        if (cell?.fix) cls.push("fixed");
        const notes = open.length ? NONE : notesAt(ref);
        if (notes.length) cls.push("note");
        const td = h("td", { class: cls.join(" "), role: "gridcell", "data-ti": ti, "data-ri": ri, "data-ci": ci, dir: NUMERIC.has(col.role) ? "ltr" : "auto",
          title: [cell?.fix ? `${t("rv_original")}: ${cell.fix.original}` : open.map((f) => why(f)).join("\n"), ...notes.map((f) => `${t("rv_note")}: ${why(f)}`)].filter(Boolean).join("\n") });
        if (notes.length) td.append(h("span", { class: "ni", "aria-label": t("rv_note"), html: icon("info", 12) }));
        if (pinMap.has(ref)) td.append(h("span", { class: "pin" }, n(pinMap.get(ref))));
        const txt = cell?.fix && MONEY.has(col.role) && /^-?\d{4,}(\.\d+)?$/.test(cell.fix.raw) ? money(cell.fix.raw) : shown(cell);
        if (open.length) td.append(h("span", { class: "fl", html: icon("warning_f", 12) }, h("span", { class: "tx" }, txt)));
        else td.append(txt);
        if (cell?.fix) td.append(origBeside(cell.fix.original, NUMERIC.has(col.role)));
        td.addEventListener("mousedown", (e) => { cardHidden = false; els.tbl.focus({ preventScroll: true }); setFocus({ ti, ri, ci }, e.shiftKey); });
        td.addEventListener("dblclick", () => startEdit());
        tr.append(td);
      });
      tr.append(h("td", { class: "chk", html: st === "flag" ? `<span class="w">${icon("warning_f")}</span>` : `<span class="ok">${icon("checkmark_circle_f")}</span>` }));
      body.append(tr);
    }
    if (!vis.length) body.append(h("tr", {}, h("td", { class: "empty", colspan: String(tb.columns.length + 2) }, t("rv_f_empty"))));
    table.append(body);
    els.tbl.append(table);
  });
  markFocus();
}

function markFocus() {
  for (const td of els.tbl.querySelectorAll("td.cur, td.selr")) td.classList.remove("cur", "selr");
  for (const tr of els.tbl.querySelectorAll("tr.sel")) tr.classList.remove("sel");
  const [a, b] = selection();
  for (const td of els.tbl.querySelectorAll(`td[data-ti="${focus.ti}"]`)) {
    const ri = +td.dataset.ri, ci = +td.dataset.ci;
    if (ri >= a.ri && ri <= b.ri && ci >= a.ci && ci <= b.ci && (a.ri !== b.ri || a.ci !== b.ci)) td.classList.add("selr");
    if (ri === focus.ri && ci === focus.ci) {
      td.classList.add("cur");
      td.parentElement.classList.add("sel");
      td.setAttribute("aria-selected", "true");
      td.scrollIntoView({ block: "nearest", inline: "nearest" });
    } else td.removeAttribute("aria-selected");
  }
}

function selection() {
  const a = anchor && anchor.ti === focus.ti ? anchor : focus;
  return [{ ri: Math.min(a.ri, focus.ri), ci: Math.min(a.ci, focus.ci) }, { ri: Math.max(a.ri, focus.ri), ci: Math.max(a.ci, focus.ci) }];
}

function focusedPage() {
  const f = focused();
  return f?.cell?.crop_ref?.page ?? f?.row?.page;
}

// ---------------------------------------------------------------- page pane

function pageFlags(p) {
  return openFlags().map((f, i) => [f, i + 1]).filter(([f]) => flagPage(f) === p);
}

function renderThumbs() {
  els.thumbs.textContent = "";
  doc.pages.forEach((pg) => {
    const fl = pageFlags(pg.i);
    const lines = [h("i", { class: "w60" }), h("i"), h("i"), h("i"), h("i"), h("i"), h("i", { class: "w70" })];
    els.thumbs.append(h("button", { class: `thumb${pg.i === page ? " on" : ""}`, "aria-label": t("rv_page", { i: n(pg.i + 1), n: n(doc.pages.length) }), onclick: () => showPage(pg.i) },
      ...lines, h("b", { class: fl.length ? "w" : "", html: fl.length ? "" : icon("checkmark", 12) }, fl.length ? n(fl.length) : "")),
    h("small", {}, n(pg.i + 1)));
  });
}

function zoomNow() {
  if (zoom) return zoom;
  const w = els.sheet?.clientWidth || PAGE_W;
  return Math.max(0.3, (w - 28) / PAGE_W);
}

async function showPage(p) {
  if (!doc || !doc.pages.length) return;
  page = Math.max(0, Math.min(p, doc.pages.length - 1));
  els.pageLbl.textContent = t("rv_page", { i: n(page + 1), n: n(doc.pages.length) });
  els.pageBox.textContent = "";
  const pg = doc.pages[page];
  const img = h("img", { alt: "" });
  els.svg = document.createElementNS(SVG, "svg");
  els.svg.setAttribute("viewBox", `0 0 ${pg.width || 1000} ${pg.height || 1414}`);
  els.svg.setAttribute("class", "boxes");
  els.pageBox.append(img, els.svg);
  setZoom(zoom, true);
  for (const [i, b] of [...els.thumbs.querySelectorAll(".thumb")].entries()) b.classList.toggle("on", i === page);
  try { img.src = await pageUrl(page); } catch { /* the table still works without the image */ }
}

function drawBoxes() {
  if (!els.svg) return;
  els.svg.textContent = "";
  els.svg.classList.toggle("on", boxes);
  els.boxSw?.classList.toggle("on", boxes);
  els.boxSw?.setAttribute("aria-checked", String(boxes));
  const f = focused();
  const pinMap = pins();
  const pg = doc.pages[page];
  const shownW = els.pageBox.getBoundingClientRect().width || PAGE_W;
  const unit = (pg?.width || 1000) / shownW; // page pixels per CSS pixel
  const pinLayer = [];
  doc.tables.forEach((tb, ti) => dataRows(tb).forEach((row, ri) => tb.columns.forEach((col, ci) => {
    const cell = row.cells.find((c) => c.col === col.key);
    const cr = cell?.crop_ref;
    if (!cr || cr.page !== page) return;
    const ref = cellRef(tb, row, col);
    const [x, y, w, hh] = cr.bbox;
    const r = document.createElementNS(SVG, "rect");
    r.setAttribute("x", x); r.setAttribute("y", y); r.setAttribute("width", w); r.setAttribute("height", hh);
    const cls = [];
    if (openAt(ref).length) cls.push("flag");
    else if (cell.fix) cls.push("fixed");
    if (f && f.ref === ref) cls.push("focus");
    if (f && f.row === row && !cls.includes("focus")) cls.push("rowsel");
    r.setAttribute("class", cls.join(" "));
    r.addEventListener("mousedown", () => { cardHidden = false; setFocus({ ti, ri, ci }); });
    els.svg.append(r);
    if (pinMap.has(ref)) pinLayer.push([x + w, y, pinMap.get(ref), f && f.ref === ref]);
  })));
  const sel = currentFlag();
  for (const [bi, b] of (doc.blocks || []).entries()) {
    if (b.page !== page || !b.bbox) continue;
    const r = document.createElementNS(SVG, "rect");
    const [x, y, w, hh] = b.bbox;
    r.setAttribute("x", x); r.setAttribute("y", y); r.setAttribute("width", w); r.setAttribute("height", hh);
    r.setAttribute("class", `blk${paneView === "doc" && els.selBlock === bi ? " focus" : ""}`);
    els.svg.append(r);
  }
  for (const [f, num] of openFlags().map((x, i) => [x, i + 1])) {
    if (isCellFlag(f)) continue;
    if (wholePage(f) === page) {
      // The whole page is the flag: its edge, under the cells so they stay clickable, and a pin.
      const r = document.createElementNS(SVG, "rect");
      r.setAttribute("x", 0); r.setAttribute("y", 0); r.setAttribute("width", pg?.width || 1000); r.setAttribute("height", pg?.height || 1414);
      r.setAttribute("class", "pagef");
      els.svg.prepend(r);
      pinLayer.push([(pg?.width || 1000) - 14 * unit, 14 * unit, num, sel?.id === f.id]);
      continue;
    }
    const cr = cropOf(f);
    if (!cr || cr.page !== page) continue;
    const [x, y, w, hh] = cr.bbox;
    const r = document.createElementNS(SVG, "rect");
    r.setAttribute("x", x); r.setAttribute("y", y); r.setAttribute("width", w); r.setAttribute("height", hh);
    r.setAttribute("class", `flag${sel?.id === f.id ? " focus" : ""}`);
    r.addEventListener("mousedown", () => selectFlag(f));
    els.svg.append(r);
    pinLayer.push([x + w, y, num, sel?.id === f.id]);
  }
  for (const [cx, cy, num, sel] of pinLayer) {
    const g = document.createElementNS(SVG, "g");
    g.setAttribute("class", `opin${sel ? " sel" : ""}`);
    const c = document.createElementNS(SVG, "circle");
    c.setAttribute("cx", cx); c.setAttribute("cy", cy); c.setAttribute("r", 10 * unit);
    c.setAttribute("stroke-width", 2 * unit);
    const tx = document.createElementNS(SVG, "text");
    tx.setAttribute("x", cx); tx.setAttribute("y", cy); tx.setAttribute("font-size", 11.5 * unit);
    tx.setAttribute("text-anchor", "middle"); tx.setAttribute("dominant-baseline", "central");
    tx.textContent = n(num);
    g.append(c, tx);
    els.svg.append(g);
  }
}

function setZoom(z, keep = false) {
  zoom = keep ? z : z ? Math.max(0.3, Math.min(4, z)) : 0;
  const zz = zoomNow();
  if (els.pageBox) els.pageBox.style.width = `${Math.round(PAGE_W * zz)}px`;
  if (els.zoomLbl) els.zoomLbl.textContent = `${Math.round(zz * 100)}%`;
  drawBoxes();
}
function toggleBoxes() { boxes = !boxes; drawBoxes(); }

// ---------------------------------------------------------------- Match bar

function checksSummary() {
  const tb = doc.tables[0];
  const list = docOnly() ? ["numbers", "dates", "agreement"]
    : ["numbers", "dates", "serials", tb?.shape === "balance" ? "balance" : tb?.shape === "no_total" ? null : "totals", "agreement", "completeness"].filter(Boolean);
  // Reading problems (an unread page) count as soon as there is one: never "fine" beside them.
  if (doc.flags.some((f) => f.check === "pipeline" && isOpen(f))) list.push("pipeline");
  const rows = list.map((c) => [c, doc.flags.filter((f) => f.check === c && isOpen(f)).length]);
  rows.sort((a, b) => b[1] - a[1]);
  return rows.slice(0, 3).map(([c, open]) => h("div", { class: open ? "w" : "ok", html: icon(open ? "warning_f" : "checkmark_circle_f") },
    h("b", {}, t(`chk_${c}`)), " ", open ? t("chk_open", { n: n(open) }) : t("chk_ok")));
}

const item = (k, v, sub, cls = "") => h("div", { class: `it ${cls}` }, h("span", { class: "k" }, k), h("span", { class: "v num" }, ...[].concat(v)), h("span", { class: "s" }, sub || ""));
const ptValue = (pt) => (pt ? money(pt.minor !== null && pt.minor !== undefined ? minorToDec(pt.minor, pt.scale || 0) : pt.raw) : "—");

/** The figures of the Match bar for the table's shape (totals-only, balance, no total). */
function totalsItems(tb, s, w) {
  if (!tb) return ["total", "vat", "subtotal"].map((k) => (doc.fields || []).find((f) => f.key === k)).filter(Boolean).map((f) => item(fieldLabel(f.key), f.raw || "—", t("rv_from_field")));
  if (tb.shape === "no_total") return [item(t("rv_printed"), "—", t("rv_printed_none"), "na")];
  const out = [];
  if (tb.shape === "balance") {
    const rows = dataRows(tb), bal = tb.columns.find((c) => c.role === "balance");
    const last = bal && rows.length ? shown(rows[rows.length - 1].cells.find((c) => c.col === bal.key)) : "";
    if (tb.opening_balance) out.push(item(t("rv_opening"), ptValue(tb.opening_balance), tb.opening_balance.crop_ref ? t("rv_from_page", { p: n(tb.opening_balance.crop_ref.page + 1) }) : ""));
    out.push(item(t("rv_printed_closing"), last ? money(last.replace(/,/g, "")) : "—", t("rv_closing_src")));
  } else {
    const pt = tb.printed_total, sum = sumEntries(tb);
    out.push(item(t("rv_printed"), ptValue(pt), pt?.crop_ref ? t("rv_printed_src", { p: n(pt.crop_ref.page + 1) }) : pt ? "" : t("rv_printed_none")));
    if (sum) out.push(item(t("rv_sum"), money(sum.sum), t("rv_sum_src", { k: n(sum.k), n: n(sum.n) })));
  }
  const has = s.diff !== null && s.diff !== undefined;
  const zero = has && isZero(s.diff);
  // Green only with nothing open (the header rule); a zero difference with open flags stays neutral.
  out.push(item(t("rv_diff"), has ? [money(s.diff), zero && w === "ok" ? h("span", { html: icon("checkmark_circle_f") }) : null].filter(Boolean) : "—",
    has ? (zero ? t(w === "ok" ? "rv_diff_zero" : "rv_diff_pending") : "") : t("rv_diff_na"), has ? (zero ? (w === "ok" ? "good" : "") : "bad") : ""));
  return out;
}

/** Pages the Match bar shows with gaps and all their pins; flagged pages it can pin side by side. */
const ZIP_ROOM = 40, ZIP_PINS = 8;

function renderMatch() {
  const s = doc.summary, w = worst();
  const pinMap = pins();
  const flagged = new Set();
  for (const ref of pinMap.keys()) { const l = locate(ref); if (l) flagged.add(`${l.ti}/${l.ri}`); }
  // Pins sit above the page's segment. Too many pages for them to stay apart: only the current
  // flag's page keeps its pins, and the amber segments still show where the others are.
  const flaggedPages = doc.pages.filter((pg) => pageFlags(pg.i).length).length;
  const crowded = doc.pages.length > ZIP_ROOM && flaggedPages > ZIP_PINS;
  const pinPage = flagPage(currentFlag() || {});
  const segs = doc.pages.map((pg) => {
    const pp = pageFlags(pg.i);
    const sg = h("button", { class: `sg ${pp.length ? "w" : w === "ok" ? "ok" : ""}${pg.i === page ? " cur" : ""}`, title: t("rv_page", { i: n(pg.i + 1), n: n(doc.pages.length) }), "aria-label": t("rv_page", { i: n(pg.i + 1), n: n(doc.pages.length) }), onclick: () => showPage(pg.i) });
    if (pp.length && (!crowded || pg.i === pinPage)) sg.append(h("span", { class: "pins" }, ...pp.slice(0, 4).map(([, k]) => h("span", { class: "pin" }, n(k)))));
    return sg;
  });
  const tb = doc.tables[0];
  const stTitle = w === "ok" ? consistentText() : w === "grey" ? (docOnly() ? reason("mb_document") : t("rv_state_no_total")) : s.state === "empty" ? t("rv_state_empty") : t("rv_st_not_yet");
  const stSub = w === "ok" ? t("rv_st_done_sub", { rows: count("rv_rows", s.rows) })
    : s.state === "mismatch" && !s.open ? t("rv_st_mismatch_sub", { diff: ltr(money(s.diff)) })
      : w === "grey" ? t(docOnly() ? "rv_st_doc_sub" : "rv_st_no_total_sub") : s.state === "empty" ? reason("mb_empty") : t("rv_st_left", { n: n(s.open) });
  const open = openFlags();
  const cur = currentFlag();
  const ci = cur ? open.findIndex((f) => f.id === cur.id) : -1;
  const curPage = cur ? flagPage(cur) : null;
  els.match.textContent = "";
  els.match.className = `match ${w}`;
  els.match.append(...[
    h("div", { class: `st ${w}`, html: icon(STATE_ICON[w], 24) }, h("span", {}, stTitle, h("small", {}, stSub))),
    h("div", { class: "track" },
      h("span", { class: "tl" }, h("b", {}, t("rv_match")), " — ", docOnly() ? count("rv_pages", doc.pages.length) : t("rv_match_sub", { ok: n(s.rows - flagged.size), n: n(s.rows), p: count("rv_pages", doc.pages.length) })),
      h("div", { class: `zip${doc.pages.length > ZIP_ROOM ? " dense" : ""}` }, ...segs)),
    ...totalsItems(tb, s, w),
    h("div", { class: "checks" }, ...checksSummary()),
    h("div", { class: "next" },
      s.open ? h("button", { class: "btn primary", onclick: () => { cardHidden = false; nextFlag(1); } }, t("rv_next"), " ", h("kbd", {}, "F8"))
        : h("button", { class: "btn primary", onclick: () => emit("export", id) }, t("rv_export"), " ", h("kbd", {}, "Ctrl+E")),
      h("small", {}, s.open ? (ci >= 0 ? (curPage === null || curPage === undefined ? t("rv_next_pos_doc", { i: n(ci + 1), n: n(open.length) }) : t("rv_next_pos", { i: n(ci + 1), n: n(open.length), p: n(curPage + 1) })) : t("rv_st_left", { n: n(s.open) })) : t("rv_done_cta")))].filter(Boolean));
}

// ---------------------------------------------------------------- learned layouts

function paintLayout() {
  if (!els.layout) return;
  els.layout.textContent = "";
  els.layoutNote.textContent = "";
  if (!state.settings?.learn_layouts) return;
  if (layoutHint) els.layoutNote.append(" · ", t("rv_hint_layout"), ...(layoutHint.length ? [" · ", t("rv_hint_pairs"), " ", h("bdi", { dir: "ltr" }, layoutHint.join(" "))] : []));
  if (!doc.summary.open && doc.tables.length) els.layout.append(h("button", { class: "btn subtle sm", onclick: learnLayout }, t("rv_learn")));
}

async function loadLayoutHint() {
  layoutHint = null;
  paintLayout();
  if (!state.settings?.learn_layouts || !id) return;
  const forId = id;
  const r = await api.get(`/docs/${forId}/layout-hints`).catch(() => null);
  if (forId !== id || !r) return;
  const mine = r.tables.filter((x) => x.source === "learned");
  layoutHint = mine.length ? [...new Set(mine.flatMap((x) => x.confusables.map((c) => c.pair)))].slice(0, 5) : null;
  paintLayout();
}

async function learnLayout() {
  try {
    const r = await api.post(`/docs/${id}/learn-layout`);
    toast(r.learned.length ? t("rv_learned") : t("rv_learn_none"), !r.learned.length);
    await loadLayoutHint();
  } catch (e) {
    const known = { learn_off: "rv_learn_off", open_flags: "rv_learn_open" }[e.code];
    toast(known ? t(known) : t("rv_learn_failed", { e: e.message }), true);
  }
}

// ---------------------------------------------------------------- flag card

function currentFlag() {
  if (cardHidden) return null;
  if (selFlag) {
    const s = doc.flags.find((x) => x.id === selFlag && isOpen(x));
    if (s) return s;
  }
  const f = focused();
  return f ? openAt(f.ref)[0] || null : null;
}

/** Select a non-cell flag (table, field or block): switch to the view that shows it. */
function selectFlag(f) {
  cardHidden = false;
  selFlag = f.id;
  const tg = targetOf(f);
  docSel = tg && (tg.kind === "field" || tg.kind === "word") ? f.cell : null;
  if ((fieldOf(f) || blockOf(f) >= 0) && hasDocView() && paneView !== "doc") { paneView = "doc"; renderPane(); }
  if (paneView === "doc") renderDoc();
  const p = flagPage(f);
  if (p !== null && p !== undefined && p !== page) showPage(p); else drawBoxes();
  placeFly();
  renderMatch();
}

function diffDigits(a, b, el) {
  if (!b || a.length !== b.length) { el.append(a); return; }
  for (let i = 0; i < a.length; i++) el.append(a[i] !== b[i] ? h("span", { class: "diffdig" }, a[i]) : a[i]);
}

/** Words of the page that fall inside a crop (for a block flag's "original"). */
function wordsAt(cr) {
  return (pageOf(cr?.page)?.words || []).filter((w) => overlap(w.bbox, cr.bbox)).map((w) => w.text);
}

function placeFly() {
  root.querySelector(".fly")?.remove();
  els.fly = null;
  const fl = currentFlag();
  if (!fl || editing) return;
  const pinNo = pinIds().get(fl.id);
  const cellInfo = isCellFlag(fl) ? cellOf(fl.cell) : null;
  const field = fieldOf(fl), word = wordOf(fl);
  const bi = blockOf(fl);
  const tableId = targetOf(fl)?.kind === "table" ? fl.cell : null;
  const onPage = wholePage(fl);
  const where = onPage !== null ? t("rv_page_flag", { p: n(onPage + 1) }) : cellInfo ? (cellInfo.ri >= 0 ? t("rv_where", { row: n(cellInfo.ri + 1), col: colName(cellInfo.col) }) : t("rv_where_sub", { col: colName(cellInfo.col) }))
    : tableId && doc.tables.find((x) => x.id === tableId)?.printed_total && fl.check === "totals" ? t("rv_printed")
    : field ? fieldLabel(field.key) : word ? (bi >= 0 ? t(`blk_${doc.blocks[bi].kind}`) : t("rv_word")) : bi >= 0 ? t(`blk_${doc.blocks[bi].kind}`) : tableId ? t("rv_table_flag") : t("rv_doc_flag");
  const ptab = tableId ? doc.tables.find((x) => x.id === tableId) : null;
  const ptot = ptab?.printed_total?.crop_ref && fl.crop_ref && overlap(ptab.printed_total.crop_ref.bbox, fl.crop_ref.bbox) ? ptab.printed_total : null;
  const orig = cellInfo ? cellInfo.cell?.raw ?? "" : field ? field.raw : word ? word.text : ptot ? ptot.raw : bi >= 0 && fl.crop_ref ? wordsAt(fl.crop_ref).join(" ") : "";
  const editable = cellInfo ? cellInfo.ri >= 0 && focused()?.ref === fl.cell : !!(field || word);
  const isMoney = cellInfo ? MONEY.has(cellInfo.col.role) : field?.value?.t === "money";
  const sugg = fl.suggestion && isMoney && /^-?\d+(\.\d+)?$/.test(fl.suggestion) ? money(fl.suggestion) : fl.suggestion;
  const cr = cellInfo ? fl.crop_ref || cellInfo.cell?.crop_ref : cropOf(fl);
  const crop = h("div", { class: "crop" }, h("div", { class: "img" }), cr ? h("div", { class: "cap" }, t("rv_from_scan", { p: n(cr.page + 1) })) : null);
  const origEl = h("span", { class: "mono", dir: "auto" }), suggEl = h("span", { class: "mono", dir: "auto" });
  diffDigits(orig || "—", sugg, origEl);
  if (sugg) diffDigits(sugg, orig, suggEl);
  const val = cellInfo?.cell?.value || field?.value;
  const scale = val?.t === "money" ? val.scale : 0;
  const acts = h("div", { class: "acts" },
    sugg ? h("button", { class: "btn ok", onclick: () => decide(fl.id, "accept") }, h("span", { html: icon("checkmark") }), " ", t("rv_accept"), " ", h("span", { class: "num" }, sugg), " ", h("kbd", {}, "Enter")) : null,
    h("button", { class: "btn", onclick: () => decide(fl.id, "keep") }, t(onPage !== null ? "rv_page_seen" : "rv_keep"), " ", h("kbd", {}, "Esc")),
    editable ? h("button", { class: "btn subtle", onclick: () => startEdit() }, h("span", { html: icon("edit") }), " ", t("rv_edit"), " ", h("kbd", {}, "F2")) : null);
  const evidence = cellInfo || field || word || (bi >= 0 && orig) || cr;
  const fly = h("div", { class: "fly", role: "dialog", "aria-label": t("rv_needs"), "data-flag": fl.id },
    h("span", { class: "beak" }),
    h("h4", {}, pinNo ? h("span", { class: "pin sel" }, n(pinNo)) : h("span", { html: icon("warning_f") }), " ", t("rv_needs"), h("span", { class: "where" }, " · ", where),
      h("button", { class: "btn icon subtle x", "aria-label": t("rv_close"), onclick: () => { cardHidden = true; placeFly(); renderMatch(); }, html: icon("dismiss") })),
    evidence ? h("div", { class: "ev" }, crop,
      h("div", { class: "cmp" },
        h("span", { class: "k" }, t("rv_original")), h("span", { class: "v orig" }, origEl),
        sugg ? h("span", { class: "arrow" }, "↓") : null,
        sugg ? h("span", { class: "k" }, t("rv_suggestion")) : null,
        sugg ? h("span", { class: "v sugg" }, suggEl) : null)) : null,
    h("div", { class: "why", dir: "auto" }, h("b", {}, t("rv_why")), " ", why(fl), sugg || onPage !== null ? null : h("div", { class: "faint" }, t("rv_no_suggestion"))),
    fl.impact_minor || fl.confusable?.length ? h("div", { class: "chips" },
      fl.impact_minor ? h("span", { class: "chip warn" }, t("rv_impact", { v: "" }), h("span", { class: "num" }, money(minorToDec(fl.impact_minor, scale)))) : null,
      fl.confusable?.length ? h("span", { class: "chip" }, t("rv_confusable"), " ", ...fl.confusable.map((c) => h("span", { class: "mono cf" }, c))) : null) : null,
    acts,
    h("div", { class: "foot", html: icon("lock_closed", 12) }, " ", t("rv_foot")));
  els.tpane.append(fly);
  els.fly = fly;
  els.live.textContent = `${t("rv_needs")}: ${where}. ${why(fl)}`;
  positionFly();
  if (cr) cropUrl(cr).then((u) => { if (fly.isConnected) { crop.firstChild.append(h("img", { src: u, alt: "" })); positionFly(); } }).catch(() => {});
}

/** Put the card next to its anchor (the focused cell, or the flagged field/word): below it,
 *  or above when there is no room; table-level flags sit at the bottom of the pane. */
function positionFly() {
  const fly = els.fly;
  if (!fly?.isConnected) return;
  const pane = els.tpane.getBoundingClientRect();
  const fl = currentFlag();
  const anchorEl = !fl ? null : isCellFlag(fl) ? (focused()?.ref === fl.cell ? els.tbl.querySelector("td.cur") : null) : els.tpane.querySelector(`[data-anchor="${CSS.escape(fl.id)}"]`);
  const fw = fly.offsetWidth, fh = fly.offsetHeight;
  const beak = fly.querySelector(".beak");
  if (!anchorEl) {
    fly.style.top = `${Math.max(48, pane.height - fh - 50)}px`;
    fly.style.left = `${(pane.width - fw) / 2}px`;
    beak.hidden = true;
    return;
  }
  const c = anchorEl.getBoundingClientRect();
  const cx = c.left + c.width / 2 - pane.left;
  const left = Math.max(8, Math.min(pane.width - fw - 8, cx - fw / 2));
  const below = c.bottom - pane.top + 10;
  const up = below + fh > pane.height - 8 && c.top - pane.top - fh - 10 > 40;
  const top = up ? c.top - pane.top - fh - 10 : below;
  fly.style.left = `${left}px`;
  fly.style.top = `${Math.max(48, Math.min(top, pane.height - fh - 8))}px`;
  beak.hidden = false;
  beak.className = `beak ${up ? "down" : "up"}`;
  beak.style.left = `${Math.max(12, Math.min(fw - 24, cx - left - 6))}px`;
}

// ---------------------------------------------------------------- actions

async function post(body) {
  return api.post(`/docs/${id}/decide`, body);
}

/** One server change at a time: a key pressed while one is in flight does nothing. */
let busy = false;
async function once(fn) {
  if (busy) return false;
  busy = true;
  try { return await fn(); } finally { busy = false; }
}
const targetOfId = (fid) => doc.flags.find((x) => x.id === fid)?.cell ?? null;

/** After a decision, go to the flag that followed it in review order (not "the cell's next flag"). */
function advanceFrom(order, pos) {
  const open = new Map(openFlags().map((f) => [f.id, f]));
  for (let k = 1; k <= order.length; k++) {
    const f = open.get(order[(pos + k) % order.length]);
    if (f) { goToFlag(f); return; }
  }
  if (open.size) goToFlag(openFlags()[0]); else { selFlag = null; placeFly(); renderMatch(); }
}

function decide(flag, action, raw) { return once(() => decideNow(flag, action, raw)); }
async function decideNow(flag, action, raw) {
  const order = openFlags().map((f) => f.id), pos = Math.max(0, order.indexOf(flag));
  const target = targetOfId(flag);
  try {
    doc = await post({ flag, action, raw });
    undo.push({ flags: [flag], action, raw, target });
    redo.length = 0;
    selFlag = null;
    refresh();
    advanceFrom(order, pos);
  } catch (e) {
    toast(e.message === "unparsed" ? t("rv_edit_bad") : e.message, true);
    return false;
  }
  return true;
}

function refresh() {
  state.doc = doc;
  emit("doc-changed", doc, id);
  paintHeader();
  if (paneView === "doc") renderDoc(); else renderGrid();
  renderMatch();
  renderNotes();
  renderThumbs();
  drawBoxes();
  placeFly();
}

/** Where a note is, in words: column and row, field, word, table or the whole document. */
function noteWhere(f) {
  const tg = targetOf(f);
  if (tg?.kind === "cell") { const c = cellOf(f.cell); return c ? t("rv_note_cell", { col: colName(c.col), r: n(c.ri + 1) }) : t("rv_note_table"); }
  if (tg?.kind === "field") return fieldLabel(tg.key);
  if (tg?.kind === "word") return t("rv_word");
  if (wholePage(f) !== null) return t("rv_page_flag", { p: n(wholePage(f) + 1) });
  return tg ? t("rv_note_table") : t("rv_note_doc");
}
const NOTES_SHOWN = 4;
/** Info notes, grey, under the Match bar (hidden when there are none). A click shows the target. */
function renderNotes() {
  if (!els.notes) return;
  const notes = index().notes;
  els.notes.hidden = !notes.length;
  els.notes.textContent = "";
  if (!notes.length) return;
  els.notes.append(h("span", { class: "k", html: icon("info", 14) }, " ", count("rv_notes", notes.length)),
    ...notes.slice(0, NOTES_SHOWN).map((f) => h("button", { class: "note", "data-note": f.id, title: why(f),
      onclick: () => { cardHidden = true; showTarget(f.cell, f.crop_ref ?? (wholePage(f) !== null ? { page: wholePage(f) } : null)); placeFly(); } }, h("b", {}, noteWhere(f)), " — ", h("span", { dir: "auto" }, why(f)))),
    notes.length > NOTES_SHOWN ? h("span", { class: "more", title: notes.slice(NOTES_SHOWN).map((f) => `${noteWhere(f)} — ${why(f)}`).join("\n") }, t("rv_notes_more", { n: n(notes.length - NOTES_SHOWN) })) : "");
}

/** A decision call failed: say so, and show the server's current document. */
async function resync(e) {
  toast(t("rv_undo_failed", { e: e.message }), true);
  try { doc = await api.get(`/docs/${id}`); } catch { /* keep what we have */ }
  refresh();
}

function undoLast() { return once(undoNow); }
async function undoNow() {
  const last = undo.pop();
  if (!last) return;
  try {
    for (const f of last.flags) doc = await post({ flag: f, action: "reopen" });
  } catch (e) {
    undo.push(last); // nothing moves; reload the server's truth (a batch may be half done)
    await resync(e);
    return;
  }
  redo.push(last);
  cardHidden = false;
  refresh();
  revealUndone(last);
}
/** Ctrl+Z: the undone flag becomes the selected one (card and Enter act on it), in whichever view
 *  shows it. Undoing a user edit removes its flag: then its target is shown, with nothing selected. */
function revealUndone(last) {
  const f = doc.flags.find((x) => x.id === last.flags[0] && isOpen(x));
  if (f) { goToFlag(f); return; }
  showTarget(last.target);
}
/** Show a target (cell, field or word) with nothing selected: an undone user edit, or a note. */
function showTarget(target, crop = null) {
  const tg = targetOf({ cell: target });
  if (!tg || tg.kind === "table") { if (crop && crop.page !== page) showPage(crop.page); return; }
  if (tg.kind === "cell") {
    const loc = locate(target);
    if (!loc) return;
    if (paneView !== "table") { paneView = "table"; renderPane(); }
    if (filter !== "all" && !visibleRows(loc.ti).includes(loc.ri)) { filter = "all"; paintHeader(); renderGrid(); }
    setFocus(loc);
    renderMatch();
  } else if (tg.kind === "field" || tg.kind === "word") {
    selFlag = null;
    docSel = target;
    if (hasDocView() && paneView !== "doc") { paneView = "doc"; renderPane(); } else renderDoc();
    const p = tg.kind === "word" ? tg.page : (doc.fields || []).find((x) => x.key === tg.key)?.crop_ref?.page;
    if (p !== undefined && p !== null && p !== page) showPage(p); else drawBoxes();
    placeFly();
    renderMatch();
  }
}
function redoLast() { return once(redoNow); }
async function redoNow() {
  const r = redo.pop();
  if (!r) return;
  try {
    for (const f of r.flags) doc = await post({ flag: f, action: r.action, raw: r.raw });
  } catch (e) {
    redo.push(r);
    await resync(e);
    return;
  }
  undo.push(r);
  refresh();
}

function nextFlag(dir, quiet = false) {
  const open = openFlags();
  if (!open.length) { selFlag = null; placeFly(); renderMatch(); if (!quiet) toast(t("rv_none_left")); return; }
  const cur = currentFlag();
  let i = cur ? open.findIndex((f) => f.id === cur.id) : -1;
  i = i < 0 ? (dir > 0 ? 0 : open.length - 1) : (i + dir + open.length) % open.length;
  goToFlag(open[i]);
}

/** Show flag f: focus its cell (table view) or select it in the document view. */
function goToFlag(f) {
  cardHidden = false;
  // Keys go to the review, not to the button that was clicked (Enter must accept, not click again).
  const ae = document.activeElement;
  if (control(ae) && !ae.closest(".fly")) (paneView === "doc" && !isCellFlag(f) ? els.docv : els.tbl)?.focus({ preventScroll: true });
  const loc = isCellFlag(f) ? locate(f.cell) : null;
  if (loc) {
    if (paneView !== "table") { paneView = "table"; renderPane(); }
    if (filter !== "all" && !visibleRows(loc.ti).includes(loc.ri)) { filter = "all"; paintHeader(); renderGrid(); }
    setFocus(loc, false, f.id);
    renderMatch();
  } else selectFlag(f);
}

function setFocus(f, extend = false, sel = null) {
  if (!extend) anchor = null;
  else if (!anchor) anchor = { ...focus };
  focus = f;
  selFlag = sel;
  markFocus();
  const p = focusedPage();
  if (p !== undefined && p !== page) showPage(p); else drawBoxes();
  placeFly();
}

function move(dr, dc, extend) {
  const tb = doc.tables[focus.ti];
  if (!tb) return;
  cardHidden = false;
  const vis = visibleRows(focus.ti);
  if (!vis.length) return;
  const k = Math.max(0, Math.min(vis.length - 1, Math.max(vis.indexOf(focus.ri), 0) + dr));
  const ci = Math.max(0, Math.min(tb.columns.length - 1, focus.ci + dc));
  setFocus({ ti: focus.ti, ri: vis[k], ci }, extend);
  renderMatch();
}

/** Edit through the target's flag when it has one, otherwise as a user edit (POST /user-edit):
 *  both keep the original and are undoable (Reopen). */
function commitEdit(target, raw) {
  const cur = currentFlag();
  const fl = (cur?.cell === target ? cur : null) || openAt(target)[0];
  // Re-editing a decided flag would make its undo wipe the fix accepted before: a user edit
  // is a flag of its own instead.
  return fl ? decide(fl.id, "edit", raw) : userEdit(target, raw);
}

function userEdit(target, raw) { return once(() => userEditNow(target, raw)); }
async function userEditNow(target, raw) {
  try {
    const before = new Set(doc.flags.map((x) => x.id));
    const r = await api.post(`/docs/${id}/user-edit`, { target, raw });
    doc = r.doc ?? r;
    const uf = doc.flags.find((x) => x.check === "user" && x.cell === target && !before.has(x.id));
    if (uf) { undo.push({ flags: [uf.id], action: "edit", raw, target }); redo.length = 0; }
    refresh();
    return true;
  } catch (e) {
    toast(e.message === "unparsed" ? t("rv_edit_bad") : t("rv_user_edit_failed", { e: e.message }), true);
    return false;
  }
}

function startEdit() {
  if (paneView === "doc") { editDocTarget(); return; }
  const f = focused();
  if (!f) return;
  const td = els.tbl.querySelector(`td.cur[data-ti="${focus.ti}"][data-ri="${focus.ri}"][data-ci="${focus.ci}"]`);
  if (!td) return; // the row is filtered out: nothing to edit in place
  editing = true;
  root.querySelector(".fly")?.remove();
  const input = h("input", { class: "text cell-edit", value: shown(f.cell), dir: NUMERIC.has(f.col.role) ? "ltr" : "auto", "aria-label": t("rv_edit") });
  td.textContent = "";
  td.append(input);
  input.focus();
  input.select();
  const stop = () => { editing = false; renderGrid(); placeFly(); els.tbl.focus({ preventScroll: true }); };
  input.addEventListener("keydown", async (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      e.stopPropagation();
      editing = false;
      if (await commitEdit(f.ref, input.value)) els.tbl.focus({ preventScroll: true });
      else { editing = true; input.focus(); }
    } else if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      stop();
    }
  });
  input.addEventListener("blur", () => { if (editing) stop(); });
}

/** F2 in the document view: edit the selected field or flagged word in a small dialog. */
async function editDocTarget() {
  const cur = currentFlag();
  const ct = targetOf(cur);
  const target = docSel || (ct && (ct.kind === "field" || ct.kind === "word") ? cur.cell : null);
  if (!target) { toast(t("rv_edit_pick")); return; }
  const tg = targetOf({ cell: target });
  const field = tg.kind === "field" ? (doc.fields || []).find((x) => x.key === tg.key) : null;
  const word = tg.kind === "word" ? pageOf(tg.page)?.words?.[tg.i] : null;
  if (!field && !word) return;
  const value = field ? (field.fix ? field.fix.raw : field.raw) : word.fix ? word.fix.raw : word.text;
  const raw = await modal((box, close) => {
    const input = h("input", { class: "text", value, dir: "auto", autofocus: true, "aria-label": t("rv_edit"),
      onkeydown: (e) => { if (e.key === "Enter") { e.preventDefault(); close(input.value); } } });
    box.append(h("h2", {}, t("rv_edit"), " · ", field ? fieldLabel(field.key) : t("rv_word")),
      h("div", { class: "rv-edit-orig" }, t("rv_original"), ": ", h("bdi", { class: "mono" }, field ? field.raw : word.text)), input,
      h("div", { class: "acts" }, h("button", { class: "btn", onclick: () => close(null) }, t("common_cancel")), h("button", { class: "btn primary", onclick: () => close(input.value) }, t("rv_save"))));
    setTimeout(() => { input.focus(); input.select(); });
  });
  if (raw !== null && raw !== undefined && raw !== value) await commitEdit(target, raw);
}

async function acceptAll() {
  const fl = currentFlag();
  if (!fl || !fl.suggestion) return;
  // The server decides which suggestions accept-all may take: a separator reading that the same
  // font can swap across the document, or a column whose suggestions go both ways, is held for
  // review one by one. Ask it first, so the count shown is what it will do.
  let plan;
  try {
    plan = await api.post(`/docs/${id}/accept-all`, { check: fl.check, reason: fl.reason, dry_run: true });
  } catch (e) { toast(e.message, true); return; }
  const take = new Set((plan.accepted || []).map(String));
  const held = (plan.held || []).length;
  const same = doc.flags.filter((f) => take.has(String(f.id)));
  if (!same.length) { toast(t("rv_accept_all_none", { k: n(held) })); return; }
  const ok = await modal((box, close) => {
    box.append(h("h2", {}, t("rv_accept_all_q", { n: n(same.length), rule: why(fl) })),
      held ? h("p", {}, t("rv_accept_all_held", { k: n(held) })) : "",
      h("div", { class: "acts" }, h("button", { class: "btn", onclick: () => close(false) }, t("common_cancel")), h("button", { class: "btn ok", autofocus: true, onclick: () => close(true) }, t("rv_accept"))));
  });
  if (!ok) return;
  await once(async () => {
    try {
      const r = await api.post(`/docs/${id}/accept-all`, { check: fl.check, reason: fl.reason });
      doc = r.doc;
      // Undo reopens exactly the flags the server accepted: its list, or (older servers that send
      // a count) the ones it now reports as accepted.
      const ids = Array.isArray(r.accepted) ? r.accepted.map(String)
        : same.map((f) => f.id).filter((fid) => doc.flags.find((x) => x.id === fid)?.status === "accepted");
      if (ids.length) { undo.push({ flags: ids, action: "accept", target: targetOfId(ids[0]) }); redo.length = 0; }
      // Flags the server skipped (e.g. changed since the count was shown) stay open for review.
      const skipped = Array.isArray(r.skipped) ? r.skipped.length : 0;
      toast(skipped ? t("rv_accepted_skipped", { n: n(ids.length), k: n(skipped) }) : t("rv_accepted_n", { n: n(ids.length) }));
      refresh();
      nextFlag(1, true);
    } catch (e) { toast(e.message, true); }
  });
}

function copyText(s) {
  if (navigator.clipboard?.writeText) return navigator.clipboard.writeText(s).catch(() => copyFallback(s));
  copyFallback(s);
}
function copyFallback(s) {
  const ta = h("textarea", { class: "sr" });
  ta.value = s;
  document.body.append(ta);
  ta.select();
  document.execCommand("copy");
  ta.remove();
}

/** Ctrl+C: the selected cells as TSV of the values as shown (raw text, no formatting). */
function copySelection() {
  const tb = doc.tables[focus.ti];
  const [a, b] = selection();
  const vis = visibleRows(focus.ti).filter((ri) => ri >= a.ri && ri <= b.ri);
  const rows = dataRows(tb);
  const lines = vis.map((ri) => tb.columns.slice(a.ci, b.ci + 1).map((col) => shown(rows[ri].cells.find((c) => c.col === col.key)).replace(/[\t\r\n]/g, " ")).join("\t"));
  copyText(lines.join("\r\n"));
  toast(t("rv_copied", { n: n(vis.length * (b.ci - a.ci + 1)) }));
}

function findNext(q) {
  if (!q) return;
  for (const td of els.tbl.querySelectorAll("td.hit")) td.classList.remove("hit");
  // The value and the original beside it are searched; the word «Original» itself is not.
  const text = (td) => { const k = td.querySelector(".orig .k")?.textContent; return k ? td.textContent.replace(k, " ") : td.textContent; };
  const all = [...els.tbl.querySelectorAll("td[data-ri]")].filter((td) => text(td).includes(q));
  all.forEach((td) => td.classList.add("hit"));
  const after = all.find((td) => +td.dataset.ti > focus.ti || (+td.dataset.ti === focus.ti && (+td.dataset.ri > focus.ri || (+td.dataset.ri === focus.ri && +td.dataset.ci > focus.ci)))) || all[0];
  if (after) setFocus({ ti: +after.dataset.ti, ri: +after.dataset.ri, ci: +after.dataset.ci });
}

async function lens(show) {
  root.querySelector(".lens")?.remove();
  if (!show) return;
  const f = focused();
  if (!f?.cell?.crop_ref) return;
  const box = h("div", { class: "lens", role: "img", "aria-label": shown(f.cell) }, h("span", { class: "cap" }, t("rv_from_scan", { p: n(f.cell.crop_ref.page + 1) })));
  root.append(box);
  try { box.prepend(h("img", { src: await cropUrl(f.cell.crop_ref), alt: "" })); } catch { box.remove(); }
}

export const KEYS = [["← → ↑ ↓", "k_move"], ["F8 / Shift+F8", "k_flag"], ["Enter", "k_accept"], ["Esc", "k_keep"], ["F2", "k_edit"], ["Ctrl+Shift+Enter", "k_all"],
  ["Space", "k_lens"], ["Ctrl+C", "k_copy"], ["Ctrl+Z / Ctrl+Y", "k_undo"], ["Ctrl+O", "k_open"], ["Ctrl+V", "k_paste"], ["Ctrl+E", "k_export"], ["Ctrl+B", "k_boxes"],
  ["Ctrl+= / Ctrl+- / Ctrl+0", "k_zoom"], ["F6", "k_panes"], ["Ctrl+F", "k_find"], ["Ctrl+,", "k_settings"], ["F1", "k_help"]];

export function showShortcuts() {
  if (document.querySelector(".modal-back")) return;
  modal((box, close) => box.append(h("h2", {}, t("rv_keys")), h("table", { class: "keys-table" }, ...KEYS.map(([k, s]) => h("tr", {}, h("td", {}, h("kbd", {}, k)), h("td", {}, t(s))))),
    h("div", { class: "acts" }, h("button", { class: "btn primary", onclick: () => close() }, t("common_close")))));
}

// ---------------------------------------------------------------- feature

/** Text entry has focus: keys belong to it (Esc, arrows, Space, Enter, Ctrl+C/Z/Y…). */
const typing = (el) => !!el && (el.matches?.("input, textarea, select") || el.isContentEditable);
/** A focused control: Space/Enter activate it; arrows move within it. */
const control = (el) => !!el?.closest?.('button, a[href], [role="button"], [role="tab"], [role="switch"], [role="radio"], [role="slider"]');

function onKey(e) {
  if (state.view !== "review" || !doc || editing || document.querySelector(".modal-back")) return false;
  const tgt = e.target instanceof Element ? e.target : document.activeElement;
  if (typing(tgt) && e.key !== "F8") return false;
  const k = e.key;
  if (control(tgt) && (k === " " || k === "Enter" || k.startsWith("Arrow"))) return false;
  const rtl = doc.tables[focus.ti]?.dir !== "ltr";
  if (paneView === "doc" && k.startsWith("Arrow")) return false;
  if (k === "ArrowLeft") { move(0, rtl ? 1 : -1, e.shiftKey); return true; }
  if (k === "ArrowRight") { move(0, rtl ? -1 : 1, e.shiftKey); return true; }
  if (k === "ArrowUp") { move(-1, 0, e.shiftKey); return true; }
  if (k === "ArrowDown") { move(1, 0, e.shiftKey); return true; }
  if (k === "F8") { cardHidden = false; nextFlag(e.shiftKey ? -1 : 1); return true; }
  if (k === "F2") { startEdit(); return true; }
  if (k === "F6") { (document.activeElement === els.tbl ? els.sheet : els.tbl).focus(); return true; }
  if (k === "Enter" && e.ctrlKey && e.shiftKey) { acceptAll(); return true; }
  if (k === "Enter") {
    const fl = currentFlag();
    if (fl?.suggestion) decide(fl.id, "accept"); else move(1, 0, false);
    return true;
  }
  if (k === " ") { if (!e.repeat) lens(true); return true; }
  if (!e.ctrlKey) return false;
  const lk = k.toLowerCase();
  if (lk === "c" && !window.getSelection()?.toString()) { copySelection(); return true; }
  if (lk === "z") { undoLast(); return true; }
  if (lk === "y") { redoLast(); return true; }
  if (lk === "e") { emit("export", id); return true; }
  if (lk === "b") { toggleBoxes(); return true; }
  if (lk === "f") { els.find.focus(); return true; }
  if (k === "=" || k === "+") { setZoom(zoomNow() * 1.2); return true; }
  if (k === "-") { setZoom(zoomNow() / 1.2); return true; }
  if (k === "0") { setZoom(0); return true; }
  return false;
}

export default {
  name: "review",
  view: true,
  init(c) {
    ctx = c;
    root = c.root;
    on("doc", (d, docId) => {
      doc = d;
      id = docId;
      state.doc = d;
      state.docId = docId;
      focus = { ti: 0, ri: 0, ci: 0 };
      anchor = null; selFlag = null; cardHidden = false; filter = "all"; zoom = 0; page = 0;
      paneView = d.tables.length ? "table" : "doc";
      undo.length = 0;
      redo.length = 0;
      ctx.show("review");
      layoutHint = null;
      render();
      syncNavPrivacy(d.privacy || "local", d.provider);
      if (d.summary.open) nextFlag(1, true);
      loadLayoutHint();
    });
    on("review-next", () => { if (doc) { ctx.show("review"); cardHidden = false; nextFlag(1, true); } });
    on("relabel", () => { if (doc) render(); });
    on("settings", () => { if (doc) loadLayoutHint(); });
    on("view", (v) => { if (v === "review" && doc && !els.match?.isConnected) render(); else if (v === "review" && doc) setTimeout(() => { setZoom(zoom, true); positionFly(); }); });
    window.addEventListener("resize", () => { if (doc && state.view === "review") { setZoom(zoom, true); positionFly(); } });
    document.addEventListener("keyup", (e) => { if (e.key === " ") lens(false); });
  },
  onKey,
  help: showShortcuts,
  onEscape(e) {
    if (state.view !== "review" || !doc || editing) return false;
    // Esc in the search box (or any text entry) must never record a decision.
    if (typing(e?.target instanceof Element ? e.target : document.activeElement)) return false;
    const fl = currentFlag();
    if (fl) { decide(fl.id, "keep"); return true; }
    return false;
  },
};
