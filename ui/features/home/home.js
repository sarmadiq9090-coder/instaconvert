// Home: drop zone, file picker, folder, Ctrl+V screenshot, reading mode, export format, recent files.
// The conversion itself runs in the processing feature (live strip), which opens Review.
// Cross-feature: processing.convertFiles(); emits "doc" (re-open from history), "settings";
// export's FORMATS (the six formats); home/modes.js (status pill, nav privacy box);
// improve.improveCard() (the one-time "help improve" card).
import { api } from "../../core/api.js";
import { state, emit, on } from "../../core/state.js";
import { registerStrings, t, n, getLang } from "../../core/i18n.js";
import { h, toast } from "../../core/dom.js";
import { icon } from "../../core/icons.js";
import { convertFiles as runJob, errorText as jobErrorText } from "../processing/processing.js";
import { FORMATS, tileIds, tileExporter } from "../export/export.js";
import { modePill, syncNavPrivacy } from "./modes.js";
import { ONLINE_UI, armOnline, onlineArmed } from "../online/online.js";
import { improveCard } from "../improve/improve.js";
import strings from "./strings.js";

registerStrings("home", strings);

const ACCEPT = ".pdf,.png,.jpg,.jpeg,application/pdf,image/png,image/jpeg";
const OK_FILE = /\.(pdf|png|jpe?g)$/i;
let root, recentBody, picker, folderPicker;

export const errorText = jobErrorText;

/** Convert files (drop, picker, paste, folder). Kept here for older callers. */
export function convertFiles(files) {
  const ok = [...files].filter((f) => OK_FILE.test(f.name || "") || (f.type || "").startsWith("image/"));
  // Online is agreed for one document at a time.
  if (onlineArmed() && ok.length > 1) { toast(t("mode_online_one"), true); return; }
  return runJob(ok);
}

function ocrReady() {
  return (state.info.engines || []).some((e) => e.slot !== "TextLayer" && e.available);
}

function accuracyLines(id) {
  const acc = state.info.accuracy;
  const m = acc && acc.measured && acc.modes && acc.modes[id];
  if (m) return [t("acc_measured", { ok: n(m.ok), n: n(m.n), silent: n(m.silent) }), h("span", { class: "src" }, t("acc_source", { pages: n(acc.pages ?? m.pages ?? 0) }))];
  return [t("acc_not_measured"), h("span", { class: "src" }, t("acc_where"))];
}

function modeCard(id, mi, avail) {
  const on = id === "online" ? onlineArmed() : state.mode === id && !onlineArmed();
  const privacy = id === "online"
    ? [h("span", { class: "pb private", html: icon("lock_closed", 12) }, " ", t("priv_azure")), h("span", { class: "pb public", html: icon("warning_f", 12) }, " ", t("priv_gemini_free")), h("span", { class: "pb depends" }, t("priv_chat"))]
    : [h("span", { class: "pb local", html: icon("lock_closed", 12) }, " ", t("priv_local"))];
  return h("button", { class: `mode${on ? " on" : ""}`, disabled: !avail, "data-mode": id, role: "radio", "aria-checked": String(on), onclick: () => setMode(id) },
    id === "fast" ? h("span", { class: "def" }, t(ocrReady() ? "mode_default_ready" : "mode_default")) : null,
    h("div", { class: "hd" }, h("span", { class: `mi${id === "online" ? " cloud" : ""}`, html: icon(mi, 20) }), h("span", { class: "t" }, t(`mode_${id}`), h("small", {}, t(`mode_${id}_sub`))), h("span", { class: `radio${on ? " on" : ""}` })),
    h("div", { class: "d" }, t(`mode_${id}_d`)),
    h("dl", {},
      h("dt", {}, t("mode_speed")), h("dd", {}, t(`speed_target_${id}`)),
      h("dt", {}, t("mode_accuracy")), h("dd", {}, ...accuracyLines(id)),
      id !== "online" && !ocrReady() ? [h("dt", {}, t("mode_reader")), h("dd", {}, h("span", { html: icon("warning_f", 12) }), " ", t("mode_reader_missing"))] : null,
      h("dt", {}, t("mode_privacy")), h("dd", { class: "pbs" }, ...privacy)),
    avail ? null : h("div", { class: "chip" }, t("mode_unavailable")));
}

async function setMode(id) {
  // Online is never the saved mode: it is this document's choice, on top of a local first read.
  armOnline(id === "online");
  if (id === "online") { render(); return; }
  state.mode = id;
  syncNavPrivacy();
  render();
  try {
    state.settings = await api.put("/settings", { ...state.settings, mode: id });
    emit("settings", state.settings);
  } catch (e) { toast(e.message, true); }
}

async function setFormat(id) {
  try {
    state.settings = await api.put("/settings", { ...state.settings, format: id });
    emit("settings", state.settings);
  } catch (e) { toast(e.message, true); }
  render();
}

