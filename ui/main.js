// Boot: language, theme, then every feature the server lists (ui/features/*/feature.json).
// There is no central feature list to edit: a new folder with feature.json is picked up.
import { api } from "./core/api.js";
import { state, emit, on } from "./core/state.js";
import { registerStrings, setReasons, setLang, t, translateDom } from "./core/i18n.js";
import { h, $ } from "./core/dom.js";
import { icon } from "./core/icons.js";
import core from "./core/strings.js";

registerStrings("core", core);
const features = [];

export function show(view) {
  state.view = view;
  // feature.json "hideNav": true hides the side navigation while that view is shown.
  document.body.classList.toggle("nav-hidden", !!features.find((f) => f.name === view)?.hideNav);
  for (const v of document.querySelectorAll("#views > .view")) v.hidden = v.dataset.view !== view;
  for (const a of document.querySelectorAll("#nav a[data-view]")) a.classList.toggle("on", a.dataset.view === view);
  emit("view", view);
}

export function applyTheme(theme) {
  const dark = theme === "dark" || (theme === "auto" && matchMedia("(prefers-color-scheme: dark)").matches);
  document.documentElement.dataset.theme = dark ? "dark" : "light";
}

function buildNav() {
  const nav = $("#nav");
  nav.textContent = "";
  const top = features.filter((f) => f.nav && !f.nav.bottom).sort((a, b) => a.order - b.order);
  const bottom = features.filter((f) => f.nav && f.nav.bottom).sort((a, b) => a.order - b.order);
  const link = (f) => h("a", { tabindex: "0", "data-view": f.view ? f.name : null, onclick: () => (f.nav.onclick ? f.nav.onclick() : show(f.name)),
    onkeydown: (e) => { if (e.key === "Enter") e.target.click(); }, html: icon(f.nav.icon, 20) }, " ", t(f.nav.label));
  for (const f of top) nav.append(link(f));
  nav.append(h("div", { class: "grow" }));
  nav.append(h("div", { class: "privacy", id: "privacy" }));
  renderPrivacy();
  nav.append(h("div", { class: "sep" }));
  for (const f of bottom) nav.append(link(f));
  nav.querySelector(`a[data-view="${state.view}"]`)?.classList.add("on");
}

async function boot() {
  const [info, reasons] = await Promise.all([api.get("/info"), api.get("/reasons")]);
  state.info = info;
  state.settings = info.settings;
  state.mode = info.settings.mode || "fast";
  setReasons(reasons);
  setLang(info.lang);
  applyTheme(info.settings.theme);
  matchMedia("(prefers-color-scheme: dark)").addEventListener("change", () => applyTheme(state.settings.theme));
  document.title = info.name;
  const host = $("#views");
  for (const name of info.features) {
    const meta = await fetch(`features/${name}/feature.json`).then((r) => r.json());
    if (meta.css) document.head.append(h("link", { rel: "stylesheet", href: `features/${name}/${name}.css` }));
    const mod = await import(`./features/${name}/${name}.js`);
    const f = { ...mod.default, order: meta.order ?? 100, escOrder: meta.escOrder ?? 100, hideNav: !!meta.hideNav };
    if (f.view) {
      f.root = h("section", { class: "view", "data-view": name, hidden: true });
      host.append(f.root);
    }
    features.push(f);
  }
  features.sort((a, b) => a.order - b.order);
  for (const f of features) f.init?.({ root: f.root, show });
  buildNav();
  translateDom();
  show("home");
  await Promise.all(features.map((f) => f.start?.()));
}

// Privacy class of the active mode or open document: local | private | public | depends.
// Any feature reports it with emit("privacy", cls, provider); the nav box follows it.
const PRIVACY_ICON = { local: "lock_closed", private: "shield_checkmark", public: "globe", depends: "info" };
function renderPrivacy() {
  const box = document.getElementById("privacy");
  if (!box) return;
  const cls = PRIVACY_ICON[state.privacy] ? state.privacy : "local";
  box.className = `privacy ${cls === "local" ? "" : cls === "public" ? "public" : "remote"}`.trim();
  box.textContent = "";
  box.append(h("span", { html: icon(PRIVACY_ICON[cls]) }), h("span", {}, h("b", {}, t(`privacy_${cls}_t`, { provider: state.provider || "" })), t(`privacy_${cls}_d`, { provider: state.provider || "" })));
}
on("privacy", (cls, provider) => {
  state.privacy = cls;
  state.provider = provider || null;
  renderPrivacy();
});

on("settings", (s) => {
  state.settings = s;
  applyTheme(s.theme);
});
on("relabel", () => { buildNav(); translateDom(); emit("view", state.view); });

// Keys. Controls keep their own keys: Esc, arrows, Space and Enter typed into an input, or
// pressed on a button/link/tab/switch, never reach the features (an Esc in a search box must
// not resolve a flag). F1 is global: the first feature with help() shows it.
const TYPING = "input, textarea, select, [contenteditable='true']";
const PRESSABLE = "button, a[href], summary, [role='button'], [role='tab'], [role='switch'], [role='checkbox'], [role='radio'], [role='menuitem']";
function ownKey(e) {
  const el = e.target instanceof Element ? e.target : null;
  if (!el) return false;
  if (el.closest(TYPING)) {
    // While typing, only function keys and the app-wide Ctrl+E / Ctrl+O / Ctrl+, reach the features.
    if (/^F\d+$/.test(e.key)) return false;
    if (e.ctrlKey && ["e", "o", ","].includes(e.key.toLowerCase())) return false;
    return true;
  }
  if (el.closest(PRESSABLE)) return e.key === " " || e.key === "Enter";
  return false;
}
document.addEventListener("keydown", (e) => {
  if (e.defaultPrevented || ownKey(e)) return;
  if (e.key === "F1") {
    e.preventDefault();
    features.find((f) => f.help)?.help();
    return;
  }
  if (e.key === "Escape") {
    for (const f of [...features].sort((a, b) => a.escOrder - b.escOrder)) if (f.onEscape?.(e)) { e.preventDefault(); return; }
  }
  for (const f of features) if (f.onKey?.(e)) { e.preventDefault(); return; }
});

boot().catch((e) => {
  document.body.textContent = `${e.message}`;
  console.error(e);
});
