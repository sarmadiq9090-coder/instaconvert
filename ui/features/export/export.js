// Export dialog: exactly six formats (no CSV, owner decision), the Review-sheet option,
// a preview of the Review sheet built from the real flags, and a clear warning when flags
// are still open (says what each format does with them: openNote).
// Cross-feature: listens to "export" (id) from review; emits "review-next" (review jumps
// to the next open flag); reuses home's fmt_* strings; reads state.doc / state.settings.
import { api } from "../../core/api.js";
import { state, on, emit } from "../../core/state.js";
import { registerStrings, t, reason, n } from "../../core/i18n.js";
import { h, toast, modal } from "../../core/dom.js";
import { icon } from "../../core/icons.js";
import { orderFlags, why, ltr, fieldLabel, isInfo, wholePage } from "../review/review.js";
import strings from "./strings.js";

registerStrings("export", strings);

// The six formats, in the design's order. `ext` is what the user sees; availability comes
// from /api/app/info `exporters` (a format whose exporter is not linked is shown disabled).
// A tile is one exporter, except Images: exporters `jpg` and `png`, listed in `ids`.
export const FORMATS = [
  { id: "xlsx", label: "fmt_xlsx", d: "ex_xlsx_d", ext: ".xlsx", color: "#1f7a46", icon: "table" },
  { id: "docx", label: "fmt_docx", d: "ex_docx_d", ext: ".docx", color: "#2b5797", icon: "document_text" },
  { id: "pptx", label: "fmt_pptx", d: "ex_pptx_d", ext: ".pptx", color: "#c4512b", icon: "slide_text" },
  { id: "pdf", label: "ex_pdf", d: "ex_pdf_d", ext: ".pdf", color: "#b42318", icon: "document_pdf" },
  { id: "images", ids: ["jpg", "png"], label: "ex_images", d: "ex_images_d", ext: ".jpg · .png", color: "#6b4fa3", icon: "image" },
  { id: "txt", label: "ex_txt", d: "ex_txt_d", ext: ".txt", color: "#5b6670", icon: "document" },
];
// Formats that carry a Review part. PDF and page images are the pages themselves.
const REVIEW_FMTS = new Set(["xlsx", "docx", "pptx", "txt"]);
// Review parts with an image of each flagged cell.
const CROP_FMTS = new Set(["xlsx", "docx"]);
const PREVIEW_ROWS = 4;

let open = false;

/** The exporter ids behind a tile. */
export const tileIds = (f) => f.ids ?? [f.id];

/** The exporter a tile saves with: the current one when it is this tile's, else its first linked one. */
export function tileExporter(f, have, current) {
  const ids = tileIds(f).filter((id) => have.has(id));
  return ids.includes(current) ? current : ids[0];
}

/** What the format does with what is still open: exporters differ, so one sentence would be untrue. */
export function openNote(fmt) {
  return { pptx: "ex_open_d_pptx", txt: "ex_open_d_txt" }[fmt] ?? "ex_open_d";
}
/** The note under the choices: pages saved as they are say so, the rest what becomes of the open flags. */
export function formatNote(fmt, hasReview, anyOpen) {
  if (fmt === "pdf") return "ex_pdf_fixes_d";
  if (!hasReview) return "ex_pages_d";
  return anyOpen ? openNote(fmt) : "ex_clean_d";
}

/** An export error as words: exporters answer `reason_key` or `reason_key:page`. */
export function exportError(message) {
  const m = String(message);
  const [key, page] = m.split(":");
  const text = reason(key, { n: n(page ?? "") });
  return text === key ? m : text;
}

function available() {
  return new Set((state.info?.exporters || []).map((e) => e.id));
}

function stateChip(doc) {
  const s = doc.summary;
  // Worst state first; green only when nothing is open (never green with open flags).
  const ok = s.state === "consistent" && s.open === 0;
  const cls = ok ? "ok" : s.state === "mismatch" || s.state === "empty" ? "bad" : (s.state === "no_total" || s.state === "document") && !s.open ? "" : "warn";
  return h("span", { class: `chip state ${cls}`, html: icon(ok ? "checkmark_circle_f" : cls ? "warning_f" : "info") }, " ", reason(s.match_bar, { n: n(s.open), diff: ltr(s.diff ?? "") }));
}