function render() {
  root.textContent = "";
  const have = new Set((state.info.exporters || []).map((e) => e.id));
  picker = h("input", { type: "file", multiple: true, accept: ACCEPT, hidden: true, onchange: (e) => { convertFiles(e.target.files); e.target.value = ""; } });
  folderPicker = h("input", { type: "file", multiple: true, webkitdirectory: true, hidden: true, onchange: (e) => { convertFiles(e.target.files); e.target.value = ""; } });
  const drop = h("section", { class: "drop", "aria-label": t("home_drop") },
    h("div", { class: "tx" },
      h("h2", {}, t("home_drop")),
      h("div", { class: "sub" }, t("home_drop_sub")),
      h("div", { class: "actions" },
        h("button", { class: "btn primary lg", onclick: () => picker.click() }, h("span", { html: icon("folder_open", 20) }), " ", t("home_pick"), " ", h("kbd", {}, "Ctrl+O")),
        h("button", { class: "btn lg", onclick: () => folderPicker.click() }, h("span", { html: icon("folder", 20) }), " ", t("home_folder")),
        h("span", { class: "btn lg subtle paste" }, h("span", { html: icon("clipboard_paste", 20) }), " ", t("home_paste"), " ", h("kbd", {}, "Ctrl+V"))),
      h("div", { class: "types" }, ...["PDF", t("home_t_scan"), "JPG", "PNG", t("home_t_shot"), t("home_t_photo")].map((x) => h("span", { class: "chip" }, x)))),
    h("div", { class: "art", "aria-hidden": "true" }, h("span", { class: "a-paper" }, h("i"), h("i"), h("i"), h("i"), h("i")), h("span", { class: "a-arrow", html: icon(getLang() === "ar" ? "arrow_left" : "arrow_right", 20) }),
      h("span", { class: "a-sheet" }, h("i"), h("i"), h("i", { class: "w" }), h("i"), h("b", { html: icon("checkmark_circle_f", 20) }))),
    picker, folderPicker);
  drop.addEventListener("dragover", (e) => { e.preventDefault(); drop.classList.add("over"); });
  drop.addEventListener("dragleave", () => drop.classList.remove("over"));
  drop.addEventListener("drop", (e) => { e.preventDefault(); drop.classList.remove("over"); convertFiles(e.dataTransfer.files); });
  const fmts = h("div", { class: "fmts", role: "radiogroup", "aria-label": t("home_formats") }, ...FORMATS.map((f) => {
    const cur = state.settings.format;
    const on = tileIds(f).includes(cur);
    const av = tileIds(f).some((id) => have.has(id));
    return h("button", { class: `fmt${on ? " on" : ""}`, role: "radio", "aria-checked": String(on), disabled: !av, onclick: () => setFormat(tileExporter(f, have, cur)) },
      h("span", { class: "tile", style: `background:${f.color}`, html: icon(f.icon, 20) }), h("span", {}, h("b", {}, t(f.label)), h("small", { dir: av ? "ltr" : "auto" }, !av ? t("fmt_soon") : on && f.ids ? `.${cur}` : f.ext)));
  }));
  recentBody = h("tbody");
  root.append(
    h("div", { class: "hello" }, h("div", {}, h("h1", {}, t("home_title")), h("p", {}, t("home_sub"))), h("span", { class: "grow" }), modePill(state.mode)),
    drop,
    h("section", {}, h("h3", { class: "sec" }, t("home_modes"), h("span", { class: "faint" }, t("home_modes_note"))),
      h("div", { class: "modes", role: "radiogroup", "aria-label": t("home_modes") }, modeCard("fast", "flash", true), modeCard("accurate", "target_arrow", true), ONLINE_UI ? modeCard("online", "globe", !!state.settings.online_enabled) : null)),
    h("section", {}, h("h3", { class: "sec" }, t("home_formats")), fmts),
    improveCard(),
    h("section", {}, h("h3", { class: "sec" }, h("span", { html: icon("history") }), t("home_recent"), h("span", { class: "faint" }, t("home_recent_note")), h("span", { class: "grow" }),
      h("button", { class: "btn subtle sm", onclick: () => ctxShow("history") }, t("home_all_history"))),
      h("table", { class: "list" }, h("thead", {}, h("tr", {}, h("th", {}, t("hi_file")), h("th", {}, t("hi_pages")), h("th", {}, t("hi_result")), h("th", {}, t("hi_when")))), recentBody)));
  loadRecent();
}

let ctxShow = () => {};

export function stateText(it) {
  return it.state === "open" ? t("st_open_n", { n: n(it.open) }) : t(`st_${it.state}`);
}
export function stateCls(st) {
  return { consistent: "ok", open: "warn", mismatch: "bad", empty: "bad" }[st] ?? "";
}

async function loadRecent() {
  if (!recentBody) return;
  const items = await api.get("/history").catch(() => []);
  recentBody.textContent = "";
  if (!items.length) recentBody.append(h("tr", {}, h("td", { class: "empty", colspan: "4" }, state.settings.history === false ? t("home_history_off") : t("home_none"))));
  for (const it of items.slice(0, 4)) {
    const when = new Date(it.at * 1000).toLocaleString(getLang() === "ar" ? "ar-IQ" : "en-GB", { dateStyle: "medium", timeStyle: "short" });
    recentBody.append(h("tr", {},
      h("td", {}, h("span", { class: "fname", html: icon(/\.pdf$/i.test(it.name || "") ? "document_pdf" : "image") }, " ", h("bdi", {}, it.name || "—"))),
      h("td", {}, n(it.pages)),
      h("td", {}, h("span", { class: `chip ${stateCls(it.state)}` }, t("rv_rows", { n: n(it.rows) }), " — ", stateText(it))),
      h("td", {}, when)));
  }
}

export default {
  name: "home",
  view: true,
  nav: { label: "nav_home", icon: "home" },
  init(ctx) {
    root = ctx.root;
    ctxShow = ctx.show;
    document.addEventListener("paste", (e) => {
      if (e.target instanceof HTMLInputElement) return;
      const files = [...(e.clipboardData?.files || [])].filter((f) => f.type.startsWith("image/"));
      if (files.length) { e.preventDefault(); convertFiles(files.map((f, i) => (f.name && f.name !== "image.png" ? f : new File([f], i ? `screenshot-${i + 1}.png` : "screenshot.png", { type: f.type })))); }
    });
    on("view", (v) => { if (v === "home" && state.info) { render(); syncNavPrivacy(); } });
  },
  onKey(e) {
    if (e.ctrlKey && !e.shiftKey && (e.key === "o" || e.key === "O")) { picker?.click(); return true; }
    return false;
  },
};
