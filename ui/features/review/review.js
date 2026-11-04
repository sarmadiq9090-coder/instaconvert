// Review: the page with cell boxes, the linked table, the flag card and the Match bar.
// Nothing changes until the user decides; every decision goes to the server
// (model::apply_decision keeps the original) and all checks re-run.
// Keymap (ENGINEERING.md §8): arrows, F8/Shift+F8, Enter, Esc, F2, Ctrl+Shift+Enter,
// Space (hold) lens, Ctrl+C, Ctrl+Z/Y, Ctrl+E, Ctrl+B, Ctrl+±/0, F6, Ctrl+F, F1.
// Cross-feature: listens to "doc"; calls export's openExport() through the "export" event.
import { api } from "../../core/api.js";
import { state, on, emit } from "../../core/state.js";
import { registerStrings, t, reason, n } from "../../core/i18n.js";
import { h, toast, modal } from "../../core/dom.js";
import { icon } from "../../core/icons.js";
import strings from "./strings.js";

registerStrings("review", strings);

const MONEY = new Set(["amount", "debit", "credit", "balance"]);
const NUMERIC = new Set(["amount", "debit", "credit", "balance", "serial", "date"]);

let root, ctx;
let doc = null, id = null;
let focus = { ti: 0, ri: 0, ci: 0 };
let anchor = null; // selection anchor for Shift+arrows
let page = 0, zoom = 1, boxes = true;
let editing = false;
const undo = [], redo = [];
const pageUrls = new Map(), cropUrls = new Map();
let els = {};

// ---------------------------------------------------------------- data helpers

const dataRows = (tb) => tb.rows.filter((r) => r.kind !== "subtotal");
const cellRef = (tb, row, col) => `${tb.id}/${row.id}/${col.key}`;
const shown = (c) => (c?.fix ? c.fix.raw : c?.raw ?? "");
const openFlags = () => doc.flags.filter((f) => f.status === "open");
function flagsAt(ref) { return doc.flags.filter((f) => f.cell === ref); }
function openAt(ref) { return flagsAt(ref).filter((f) => f.status === "open"); }

/** Pin numbers: open flags in review order, 1-based. */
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

