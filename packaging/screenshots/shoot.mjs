// Screenshots of the running `instaconvert --serve 8791` (temporary data folder,
// synthetic data only), in ar/en x light/dark, at 1366x768 (the Store's minimum).
//   node shoot.mjs <token> <out dir> <launch key>   (both printed by --serve)
// Views come from views.json: {name, hash} (the UI module adds its screens there).
import { chromium } from "playwright";
import { mkdirSync, readFileSync } from "node:fs";

const [token, out = "shots", key = ""] = process.argv.slice(2);
const base = "http://127.0.0.1:8791/";
const views = JSON.parse(readFileSync(new URL("./views.json", import.meta.url)));
mkdirSync(out, { recursive: true });

const api = async (path, init = {}) => {
  const r = await fetch(base + "api/app/" + path, { ...init, headers: { "x-ic-token": token, "content-type": "application/json", ...(init.headers || {}) } });
  if (!r.ok) throw new Error(`${path}: HTTP ${r.status}`);
  return r.json();
};

const browser = await chromium.launch();
let errors = 0;
for (const lang of ["ar", "en"]) {
  for (const theme of ["light", "dark"]) {
    const settings = await api("settings");
    await api("settings", { method: "PUT", body: JSON.stringify({ ...settings, lang, theme }) });
    const page = await browser.newPage({ viewport: { width: 1366, height: 768 }, colorScheme: theme, locale: lang });
    page.on("pageerror", (e) => { errors++; console.error(`[${lang}-${theme}] page error: ${e.message}`); });
    page.on("console", (m) => { if (m.type() === "error") { errors++; console.error(`[${lang}-${theme}] console: ${m.text()}`); } });
    for (const v of views) {
      await page.goto(base + "?k=" + key + (v.hash ? "#" + v.hash : ""));
      await page.waitForLoadState("networkidle");
      await page.screenshot({ path: `${out}/${v.name}-${lang}-${theme}.png` });
      console.log(`${out}/${v.name}-${lang}-${theme}.png`);
    }
    await page.close();
  }
}
await browser.close();
if (errors) { console.error(`${errors} console/page errors`); process.exit(1); }
