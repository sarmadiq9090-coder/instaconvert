// Home: drop zone, file picker, Ctrl+V screenshot, reading mode, export format, recent files.
// Batch: several files are converted one after another; the last opens in Review.
// Cross-feature: emits "doc" (review listens); reads state.settings.
import { api } from "../../core/api.js";
import { state, emit, on } from "../../core/state.js";
import { registerStrings, t, n } from "../../core/i18n.js";
import { h, toast } from "../../core/dom.js";
import { icon } from "../../core/icons.js";
import strings from "./strings.js";

registerStrings("home", strings);

const FORMATS = [
  { id: "xlsx", label: "fmt_xlsx", color: "#1f7a46", icon: "table" },
  { id: "docx", label: "fmt_docx", color: "#2b5797", icon: "document_text" },
  { id: "pptx", label: "fmt_pptx", color: "#c4512b", icon: "slide_text" },
  { id: "images", label: "fmt_images", color: "#6b4fa3", icon: "image" },
  { id: "txt", label: "fmt_txt", color: "#5b6670", icon: "document" },
  { id: "pdf", label: "fmt_pdf", color: "#b42318", icon: "document_pdf" },
];

let root, busyEl, recentBody, picker, busy = false;

export function errorText(e) {
  const k = { password: "err_password", unsupported: "err_unsupported", corrupt: "err_corrupt", too_big: "err_too_big", no_pdfium: "err_no_pdfium", internal: "err_internal" }[e.code];
  return k ? t(k) : t("err_generic", { e: e.message });
}

/** Convert files one by one; open the last one in Review. */
export async function convertFiles(files) {
  if (busy || !files.length) return;
  busy = true;
  let last = null;
  try {
    for (const [i, f] of [...files].entries()) {
      busyEl.hidden = false;
      busyEl.lastChild.textContent = files.length > 1 ? t("home_busy_n", { i: n(i + 1), n: n(files.length), name: f.name }) : t("home_busy", { name: f.name });
      try {
        const q = new URLSearchParams({ name: f.name || "screenshot.png", mode: state.mode });
        last = await api.upload(`/convert?${q}`, f);
      } catch (e) {
        toast(`${f.name}: ${errorText(e)}`, true);
      }
    }
  } finally {
    busy = false;
    busyEl.hidden = true;
  }
  loadRecent();
  if (last) emit("doc", last.doc, last.id);
}

function modeCard(id, mi, cloud, avail) {
  const acc = state.info.accuracy;
  const accText = acc && acc.measured && acc.modes && acc.modes[id]
    ? [t("acc_measured", { ok: n(acc.modes[id].ok), n: n(acc.modes[id].n), silent: n(acc.modes[id].silent) }), h("span", { class: "src" }, t("acc_source", { pages: n(acc.pages) }))]
    : [t("acc_not_measured")];
  const el = h("button", { class: `mode${state.mode === id ? " on" : ""}`, disabled: !avail, "data-mode": id, onclick: () => setMode(id) },
    id === "fast" ? h("span", { class: "def" }, t("mode_default")) : null,
    h("div", { class: "hd" }, h("span", { class: `mi${cloud ? " cloud" : ""}`, html: icon(mi, 20) }), h("span", { class: "t" }, t(`mode_${id}`), h("small", {}, t(`mode_${id}_sub`))), h("span", { class: `radio${state.mode === id ? " on" : ""}` })),
    h("div", { class: "d" }, t(`mode_${id}_d`)),
    avail ? h("dl", {},
      h("dt", {}, t("mode_speed")), h("dd", {}, t(id === "fast" ? "speed_target_fast" : "speed_target_acc")),
      h("dt", {}, t("mode_accuracy")), h("dd", {}, ...accText),
      h("dt", {}, t("mode_privacy")), h("dd", {}, h("span", { class: "pb local", html: icon("lock_closed", 12) }, " ", t("priv_local")))) : h("div", { class: "chip" }, t("mode_unavailable")));
  return el;
}

function setMode(id) {
  state.mode = id;
  render();
}

async function setFormat(id) {
  const s = { ...state.settings, format: id };
  state.settings = await api.put("/settings", s);
  emit("settings", state.settings);
  render();
}