function locate(ref) {
  const [tid, rid, ck] = (ref || "").split("/");
  const ti = doc.tables.findIndex((x) => x.id === tid);
  if (ti < 0) return null;
  const tb = doc.tables[ti];
  const ri = dataRows(tb).findIndex((r) => r.id === rid);
  const ci = tb.columns.findIndex((c) => c.key === ck);
  return ri < 0 ? { ti, ri: 0, ci: 0 } : { ti, ri, ci: Math.max(ci, 0) };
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

// ---------------------------------------------------------------- render

function stateKey() {
  const s = doc.summary;
  if (s.state === "consistent") return s.match_bar === "mb_consistent_balance" ? "rv_state_consistent_balance" : "rv_state_consistent";
  return `rv_state_${s.state}`;
}
function stateClass() {
  return { consistent: "ok", open: "warn", mismatch: "bad", no_total: "", empty: "bad" }[doc.summary.state] ?? "";
}

function render() {
  root.textContent = "";
  if (!doc) return;
  const s = doc.summary;
  const name = doc.source.name || "—";
  els.state = h("span", { class: `chip state ${stateClass()}`, html: icon(s.state === "consistent" ? "checkmark_circle_f" : "warning_f") }, " ", t(stateKey(), { n: n(s.open) }));
  const cmd = h("div", { class: "cmd" },
    h("div", { class: "file" }, h("span", { class: "fi", html: icon(doc.source.kind === "image" ? "image" : "document_pdf", 20) }),
      h("span", {}, h("b", { dir: "auto" }, name), h("small", {}, `${t("rv_pages", { n: n(doc.source.pages) })} · ${t("rv_rows", { n: n(s.rows) })}`))),
    h("span", { class: "grow" }), els.state,
    h("button", { class: "btn", onclick: () => ctx.show("home"), html: icon("home") }, " ", t("rv_back")),
    h("button", { class: "btn primary", onclick: () => emit("export", id), html: icon("arrow_download") }, " ", t("rv_export"), " ", h("kbd", {}, "Ctrl+E")));

  // Page pane.
  els.pageBox = h("div", { class: "page" });
  els.canvas = h("div", { class: "canvas", tabindex: "0" }, els.pageBox);
  els.pageLbl = h("span", { class: "lbl" });
  const ipane = h("div", { class: "pane ipane" },
    h("div", { class: "bar" }, els.pageLbl, h("span", { class: "grow" }),
      h("button", { class: "btn icon subtle", title: "Ctrl+-", onclick: () => setZoom(zoom / 1.2), html: icon("zoom_out") }),
      h("button", { class: "btn icon subtle", title: "Ctrl+=", onclick: () => setZoom(zoom * 1.2), html: icon("zoom_in") }),
      h("button", { class: "btn icon subtle", title: t("rv_boxes") + " (Ctrl+B)", onclick: () => { boxes = !boxes; drawBoxes(); }, html: icon("table_simple") }),
      h("button", { class: "btn icon subtle", onclick: () => showPage(page - 1), html: icon("chevron_right") }),
      h("button", { class: "btn icon subtle", onclick: () => showPage(page + 1), html: icon("chevron_left") })),
    els.canvas);

  // Table pane.
  els.find = h("input", { class: "search text", type: "search", placeholder: t("rv_find"), onkeydown: (e) => { if (e.key === "Enter") { e.preventDefault(); findNext(els.find.value); } } });
  els.tbl = h("div", { class: "tbl", tabindex: "0" });
  const tpane = h("div", { class: "pane tpane" }, h("div", { class: "bar" }, h("span", { class: "lbl" }, t("rv_table")), h("span", { class: "grow" }), els.find), els.tbl);
  els.stage = h("div", { class: "stage" }, ipane, tpane);
  els.match = h("div", { class: "match" });
  root.append(cmd, els.stage, els.match);
  renderGrid();
  renderMatch();
  showPage(focusedPage() ?? 0);
  placeFly();
}

function renderGrid() {
  const pinMap = pins();
  els.tbl.textContent = "";
  doc.tables.forEach((tb, ti) => {
    const table = h("table", { class: "grid", role: "grid", dir: tb.dir === "rtl" ? "rtl" : "ltr" });
    const head = h("tr", {}, h("th", { class: "idx" }, "#"), ...tb.columns.map((c) => h("th", { class: MONEY.has(c.role) ? "amt" : "" }, h("span", { dir: "auto" }, c.header || reason(`col_${c.role}`)), h("small", {}, reason(`col_${c.role}`)))));
    table.append(h("thead", {}, head));
    const body = h("tbody");
    dataRows(tb).forEach((row, ri) => {
      const tr = h("tr", {}, h("td", { class: "idx" }, n(ri + 1)));
      tb.columns.forEach((col, ci) => {
        const cell = row.cells.find((c) => c.col === col.key);
        const ref = cellRef(tb, row, col);
        const open = openAt(ref);
        const cls = [MONEY.has(col.role) ? "amt" : NUMERIC.has(col.role) ? "num" : "txt"];
        if (open.length) cls.push("flag");
        if (cell?.fix) cls.push("fixed");
        const td = h("td", { class: cls.join(" "), "data-ti": ti, "data-ri": ri, "data-ci": ci, dir: NUMERIC.has(col.role) ? "ltr" : "auto",
          title: cell?.fix ? `${t("rv_original")}: ${cell.fix.original}` : open.map((f) => reason(f.reason, f.args)).join("\n") });
        if (pinMap.has(ref)) td.append(h("span", { class: "pin" }, n(pinMap.get(ref))));
        td.append(shown(cell));
        td.addEventListener("mousedown", (e) => { setFocus({ ti, ri, ci }, e.shiftKey); });
        td.addEventListener("dblclick", () => startEdit());
        tr.append(td);
      });
      body.append(tr);
    });
    table.append(body);
    els.tbl.append(table);
  });
  markFocus();
}

function markFocus() {
  for (const td of els.tbl.querySelectorAll("td.cur, td.selr")) td.classList.remove("cur", "selr");
  const [a, b] = selection();
  for (const td of els.tbl.querySelectorAll(`td[data-ti="${focus.ti}"]`)) {
    const ri = +td.dataset.ri, ci = +td.dataset.ci;
    if (ri >= a.ri && ri <= b.ri && ci >= a.ci && ci <= b.ci) td.classList.add("selr");
    if (ri === focus.ri && ci === focus.ci) {
      td.classList.add("cur");
      td.scrollIntoView({ block: "nearest", inline: "nearest" });
    }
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

async function showPage(p) {
  if (!doc) return;
  page = Math.max(0, Math.min(p, doc.pages.length - 1));
  els.pageLbl.textContent = t("rv_page", { i: n(page + 1), n: n(doc.pages.length) });
  els.pageBox.textContent = "";
  const pg = doc.pages[page];
  if (!pg) return;
  const img = h("img", { alt: "" });
  els.pageBox.style.width = `${Math.round(520 * zoom)}px`;
  els.svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  els.svg.setAttribute("viewBox", `0 0 ${pg.width} ${pg.height}`);
  els.svg.setAttribute("class", "boxes");
  els.pageBox.append(img, els.svg);
  drawBoxes();
  try { img.src = await pageUrl(page); } catch { /* the table still works without the image */ }
}

function drawBoxes() {
  if (!els.svg) return;
  els.svg.textContent = "";
  els.svg.classList.toggle("on", boxes);
  const f = focused();
  doc.tables.forEach((tb, ti) => dataRows(tb).forEach((row, ri) => tb.columns.forEach((col, ci) => {
    const cell = row.cells.find((c) => c.col === col.key);
    const cr = cell?.crop_ref;
    if (!cr || cr.page !== page) return;
    const ref = cellRef(tb, row, col);
    const r = document.createElementNS("http://www.w3.org/2000/svg", "rect");
    const [x, y, w, hh] = cr.bbox;
    r.setAttribute("x", x); r.setAttribute("y", y); r.setAttribute("width", w); r.setAttribute("height", hh);
    const cls = [];
    if (openAt(ref).length) cls.push("flag");
    else if (cell.fix) cls.push("fixed");
    if (f && f.ref === ref) cls.push("focus");
    r.setAttribute("class", cls.join(" "));
    r.addEventListener("mousedown", () => setFocus({ ti, ri, ci }));
    els.svg.append(r);
  })));
}

function setZoom(z) {
  zoom = Math.max(0.5, Math.min(4, z));
  if (els.pageBox) els.pageBox.style.width = `${Math.round(520 * zoom)}px`;
}

function checksSummary() {
  const ran = new Set(doc.flags.map((f) => f.check));
  const tb = doc.tables[0];
  const list = ["numbers", "dates", "serials", tb?.shape === "balance" ? "balance" : "totals", "agreement", "completeness"];
  return list.map((c) => {
    const open = doc.flags.filter((f) => f.check === c && f.status === "open").length;
    const ok = open === 0;
    return h("div", { class: ok ? "ok" : "w", html: icon(ok ? "checkmark_circle_f" : "warning_f") }, h("b", {}, t(`chk_${c}`)), ok ? "" : ` · ${n(open)}`, ran.has(c) || ok ? "" : "");
  });
}

function renderMatch() {
  const s = doc.summary;
  const pinMap = pins();
  const segs = doc.pages.map((pg) => {
    const pagePins = [...pinMap.entries()].filter(([ref]) => {
      const loc = locate(ref);
      if (!loc) return false;
      const row = dataRows(doc.tables[loc.ti])[loc.ri];
      return row && row.page === pg.i;
    });
    const sg = h("span", { class: `sg ${pagePins.length ? "w" : s.state === "consistent" ? "ok" : ""}`, title: t("rv_page", { i: n(pg.i + 1), n: n(doc.pages.length) }), onclick: () => showPage(pg.i) });
    if (pagePins.length) sg.append(h("span", { class: "pins" }, ...pagePins.slice(0, 4).map(([, p]) => h("span", { class: "pin" }, n(p)))));
    return sg;
  });
  const tb = doc.tables[0];
  const pt = tb?.printed_total;
  const diffBad = s.diff && !/^-?0(\.0+)?$/.test(s.diff);
  els.match.textContent = "";
  els.match.append(
    h("div", { class: `st ${stateClass()}`, html: icon(s.state === "consistent" ? "checkmark_circle_f" : "warning_f", 24) }, h("span", {}, t(stateKey(), { n: n(s.open) }), h("small", {}, reason(s.match_bar, { n: n(s.open), diff: s.diff ?? "" })))),
    h("div", { class: "track" }, h("span", { class: "tl" }, h("b", {}, t("rv_match"))), h("div", { class: "zip" }, ...segs)),
    pt ? h("div", { class: "it" }, h("span", { class: "k" }, t("rv_printed")), h("span", { class: "v num" }, pt.raw)) : null,
    s.diff !== null && s.diff !== undefined ? h("div", { class: `it ${diffBad ? "bad" : "good"}` }, h("span", { class: "k" }, t("rv_diff")), h("span", { class: "v num" }, s.diff)) : null,
    h("div", { class: "it" }, h("span", { class: "k" }, t("rv_open")), h("span", { class: "v" }, n(s.open))),
    h("div", { class: "checks" }, ...checksSummary()),
    h("div", { class: "next" }, h("button", { class: "btn primary", disabled: !s.open, onclick: () => nextFlag(1) }, t("rv_next"), " ", h("kbd", {}, "F8")), h("small", {}, s.open ? "" : t("rv_none_left"))));
}

// ---------------------------------------------------------------- flag card

function currentFlag() {
  const f = focused();
  if (f) {
    const open = openAt(f.ref);
    if (open.length) return open[0];
  }
  if (els.tableFlag) return doc.flags.find((x) => x.id === els.tableFlag && x.status === "open") || null;
  return null;
}

async function placeFly() {
  root.querySelector(".fly")?.remove();
  const fl = currentFlag();
  if (!fl || editing) return;
  const cellInfo = fl.cell && fl.cell.split("/").length === 3 ? focused() : null;
  const where = cellInfo ? t("rv_where", { row: n(focus.ri + 1), col: cellInfo.col.header || reason(`col_${cellInfo.col.role}`) }) : t("rv_table_flag");
  const orig = cellInfo?.cell?.raw ?? "";
  const crop = h("div", { class: "crop" });
  const ev = h("div", { class: "ev" }, crop,
    h("div", { class: "cmp" },
      h("span", { class: "k" }, t("rv_original")), h("span", { class: "v orig" }, h("span", { class: "mono" }, orig || "—")),
      fl.suggestion ? h("span", { class: "k" }, t("rv_suggestion")) : null,
      fl.suggestion ? h("span", { class: "v sugg" }, h("span", { class: "mono" }, fl.suggestion)) : null));
  const acts = h("div", { class: "acts" },
    fl.suggestion ? h("button", { class: "btn ok", onclick: () => decide(fl.id, "accept") }, t("rv_accept"), " ", h("kbd", {}, "Enter")) : null,
    h("button", { class: "btn", onclick: () => decide(fl.id, "keep") }, t("rv_keep"), " ", h("kbd", {}, "Esc")),
    cellInfo ? h("button", { class: "btn", onclick: () => startEdit() }, t("rv_edit"), " ", h("kbd", {}, "F2")) : null);
  const fly = h("div", { class: "fly", role: "dialog", "aria-live": "polite" },
    h("h4", { html: icon("warning_f") }, " ", h("span", {}, reason(fl.reason, fl.args)), h("span", { class: "where" }, where)),
    ev,
    fl.suggestion ? null : h("div", { class: "why" }, t("rv_no_suggestion")),
    fl.confusable?.length ? h("div", { class: "chips" }, ...fl.confusable.map((c) => h("span", { class: "chip mono" }, c))) : null,
    acts,
    h("div", { class: "foot", html: icon("info", 12) }, " ", t("rv_foot")));
  fly.style.cssText = "position:absolute; bottom: 100px; inset-inline-end: 24px;";
  root.append(fly);
  const cr = fl.crop_ref || cellInfo?.cell?.crop_ref;
  if (cr) {
    try { crop.append(h("img", { src: await cropUrl(cr), alt: "" })); } catch { /* no image */ }
  }
}

// ---------------------------------------------------------------- actions

async function decide(flag, action, raw) {
  try {
    doc = await api.post(`/docs/${id}/decide`, { flag, action, raw });
    undo.push({ flag, action, raw });
    redo.length = 0;
    els.tableFlag = null;
    refresh();
    if (action !== "reopen") nextFlag(1, true);
  } catch (e) {
    toast(e.message === "unparsed" ? t("rv_edit_bad") : e.message, true);
    return false;
  }
  return true;
}

function refresh() {
  state.doc = doc;
  emit("doc-changed", doc, id);
  els.state.lastChild.textContent = ` ${t(stateKey(), { n: n(doc.summary.open) })}`;
  els.state.className = `chip state ${stateClass()}`;
  renderGrid();
  renderMatch();
  drawBoxes();
  placeFly();
}

async function undoLast() {
  const last = undo.pop();
  if (!last) return;
  doc = await api.post(`/docs/${id}/decide`, { flag: last.flag, action: "reopen" });
  redo.push(last);
  const loc = doc.flags.find((f) => f.id === last.flag)?.cell;
  if (loc && locate(loc)) focus = locate(loc);
  refresh();
}
async function redoLast() {
  const r = redo.pop();
  if (!r) return;
  doc = await api.post(`/docs/${id}/decide`, r);
  undo.push(r);
  refresh();
}

function nextFlag(dir, quiet = false) {
  const open = openFlags();
  if (!open.length) { els.tableFlag = null; placeFly(); if (!quiet) toast(t("rv_none_left")); return; }
  const cur = currentFlag();
  let i = cur ? open.findIndex((f) => f.id === cur.id) : -1;
  i = (i + dir + open.length) % open.length;
  if (i < 0) i = 0;
  const f = open[i];
  const loc = f.cell && f.cell.split("/").length === 3 ? locate(f.cell) : null;
  if (loc) { els.tableFlag = null; setFocus(loc); } else { els.tableFlag = f.id; placeFly(); }
}

function setFocus(f, extend = false) {
  if (!extend) anchor = null;
  else if (!anchor) anchor = { ...focus };
  focus = f;
  els.tableFlag = null;
  markFocus();
  const p = focusedPage();
  if (p !== undefined && p !== page) showPage(p); else drawBoxes();
  placeFly();
}

function move(dr, dc, extend) {
  const tb = doc.tables[focus.ti];
  if (!tb) return;
  const ri = Math.max(0, Math.min(dataRows(tb).length - 1, focus.ri + dr));
  const ci = Math.max(0, Math.min(tb.columns.length - 1, focus.ci + dc));
  setFocus({ ti: focus.ti, ri, ci }, extend);
}

function startEdit() {
  const f = focused();
  if (!f) return;
  const fl = openAt(f.ref)[0] || flagsAt(f.ref)[0];
  if (!fl) return; // only flagged cells are editable (each edit is recorded against its flag)
  editing = true;
  root.querySelector(".fly")?.remove();
  const td = els.tbl.querySelector("td.cur");
  const input = h("input", { class: "text", value: shown(f.cell), dir: "auto" });
  td.textContent = "";
  td.append(input);
  input.focus();
  input.select();
  input.addEventListener("keydown", async (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      e.stopPropagation();
      editing = false;
      if (!(await decide(fl.id, "edit", input.value))) { editing = true; input.focus(); }
    } else if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      editing = false;
      renderGrid();
      placeFly();
    }
  });
}

async function acceptAll() {
  const fl = currentFlag();
  if (!fl || !fl.suggestion) return;
  const same = openFlags().filter((f) => f.check === fl.check && f.reason === fl.reason && f.suggestion);
  const ok = await modal((box, close) => {
    box.append(h("h2", {}, t("rv_accept_all_q", { n: n(same.length), rule: reason(fl.reason, {}) })),
      h("div", { class: "acts" }, h("button", { class: "btn", onclick: () => close(false) }, t("common_cancel")), h("button", { class: "btn ok", autofocus: true, onclick: () => close(true) }, t("rv_accept"))));
  });
  if (!ok) return;
  const r = await api.post(`/docs/${id}/accept-all`, { check: fl.check, reason: fl.reason });
  doc = r.doc;
  toast(t("rv_accepted_n", { n: n(r.accepted) }));
  refresh();
}

function copySelection() {
  const tb = doc.tables[focus.ti];
  const [a, b] = selection();
  const rows = dataRows(tb).slice(a.ri, b.ri + 1).map((row) => tb.columns.slice(a.ci, b.ci + 1).map((col) => (row.cells.find((c) => c.col === col.key)?.raw ?? "").replace(/[\t\r\n]/g, " ")).join("\t"));
  navigator.clipboard?.writeText(rows.join("\r\n"));
  toast(t("rv_copied", { n: n((b.ri - a.ri + 1) * (b.ci - a.ci + 1)) }));
}

function findNext(q) {
  if (!q) return;
  for (const td of els.tbl.querySelectorAll("td.hit")) td.classList.remove("hit");
  const all = [...els.tbl.querySelectorAll("td[data-ri]")].filter((td) => td.textContent.includes(q));
  all.forEach((td) => td.classList.add("hit"));
  const after = all.find((td) => +td.dataset.ti > focus.ti || (+td.dataset.ti === focus.ti && (+td.dataset.ri > focus.ri || (+td.dataset.ri === focus.ri && +td.dataset.ci > focus.ci)))) || all[0];
  if (after) setFocus({ ti: +after.dataset.ti, ri: +after.dataset.ri, ci: +after.dataset.ci });
}

async function lens(on) {
  root.querySelector(".lens")?.remove();
  if (!on) return;
  const f = focused();
  if (!f?.cell?.crop_ref) return;
  const box = h("div", { class: "lens" });
  root.append(box);
  try { box.append(h("img", { src: await cropUrl(f.cell.crop_ref), alt: "" })); } catch { box.remove(); }
}

function shortcuts() {
  const rows = [["←→↑↓", "k_move"], ["F8 / Shift+F8", "k_flag"], ["Enter", "k_accept"], ["Esc", "k_keep"], ["F2", "k_edit"], ["Ctrl+Shift+Enter", "k_all"],
    ["Space", "k_lens"], ["Ctrl+C", "k_copy"], ["Ctrl+Z / Ctrl+Y", "k_undo"], ["Ctrl+E", "k_export"], ["Ctrl+B", "k_boxes"], ["Ctrl+= / Ctrl+- / Ctrl+0", "k_zoom"],
    ["F6", "k_panes"], ["Ctrl+F", "k_find"], ["F1", "k_help"]];
  modal((box, close) => box.append(h("h2", {}, t("rv_keys")), h("table", { class: "keys-table" }, ...rows.map(([k, s]) => h("tr", {}, h("td", {}, h("kbd", {}, k)), h("td", {}, t(s))))),
    h("div", { class: "acts" }, h("button", { class: "btn primary", onclick: () => close() }, t("common_close")))));
}

// ---------------------------------------------------------------- feature

function onKey(e) {
  if (state.view !== "review" || !doc || editing || document.querySelector(".modal-back")) return false;
  if (e.target === els.find && e.key !== "F8") return false;
  const rtl = doc.tables[focus.ti]?.dir !== "ltr";
  const k = e.key;
  if (k === "ArrowLeft") { move(0, rtl ? 1 : -1, e.shiftKey); return true; }
  if (k === "ArrowRight") { move(0, rtl ? -1 : 1, e.shiftKey); return true; }
  if (k === "ArrowUp") { move(-1, 0, e.shiftKey); return true; }
  if (k === "ArrowDown") { move(1, 0, e.shiftKey); return true; }
  if (k === "F8") { nextFlag(e.shiftKey ? -1 : 1); return true; }
  if (k === "F2") { startEdit(); return true; }
  if (k === "F1") { shortcuts(); return true; }
  if (k === "F6") { (document.activeElement === els.tbl ? els.canvas : els.tbl).focus(); return true; }
  if (k === "Enter" && e.ctrlKey && e.shiftKey) { acceptAll(); return true; }
  if (k === "Enter") {
    const fl = currentFlag();
    if (fl?.suggestion) decide(fl.id, "accept"); else move(1, 0, false);
    return true;
  }
  if (k === " " && !e.repeat) { lens(true); return true; }
  if (!e.ctrlKey) return false;
  const lk = k.toLowerCase();
  if (lk === "c") { copySelection(); return true; }
  if (lk === "z") { undoLast(); return true; }
  if (lk === "y") { redoLast(); return true; }
  if (lk === "e") { emit("export", id); return true; }
  if (lk === "b") { boxes = !boxes; drawBoxes(); return true; }
  if (lk === "f") { els.find.focus(); return true; }
  if (k === "=" || k === "+") { setZoom(zoom * 1.2); return true; }
  if (k === "-") { setZoom(zoom / 1.2); return true; }
  if (k === "0") { setZoom(1); return true; }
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
      undo.length = 0;
      redo.length = 0;
      ctx.show("review");
      render();
      if (d.summary.open) nextFlag(1, true);
    });
    on("relabel", () => { if (doc) render(); });
    document.addEventListener("keyup", (e) => { if (e.key === " ") lens(false); });
  },
  onKey,
  onEscape() {
    if (state.view !== "review" || !doc || editing) return false;
    const fl = currentFlag();
    if (fl) { decide(fl.id, "keep"); return true; }
    return false;
  },
};
