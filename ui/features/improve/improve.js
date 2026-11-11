// "Help improve" (opt-in anonymous counts of reading mistakes): the one-time Home card, the
// Settings row and the "What we send" dialog (GET /improve/preview, DELETE /improve/queue).
// No view of its own. Cross-feature: home.js shows improveCard(); settings.js shows improveRow()
// and passes its save(); emits "settings".
import { api } from "../../core/api.js";
import { state, emit } from "../../core/state.js";
import { registerStrings, t, n } from "../../core/i18n.js";
import { h, toast, modal } from "../../core/dom.js";
import { icon } from "../../core/icons.js";
import strings from "./strings.js";

registerStrings("improve", strings);

const KINDS = { amount: "imp_k_amount", date: "imp_k_date", serial: "imp_k_serial", "text-token": "imp_k_text" };
// Shown only while the option is off, so the dialog is never empty of meaning. Not data.
const EXAMPLE = [{ fixed: "٨", read: "٣", n: 2 }, { fixed: "5", read: "S", n: 1 }];

function times(k) {
  if (k === 1) return t("imp_once");
  if (k === 2) return t("imp_twice");
  return t(k <= 10 ? "imp_few" : "imp_many", { n: n(k) });
}

async function putSettings(patch) {
  state.settings = await api.put("/settings", { ...state.settings, ...patch });
  emit("settings", state.settings);
}

function sumBy(list, key) {
  const m = new Map();
  for (const x of list || []) { const k = key(x); m.set(k, (m.get(k) || 0) + (x.n || 0)); }
  return m;
}

function pairsList(pairs) {
  return h("ul", { class: "imp-pairs" }, ...pairs.map((p) => h("li", {},
    h("bdi", { class: "imp-ch" }, p.fixed), " ", h("span", { class: "imp-ar" }, t("imp_arrow")), " ", h("bdi", { class: "imp-ch" }, p.read), ": ", h("span", {}, times(p.n)))));
}

function rawBlock(label, obj) {
  return h("details", { class: "imp-raw" }, h("summary", {}, label), h("pre", { dir: "ltr" }, JSON.stringify(obj, null, 2)));
}

function fill(box, p, close, refresh) {
  box.textContent = "";
  const all = [...(p.payload?.confusions || []), ...(p.waiting?.confusions || [])];
  const fixes = [...(p.payload?.corrections || []), ...(p.waiting?.corrections || [])];
  const pairs = [...sumBy(all, (c) => `${c.fixed}\u0000${c.read}`)].map(([k, v]) => { const [fixed, read] = k.split("\u0000"); return { fixed, read, n: v }; })
    .sort((a, b) => b.n - a.n);
  const kinds = [...sumBy(fixes, (c) => c.kind)].filter(([k]) => KINDS[k]).map(([k, v]) => `${t(KINDS[k])}: ${n(v)}`);
  const waiting = (p.waiting?.corrections?.length || 0) + (p.waiting?.confusions?.length || 0);
  let now;
  if (!p.enabled) now = [h("p", {}, t("imp_dlg_off")), h("p", { class: "faint" }, t("imp_dlg_example")), h("p", { class: "imp-legend" }, t("imp_dlg_legend")), pairsList(EXAMPLE)];
  else if (!pairs.length && !kinds.length) now = [h("p", {}, t("imp_dlg_empty"))];
  else now = [kinds.length ? h("p", {}, t("imp_dlg_fixes", { list: kinds.join(" · ") })) : null, pairs.length ? [h("p", { class: "imp-legend" }, t("imp_dlg_legend")), pairsList(pairs)] : null];
  // Native append() would print a null as "null": filter the optional parts out.
  box.append(...[
    h("h2", {}, t("imp_what")),
    h("p", {}, t("imp_dlg_intro")),
    h("p", { class: "imp-never" }, h("span", { html: icon("lock_closed", 16) }), h("span", {}, t("imp_dlg_never"))),
    h("h3", {}, t("imp_dlg_now")),
    ...now.flat(),
    h("p", { class: "imp-note" }, h("span", { html: icon("info", 16) }), h("span", {}, p.endpoint ? t("imp_weekly") : t("imp_no_endpoint"))),
    p.bytes ? h("p", { class: "faint" }, t("imp_dlg_size", { n: n(p.bytes) })) : null,
    rawBlock(t("imp_dlg_raw"), p.payload),
    waiting ? rawBlock(t("imp_dlg_raw_wait"), p.waiting) : null,
    h("div", { class: "acts" },
      h("button", { class: "btn", onclick: async () => {
        try { await api.del("/improve/queue"); toast(t("imp_deleted")); await refresh(); } catch (e) { toast(t("imp_delete_failed", { e: e.message }), true); }
      } }, h("span", { html: icon("delete") }), " ", t("imp_delete")),
      h("button", { class: "btn primary", autofocus: true, onclick: () => close(null) }, t("common_close"))),
  ].filter(Boolean));
}

/** The "What we send" dialog: the next upload in plain words, then the raw JSON. */
export async function showWhatWeSend() {
  let p;
  try { p = await api.get("/improve/preview"); } catch (e) { toast(e.message, true); return; }
  await modal((box, close) => {
    box.classList.add("imp-dlg");
    const refresh = async () => { fill(box, await api.get("/improve/preview"), close, refresh); };
    fill(box, p, close, refresh);
  });
}

function link() {
  return h("button", { class: "imp-link", onclick: showWhatWeSend }, t("imp_what"));
}

/** The one-time Home card, or null once answered (improve_prompted) or switched on. */
export function improveCard() {
  const s = state.settings || {};
  if (s.improve_stats || s.improve_prompted) return null;
  const card = h("section", { class: "imp-card", "aria-labelledby": "imp-card-t" });
  const answer = async (patch, msg) => {
    try {
      await putSettings({ ...patch, improve_prompted: true });
      card.remove();
      if (msg) toast(msg);
    } catch (e) { toast(e.message, true); }
  };
  card.append(
    h("span", { class: "imp-ic", html: icon("sparkle", 20) }),
    h("div", { class: "tx" }, h("b", { id: "imp-card-t" }, t("imp_title")), h("small", {}, t("imp_card_d")), link()),
    h("div", { class: "imp-acts" },
      h("button", { class: "btn subtle", onclick: () => answer({}) }, t("imp_not_now")),
      h("button", { class: "ex-switch", role: "switch", "aria-checked": "false", "aria-labelledby": "imp-card-t", onclick: () => answer({ improve_stats: true }, t("imp_thanks")) })));
  return card;
}

/** The Settings row; `save(patch)` is Settings' own (it saves and re-renders), true on success. */
export async function improveRow({ row, save }) {
  const on = !!state.settings.improve_stats;
  const p = await api.get("/improve/preview").catch(() => null);
  const toggle = async () => {
    const ok = await save(on ? { improve_stats: false } : { improve_stats: true, improve_prompted: true });
    if (ok && on) toast(t("imp_deleted"));
  };
  const desc = h("span", {}, t("imp_row_d"), " ", link());
  const r = row(t("imp_title"), desc, h("button", { class: `ex-switch${on ? " on" : ""}`, role: "switch", "aria-checked": String(on), "aria-label": t("imp_title"), onclick: toggle }));
  if (p && !p.endpoint) r.querySelector(".tx").append(h("small", { class: "imp-note" }, h("span", { html: icon("info", 14) }), h("span", {}, t("imp_no_endpoint"))));
  return r;
}

export default { name: "improve" };