function render() {
  root.textContent = "";
  const have = new Set((state.info.exporters || []).map((e) => e.id));
  picker = h("input", { type: "file", multiple: true, accept: ".pdf,.png,.jpg,.jpeg,application/pdf,image/png,image/jpeg", hidden: true, onchange: (e) => convertFiles([...e.target.files]) });
  busyEl = h("div", { class: "busy", hidden: true }, h("span", { class: "spin" }), h("span", {}));
  const drop = h("section", { class: "drop" },
    h("div", { class: "tx" },
      h("h2", {}, t("home_drop")),
      h("div", { class: "sub" }, t("home_drop_sub")),
      h("div", { class: "actions" },
        h("button", { class: "btn primary lg", onclick: () => picker.click(), html: icon("folder_open", 20) }, " ", t("home_pick"), " ", h("kbd", {}, "Ctrl+O")),
        h("span", { class: "btn lg subtle", html: icon("clipboard_paste", 20) }, " ", t("home_paste"), " ", h("kbd", {}, "Ctrl+V"))),
      h("div", { class: "types" }, ...["PDF", "JPG", "PNG"].map((x) => h("span", { class: "chip" }, x))),
      busyEl), picker);
  drop.addEventListener("dragover", (e) => { e.preventDefault(); drop.classList.add("over"); });
  drop.addEventListener("dragleave", () => drop.classList.remove("over"));
  drop.addEventListener("drop", (e) => { e.preventDefault(); drop.classList.remove("over"); convertFiles([...e.dataTransfer.files]); });
  const fmts = h("div", { class: "fmts" }, ...FORMATS.map((f) => h("button", { class: `fmt${state.settings.format === f.id ? " on" : ""}`, disabled: !have.has(f.id), onclick: () => setFormat(f.id) },
    h("span", { class: "tile", style: `background:${f.color}`, html: icon(f.icon, 20) }), h("span", {}, h("b", {}, t(f.label)), h("small", {}, have.has(f.id) ? `.${f.id === "images" ? "zip" : f.id}` : t("fmt_soon"))))));
  recentBody = h("tbody");
  root.append(
    h("div", { class: "hello" }, h("div", {}, h("h1", {}, t("home_title")), h("p", {}, t("home_sub"))), h("span", { class: "grow" }),
      h("span", { class: "pill local", html: `<span class="dot"></span>${icon("lock_closed", 12)}` }, " ", t("mode_fast_sub"))),
    drop,
    h("section", {}, h("h3", { class: "sec" }, t("home_modes"), h("span", { class: "faint" }, t("home_modes_note"))),
      h("div", { class: "modes" }, modeCard("fast", "flash", false, true), modeCard("accurate", "target_arrow", false, true), modeCard("online", "globe", true, false))),
    h("section", {}, h("h3", { class: "sec" }, t("home_formats")), fmts),
    h("section", {}, h("h3", { class: "sec" }, t("home_recent")), h("table", { class: "list" }, recentBody)));
  loadRecent();
}

async function loadRecent() {
  if (!recentBody) return;
  const items = await api.get("/history").catch(() => []);
  recentBody.textContent = "";
  if (!items.length) recentBody.append(h("tr", {}, h("td", { class: "empty" }, t("home_none"))));
  for (const it of items.slice(0, 5)) {
    const when = new Date(it.at * 1000).toLocaleString(document.documentElement.lang === "ar" ? "ar-IQ" : "en-GB");
    recentBody.append(h("tr", {}, h("td", { dir: "auto" }, it.name || "—"), h("td", {}, when), h("td", {}, n(it.rows)), h("td", {}, t(`st_${it.state}`))));
  }
}

export default {
  name: "home",
  view: true,
  nav: { label: "nav_home", icon: "home" },
  init(ctx) {
    root = ctx.root;
    document.addEventListener("paste", (e) => {
      const files = [...(e.clipboardData?.files || [])].filter((f) => f.type.startsWith("image/"));
      if (files.length) { e.preventDefault(); convertFiles(files); }
    });
    on("view", (v) => { if (v === "home" && state.info) render(); });
  },
  onKey(e) {
    if (e.ctrlKey && (e.key === "o" || e.key === "O")) { picker?.click(); return true; }
    return false;
  },
};
