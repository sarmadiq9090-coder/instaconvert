// History: the local conversion list (/api/app/history), one-click clear, and re-open of a
// document that is still in memory in this session (GET /docs/{id}); otherwise a clear note.
// Cross-feature: emits "doc" (review opens it); uses home's stateText/stateCls.
import { api } from "../../core/api.js";
import { state, emit, on } from "../../core/state.js";
import { registerStrings, t, n, getLang } from "../../core/i18n.js";
import { h, toast, modal } from "../../core/dom.js";
import { icon } from "../../core/icons.js";
import { stateText, stateCls } from "../home/home.js";
import strings from "./strings.js";

registerStrings("history", strings);

let root;

async function reopen(it) {
  try {
    const doc = await api.get(`/docs/${encodeURIComponent(it.id)}`);
    emit("doc", doc, it.id);
  } catch {
    toast(t("hi_gone"), true);
  }
}

async function clearAll() {
  const ok = await modal((box, close) => box.append(h("h2", {}, t("hi_clear")), h("p", {}, t("hi_clear_q")),
    h("div", { class: "acts" }, h("button", { class: "btn", onclick: () => close(false) }, t("common_cancel")), h("button", { class: "btn primary", autofocus: true, onclick: () => close(true) }, t("hi_clear")))));
  if (!ok) return;
  try {
    await api.del("/history");
    toast(t("hi_cleared"));
  } catch (e) {
    toast(t("hi_clear_failed", { e: e.message }), true);
  }
  render(); // shows what the server really has
}

async function render() {
  let items = [], failed = null;
  try { items = await api.get("/history"); } catch (e) { failed = e; }
  if (!Array.isArray(items)) items = [];
  root.textContent = "";
  const body = h("tbody");
  // A failed read is an error, never "no history" (the list may well have entries).
  if (failed) body.append(h("tr", {}, h("td", { class: "empty err", colspan: "5" }, t("hi_load_failed", { e: failed.message }), " ",
    h("button", { class: "btn subtle sm", onclick: render }, t("hi_retry")))));
  else if (!items.length) body.append(h("tr", {}, h("td", { class: "empty", colspan: "5" }, state.settings?.history === false ? t("hi_off") : t("hi_empty"))));
  const fmt = new Intl.DateTimeFormat(getLang() === "ar" ? "ar-IQ" : "en-GB", { dateStyle: "medium", timeStyle: "short" });
  for (const it of items) {
    body.append(h("tr", { class: it.state === "open" ? "warn" : "" },
      h("td", {}, h("span", { class: "fname", html: icon(/\.pdf$/i.test(it.name || "") ? "document_pdf" : "image") }, " ", h("bdi", {}, it.name || "—"))),
      h("td", {}, n(it.pages)),
      h("td", {}, h("span", { class: `chip ${stateCls(it.state)}` }, t("rv_rows", { n: n(it.rows) }), " — ", stateText(it))),
      h("td", {}, fmt.format(new Date(it.at * 1000))),
      h("td", { class: "act" }, h("button", { class: "btn subtle sm", onclick: () => reopen(it) }, t(it.state === "open" ? "hi_continue" : "hi_open")))));
  }
  root.append(
    h("div", { class: "hello" }, h("div", {}, h("h1", {}, t("hi_title")), h("p", {}, t("hi_sub"))), h("span", { class: "grow" }),
      items.length ? h("button", { class: "btn", onclick: clearAll }, h("span", { html: icon("delete") }), " ", t("hi_clear")) : null),
    h("table", { class: "list" }, h("thead", {}, h("tr", {}, h("th", {}, t("hi_file")), h("th", {}, t("hi_pages")), h("th", {}, t("hi_result")), h("th", {}, t("hi_when")), h("th", {}))), body));
}

export default {
  name: "history",
  view: true,
  nav: { label: "nav_history", icon: "history" },
  init(ctx) {
    root = ctx.root;
    on("view", (v) => { if (v === "history") render(); });
  },
};
