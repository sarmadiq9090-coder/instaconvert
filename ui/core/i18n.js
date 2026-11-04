// Strings: every feature registers { ar: {...}, en: {...} }; keys are global, so prefix them.
// Reason texts (flags, Match bar) come from the server (/api/app/reasons), one source of truth.
const tables = { ar: {}, en: {} };
let reasons = {};
let lang = document.documentElement.lang === "en" ? "en" : "ar";

export function registerStrings(feature, s) {
  for (const l of ["ar", "en"]) {
    for (const [k, v] of Object.entries(s[l] || {})) {
      if (k in tables[l]) console.warn(`duplicate string key ${k} (${feature})`);
      tables[l][k] = v;
    }
  }
}
export function setReasons(r) { reasons = r || {}; }
export function getLang() { return lang; }
export function setLang(l) {
  lang = l === "en" ? "en" : "ar";
  document.documentElement.lang = lang;
  document.documentElement.dir = lang === "ar" ? "rtl" : "ltr";
}
function fill(s, vars) {
  return String(s).replace(/\{(\w+)\}/g, (m, k) => (vars && k in vars ? vars[k] : m));
}
export function t(key, vars) {
  const s = tables[lang][key] ?? tables.ar[key];
  if (s === undefined) { console.warn(`missing string ${key}`); return key; }
  return fill(s, vars);
}
export function reason(key, args) {
  const r = reasons[key];
  return fill(r ? r[lang] : key, args);
}
/** Digits as the UI language writes them (Arabic UI shows Arabic-Indic digits in prose). */
export function n(x) {
  const s = String(x);
  return lang === "ar" ? s.replace(/\d/g, (d) => "٠١٢٣٤٥٦٧٨٩"[d]) : s;
}
export function translateDom(root = document) {
  for (const el of root.querySelectorAll("[data-i18n]")) el.textContent = t(el.dataset.i18n);
  for (const el of root.querySelectorAll("[data-i18n-title]")) el.title = t(el.dataset.i18nTitle);
  for (const el of root.querySelectorAll("[data-i18n-placeholder]")) el.placeholder = t(el.dataset.i18nPlaceholder);
}
