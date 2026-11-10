// Settings: language (follow Windows / ar / en), theme (follow Windows / light / dark),
// default reading mode, Review sheet default, history on/off + clear, learned layouts on/off +
// forget, "help improve" (improve.improveRow), shortcuts, about.
// Every change is PUT to /api/app/settings at once (the server validates and saves).
// Cross-feature: emits "settings" (main.js applies the theme) and "relabel" (language);
// review.showShortcuts(); home/modes.js syncNavPrivacy().
import { api } from "../../core/api.js";
import { state, emit, on } from "../../core/state.js";
import { registerStrings, setLang, t, n } from "../../core/i18n.js";
import { h, toast, modal } from "../../core/dom.js";
import { icon } from "../../core/icons.js";
import { showShortcuts } from "../review/review.js";
import { syncNavPrivacy } from "../home/modes.js";
import { onlineCard } from "../online/online.js";
import { improveRow } from "../improve/improve.js";
import strings from "./strings.js";

registerStrings("settings", strings);

let root, ctx;

/** Save and re-render; true on success (failures show a toast). */
async function save(patch) {
  try {
    const before = state.settings;
    state.settings = await api.put("/settings", { ...state.settings, ...patch });
    emit("settings", state.settings);
    if ("mode" in patch) { state.mode = state.settings.mode; syncNavPrivacy(); }
    if (state.settings.lang !== before.lang) {
      const info = await api.get("/info");
      state.info = { ...state.info, lang: info.lang };
      setLang(info.lang);
      emit("relabel");
    } else {
      render();
    }
    return true;
  } catch (e) {
    toast(e.message, true);
    return false;
  }
}

function seg(name, value, options) {
  return h("div", { class: "seg se-seg", role: "radiogroup", "aria-label": t(name) }, ...options.map(([v, label, ic]) =>
    h("button", { class: value === v ? "on" : "", role: "radio", "aria-checked": String(value === v), onclick: () => value !== v && save({ [name.slice(3)]: v }) },
      ic ? h("span", { html: icon(ic) }) : null, t(label))));
}

const SWITCH_LABEL = { review: "se_review", history: "se_history_on", learn_layouts: "se_learn", online_enabled: "onl_setting" };

function sw(key, on) {
  return h("button", { class: `ex-switch${on ? " on" : ""}`, role: "switch", "aria-checked": String(on), "aria-label": t(SWITCH_LABEL[key]), onclick: () => save({ [key]: !on }) });
}

async function forgetLayouts() {
  const ok = await modal((box, close) => box.append(h("h2", {}, t("se_learn_forget")), h("p", {}, t("se_learn_forget_q")),
    h("div", { class: "acts" }, h("button", { class: "btn", onclick: () => close(false) }, t("common_cancel")), h("button", { class: "btn primary", autofocus: true, onclick: () => close(true) }, t("se_learn_forget")))));
  if (!ok) return;
  try {
    await api.del("/layouts");
    toast(t("se_learn_forgot"));
    render();
  } catch (e) {
    toast(t("se_learn_forget_failed", { e: e.message }), true);
  }
}

function row(title, desc, ctl) {
  return h("div", { class: "se-row" }, h("div", { class: "tx" }, h("b", {}, title), desc ? h("small", {}, desc) : null), ctl);
}

async function render() {
  if (!root || !state.settings) return;
  const s = state.settings, info = state.info;
  const crashes = await api.get("/crashes").catch(() => ({ count: 0 }));
  // Off: not even asked for (the server would not read them anyway).
  const layouts = s.learn_layouts ? await api.get("/layouts").catch(() => null) : null;
  const improve = await improveRow({ row, save });
  const online = await onlineCard({ row, sw: () => sw("online_enabled", !!s.online_enabled), refresh: render });
  root.textContent = "";
  root.append(
    h("div", { class: "hello" }, h("div", {}, h("h1", {}, t("se_title")), h("p", {}, t("se_sub")))),
    h("section", { class: "se-card" },
      row(t("se_lang"), null, seg("se_lang", s.lang, [["auto", "se_lang_auto", "desktop"], ["ar", "se_lang_ar"], ["en", "se_lang_en"]])),
      row(t("se_theme"), null, seg("se_theme", s.theme, [["auto", "se_theme_auto", "desktop"], ["light", "se_theme_light"], ["dark", "se_theme_dark"]])),
      row(t("se_mode"), t("se_mode_d"), seg("se_mode", s.mode, [["fast", "mode_fast", "flash"], ["accurate", "mode_accurate", "target_arrow"]]))),
    h("section", { class: "se-card" },
      row(t("se_review"), t("se_review_d"), sw("review", s.review)),
      row(t("se_history_on"), t("se_history_d"), h("div", { class: "se-ctl" },
        h("button", { class: "btn subtle sm", onclick: () => ctx.show("history") }, t("nav_history")), sw("history", s.history))),
      row(t("se_learn"), t("se_learn_d"), h("div", { class: "se-ctl" },
        layouts ? h("small", {}, t("se_learn_n", { n: n(layouts.items.length) })) : null,
        layouts && layouts.items.length ? h("button", { class: "btn subtle sm", onclick: forgetLayouts }, t("se_learn_forget")) : null,
        sw("learn_layouts", s.learn_layouts))),
      improve),
    ...(online ? [online] : []),
    h("section", { class: "se-card" },
      row(t("se_keys"), null, h("button", { class: "btn", onclick: () => showShortcuts() }, h("span", { html: icon("keyboard") }), " ", t("se_keys_show"), " ", h("kbd", {}, "F1")))),
    h("section", { class: "se-card about" },
      h("div", { class: "se-row" }, h("img", { src: "core/icon-32.png", alt: "", width: "32", height: "32" }),
        h("div", { class: "tx" }, h("b", {}, info.name), h("small", {}, t("se_version", { v: info.version }), " · ", t("beta"), " · ", t("se_schema", { s: "" }), h("span", { class: "mono" }, info.schema)), h("small", {}, t("se_free")))),
      h("div", { class: "se-row" }, h("div", { class: "tx" }, h("b", {}, t("se_report")), h("small", {}, h("bdi", { dir: "ltr" }, t("se_report_d", { url: info.support_url }))), crashes.count ? h("small", {}, t("se_crashes", { n: n(crashes.count) })) : null),
        h("a", { class: "btn", href: info.support_url, target: "_blank", rel: "noopener noreferrer" }, h("span", { html: icon("person_feedback") }), " ", t("se_open_link"))),
      h("div", { class: "se-row" }, h("div", { class: "tx" }, h("b", {}, t("se_releases")), h("small", {}, h("bdi", { dir: "ltr" }, info.releases_url))),
        h("a", { class: "btn", href: info.releases_url, target: "_blank", rel: "noopener noreferrer" }, h("span", { html: icon("sparkle") }), " ", t("se_open_link")))));
}

export default {
  name: "settings",
  view: true,
  nav: { label: "nav_settings", icon: "settings", bottom: true },
  init(c) {
    ctx = c;
    root = c.root;
    on("view", (v) => { if (v === "settings") render(); });
  },
  onKey(e) {
    if (e.ctrlKey && e.key === ",") { ctx.show("settings"); return true; }
    return false;
  },
};
