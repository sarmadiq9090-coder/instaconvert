// Screenshots of the running `instaconvert --serve 8791` (temporary data folder,
// synthetic data only), in ar/en x light/dark, at 1366x768 (the Store's minimum).
//   node shoot.mjs <token> <out dir> <launch key>   (both printed by --serve)
// Views come from views.json: {name, hash} (the UI module adds its screens there).
import { existsSync, mkdirSync, readFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";

// Owner-eval LOCK: the owner's own documents may be on this PC (`--cli owner-eval` made
// <data>\owner-eval\LOCK). Never take screenshots here. Checked before anything else runs,
// in the override folder and in the default data folder alike.
const dataRoots = [
  process.env.INSTACONVERT_DATA_DIR,
  process.env.LOCALAPPDATA && join(process.env.LOCALAPPDATA, "InstaConvert"),
  join(homedir(), ".local", "share", "InstaConvert"),
].filter(Boolean);
if (dataRoots.some((d) => existsSync(join(d, "owner-eval", "LOCK")))) {
  console.error("refused: owner-eval LOCK found (owner documents may be on this PC); screenshots are not allowed here");
  process.exit(3);
}

const { chromium } = await import("playwright");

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