function cellInfo(doc, ref) {
  const [tid, rid, ck] = (ref || "").split("/");
  const tb = doc.tables.find((x) => x.id === tid);
  if (!tb || !rid || !ck) return null;
  const rows = tb.rows.filter((r) => r.kind !== "subtotal");
  const ri = rows.findIndex((r) => r.id === rid);
  if (ri < 0) return null;
  const row = rows[ri];
  return { row, ri, cell: row.cells.find((c) => c.col === ck) };
}

function preview(doc) {
  const openIds = orderFlags(doc).map((f) => f.id);
  // Open flags (numbered as in Review), then decisions, then info notes (listed as notes).
  const items = [...orderFlags(doc), ...doc.flags.filter((f) => f.status !== "open" && !isInfo(f)), ...doc.flags.filter(isInfo)];
  const body = h("tbody");
  for (const f of items.slice(0, PREVIEW_ROWS)) {
    const ci = cellInfo(doc, f.cell);
    const pinNo = openIds.indexOf(f.id) + 1;
    // Targets: a cell, field/<key> or word/<page>/<index> (each keeps its own fix).
    const tg = f.cell || "";
    const field = tg.startsWith("field/") ? (doc.fields || []).find((x) => x.key === tg.slice(6)) : null;
    const [wp, wi] = tg.startsWith("word/") ? tg.slice(5).split("/").map(Number) : [];
    const word = wp !== undefined ? doc.pages.find((p) => p.i === wp)?.words?.[wi] : null;
    const own = ci?.cell || field || (word && { raw: word.text, fix: word.fix });
    const orig = own?.raw ?? "";
    const fin = own?.fix ? own.fix.raw : orig;
    const onPage = wholePage(f);
    const where = ci ? t("ex_pv_loc", { p: n(ci.row.page + 1), r: n(ci.ri + 1) }) : field ? fieldLabel(field.key) : word ? t("ex_pv_word", { p: n(wp + 1) }) : f.cell ? t("ex_pv_table") : onPage !== null ? t("ex_pv_page", { p: n(onPage + 1) }) : t("ex_pv_doc");
    const note = isInfo(f);
    const dec = note ? t("ex_dec_note") : onPage !== null && f.status === "kept" ? t("ex_dec_checked") : t(`ex_dec_${f.status}`);
    body.append(h("tr", { class: note ? "note" : "" },
      h("td", { class: "c" }, note ? h("span", { class: "pin info", "aria-label": dec, html: icon("info", 12) }) : pinNo ? h("span", { class: "pin" }, n(pinNo)) : h("span", { class: "pin ok", html: icon("checkmark", 12) })),
      h("td", {}, where),
      h("td", { class: "mono" }, orig || "—"),
      h("td", { class: `mono${own?.fix ? " fin" : ""}` }, fin || "—"),
      h("td", { dir: "auto", title: why(f) }, `${dec} — ${why(f)}`)));
  }
  if (!items.length) body.append(h("tr", {}, h("td", { colspan: "5", class: "none" }, t("ex_pv_none"))));
  const more = items.length - PREVIEW_ROWS;
  return h("div", { class: "ex-xl" },
    h("div", { class: "xbar", html: icon("table", 12) }, " ", h("bdi", {}, doc.source.name || "—")),
    h("table", {},
      h("thead", {}, h("tr", {}, h("th", { class: "c" }, "#"), h("th", {}, t("ex_pv_where")), h("th", {}, t("ex_pv_orig")), h("th", {}, t("ex_pv_final")), h("th", {}, t("ex_pv_why")))),
      body),
    more > 0 ? h("div", { class: "more" }, t("ex_pv_more", { n: n(more) })) : null);
}

