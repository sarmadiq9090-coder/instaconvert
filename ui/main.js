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
  nav.append(h("div", { class: "privacy", id: "privacy", html: icon("lock_closed") }, h("span", {}, h("b", {}, t("privacy_local_t")), t("privacy_local_d"))));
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
    const f = { ...mod.default, order: meta.order ?? 100, escOrder: meta.escOrder ?? 100 };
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

on("settings", (s) => {
  state.settings = s;
  applyTheme(s.theme);
});
on("relabel", () => { buildNav(); translateDom(); emit("view", state.view); });

// Esc: the first feature (in escOrder) that handles it wins. Other keys go to the visible view.
document.addEventListener("keydown", (e) => {
  if (e.defaultPrevented) return;
  if (e.key === "Escape") {
    for (const f of [...features].sort((a, b) => a.escOrder - b.escOrder)) if (f.onEscape?.()) { e.preventDefault(); return; }
  }
  for (const f of features) if (f.onKey?.(e)) { e.preventDefault(); return; }
});

boot().catch((e) => {
  document.body.textContent = `${e.message}`;
  console.error(e);
});