/** Open the export dialog for document `id` (the one in state.doc). */
export async function openExport(id) {
  const doc = state.doc;
  if (open || !doc || !id) return;
  open = true;
  const have = available();
  const tileOf = (id) => FORMATS.find((f) => tileIds(f).includes(id));
  let fmt = have.has(state.settings?.format) ? state.settings.format : tileExporter(FORMATS.find((f) => tileIds(f).some((id) => have.has(id))) ?? FORMATS[0], have);
  let review = state.settings?.review !== false;
  // Unreviewed = open flags that need a decision; info notes never count (model Flag::is_open).
  const openCount = orderFlags(doc).length;
  try {
    await modal((box, close) => {
      box.classList.add("ex-dlg");
      box.setAttribute("aria-labelledby", "ex-title");
      const tiles = h("div", { class: "ex-fmts", role: "radiogroup", "aria-label": t("ex_format") });
      const reviewSw = h("button", { class: "ex-switch", role: "switch", "aria-checked": String(review), "aria-labelledby": "ex-review-t", onclick: () => { review = !review; paint(); } });
      const reviewT = h("span", { id: "ex-review-t" }), reviewD = h("small");
      const reviewRow = h("label", { class: "ex-opt" }, h("span", { class: "tx" }, reviewT, reviewD), reviewSw);
      const kinds = h("div", { class: "ex-kinds", role: "radiogroup", "aria-labelledby": "ex-kind-t" });
      const kindD = h("small");
      const kindRow = h("div", { class: "ex-opt ex-kind" }, h("span", { class: "tx" }, h("span", { id: "ex-kind-t" }, t("ex_opt_kind")), kindD), kinds);
      const previewCol = h("div", {},
        h("div", { class: "ex-sect" }, h("b", {}, t("ex_preview")), h("span", { class: "faint" }, t("ex_preview_note"))),
        preview(doc));
      const cols = h("div", { class: "ex-cols" });
      const info = h("div", { class: "infobar" });
      const go = h("button", { class: "btn primary lg", onclick: () => run() });
      const status = h("div", { class: "ex-status", role: "status" });
      // Painting rebuilds the tiles: a keyboard user's focus goes back to the one just chosen.
      const pick = (id, selector) => { fmt = id; paint(); box.querySelector(selector)?.focus(); };
      const paint = () => {
        tiles.textContent = "";
        const tile = tileOf(fmt);
        for (const f of FORMATS) {
          const av = tileIds(f).some((id) => have.has(id));
          const sel = f === tile;
          tiles.append(h("button", { class: `ex-fmt${sel ? " on" : ""}`, role: "radio", "aria-checked": String(sel), disabled: !av, onclick: () => pick(tileExporter(f, have, fmt), ".ex-fmt.on") },
            h("span", { class: "tile", style: `background:${f.color}`, html: icon(f.icon, 20) }),
            h("span", { class: "tx" }, h("b", {}, t(f.label), " ", h("small", { dir: "ltr" }, f.ext)), h("small", {}, av ? t(f.d) : t("ex_soon"))),
            sel ? h("span", { class: "tick", html: icon("checkmark", 12) }) : null));
        }
        kindRow.hidden = !tile?.ids;
        kinds.textContent = "";
        for (const id of tile?.ids ?? []) {
          kinds.append(h("button", { class: fmt === id ? "on" : "", role: "radio", "aria-checked": String(fmt === id), disabled: !have.has(id), dir: "ltr", onclick: () => pick(id, ".ex-kinds .on") }, id.toUpperCase()));
        }
        if (tile?.ids) kindD.textContent = t(`ex_kind_${fmt}_d`);
        const hasReview = REVIEW_FMTS.has(fmt);
        const on = review && hasReview;
        reviewSw.setAttribute("aria-checked", String(on));
        reviewSw.classList.toggle("on", on);
        reviewSw.disabled = !hasReview;
        // The PDF's list of fixes is always there when something was fixed: nothing to switch.
        reviewSw.style.display = fmt === "pdf" ? "none" : "";
        reviewRow.classList.toggle("off", !hasReview && fmt !== "pdf");
        reviewT.textContent = t(fmt !== "pdf" && (CROP_FMTS.has(fmt) || !hasReview) ? "ex_opt_review" : "ex_opt_review_plain");
        reviewD.textContent = t(fmt === "pdf" ? "ex_opt_review_pdf" : !hasReview ? "ex_opt_review_na" : !review ? "ex_opt_review_off" : CROP_FMTS.has(fmt) ? "ex_opt_review_d" : "ex_opt_review_plain_d");
        previewCol.hidden = !hasReview;
        cols.classList.toggle("single", !hasReview);
        const warn = openCount > 0;
        info.className = `infobar${warn ? "" : " ok"}`;
        info.innerHTML = icon(warn ? "warning_f" : "checkmark_circle_f", 20);
        info.append(h("div", {}, h("b", {}, warn ? t("ex_open_t", { n: n(openCount) }) : t("ex_clean_t")), " ", t(formatNote(fmt, hasReview, warn))));
        const name = tile?.ids ? t("ex_images_kind", { kind: fmt.toUpperCase() }) : t(tile?.label ?? "fmt_xlsx");
        go.textContent = "";
        go.disabled = !fmt;
        go.append(h("span", { html: icon(document.documentElement.dir === "rtl" ? "arrow_export_rtl" : "arrow_export_ltr", 20) }),
          " ", t(on ? "ex_go_review" : "ex_go", { fmt: name }), " ", h("kbd", {}, "Enter"));
      };
      const run = async () => {
        if (!fmt || go.disabled) return;
        go.disabled = true;
        status.className = "ex-status busy";
        status.textContent = t("ex_busy");
        try {
          if (state.settings && (state.settings.format !== fmt || state.settings.review !== review)) {
            state.settings = await api.put("/settings", { ...state.settings, format: fmt, review });
            emit("settings", state.settings);
          }
          const r = await api.post(`/docs/${id}/save/${fmt}?review=${review}`);
          status.className = "ex-status ok";
          status.textContent = "";
          status.append(h("span", { html: icon("checkmark_circle_f") }), " ", h("bdi", { class: "path" }, t("ex_saved", { path: r.path })),
            h("button", { class: "btn subtle", onclick: () => openFolder(status) }, h("span", { html: icon("folder_open") }), " ", t("ex_open_folder")));
          toast(t("ex_saved", { path: r.path }));
        } catch (e) {
          status.className = "ex-status bad";
          status.textContent = t("ex_failed", { e: exportError(e.message) });
        } finally {
          go.disabled = false;
        }
      };
      paint();
      const warn = openCount > 0;
      cols.append(
        h("div", {},
          h("div", { class: "ex-sect" }, h("b", {}, t("ex_options"))),
          h("div", { class: "ex-opts" },
            kindRow,
            reviewRow,
            h("div", { class: "ex-opt" }, h("span", { class: "lk", html: icon("lock_closed") }), h("span", { class: "tx" }, t("ex_opt_guard"), h("small", {}, t("ex_opt_guard_d"))), h("span", { class: "chip ok", html: icon("checkmark", 12) }, " ", t("ex_locked"))))),
        previewCol);
      box.append(
        h("div", { class: "ex-top" },
          h("div", {}, h("h2", { id: "ex-title" }, t("ex_title")), h("div", { class: "sub" }, h("bdi", {}, doc.source.name || "—"), " — ", t("ex_sub", { pages: t("rv_pages", { n: n(doc.source.pages) }), rows: t("rv_rows", { n: n(doc.summary.rows) }) }))),
          h("span", { class: "grow" }), stateChip(doc)),
        h("div", { class: "ex-sect" }, h("b", {}, t("ex_format")), h("span", { class: "faint" }, t("ex_format_note"))),
        tiles,
        cols,
        info,
        h("div", { class: "ex-save" }, h("span", { class: "k" }, t("ex_save_in")), h("span", { html: icon("folder") }), " ", t("ex_save_folder")),
        status,
        h("div", { class: "acts" },
          warn ? h("button", { class: "btn lg", onclick: () => { close(null); emit("review-next"); } }, t("ex_review_first"), " ", h("kbd", {}, "F8")) : null,
          h("span", { class: "grow" }),
          h("button", { class: "btn lg", onclick: () => close(null) }, t("common_cancel"), " ", h("kbd", {}, "Esc")),
          go));
      go.setAttribute("autofocus", "");
      box.addEventListener("keydown", (e) => {
        if (e.key === "Enter" && !(e.target instanceof HTMLButtonElement)) { e.preventDefault(); run(); }
        if (e.key === "F8") { e.preventDefault(); close(null); emit("review-next"); }
      });
    });
  } finally {
    open = false;
  }
}

async function openFolder(status) {
  try {
    const r = await api.post("/open-exports");
    if (!r.ok) status.append(h("div", { class: "manual" }, h("bdi", {}, t("ex_folder_manual", { folder: r.folder }))));
  } catch (e) {
    toast(e.message, true);
  }
}

export default {
  name: "export",
  init() {
    on("export", (id) => openExport(id ?? state.docId));
  },
};
