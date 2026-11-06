// Processing: the live page/row strip while files are read (design 2-processing).
// It owns the conversion job: home calls convertFiles(); on success the last document opens
// in Review (emit "doc"). Batch: one strip tile per file, each with its real result badge.
// Streaming: if the server answers /convert with `application/x-ndjson`, tiles become pages and
// rows appear as they are read; otherwise the strip shows the file being read with the real
// elapsed time — never an invented progress. Progress counts `page` events and nothing else: the
// worker reads pages in groups and sends a group's events together, so the count moves in steps
// and never names a page as "being read now".
// Cross-feature: emits "doc"; uses home's modePill/errorText strings (err_*), home/modes.js.
import { state, emit } from "../../core/state.js";
import { registerStrings, t, n } from "../../core/i18n.js";
import { h, toast } from "../../core/dom.js";
import { icon } from "../../core/icons.js";
import { modePill } from "../home/modes.js";
import { onlineArmed } from "../online/online.js";
import strings from "./strings.js";

registerStrings("processing", strings);

const TOKEN = document.querySelector('meta[name="ic-token"]')?.content ?? "";
let root, ctx, job = null, timer = null;

export function errorText(e) {
  const k = { password: "err_password", unsupported: "err_unsupported", corrupt: "err_corrupt", too_big: "err_too_big", no_pdfium: "err_no_pdfium", no_engine: "err_no_engine", no_vc_runtime: "err_no_vc_runtime", no_text_read: "err_no_text_read", timeout: "err_timeout", sandbox: "err_sandbox", internal: "err_internal" }[e.code];
  return k ? t(k) : t("err_generic", { e: e.message });
}

export const busy = () => job !== null;

/** POST one file; consumes NDJSON progress when the server streams, else plain JSON. */
async function convertOne(file, onEvent, signal) {
  const q = new URLSearchParams({ name: file.name || "screenshot.png", mode: state.mode });
  // Online chosen: a file nothing here can read still gives its page images (no models needed).
  if (onlineArmed()) q.set("online", "1");
  const r = await fetch(`/api/app/convert?${q}`, { method: "POST", body: file, signal, headers: { "X-IC-Token": TOKEN, Accept: "application/x-ndjson, application/json" } });
  const type = r.headers.get("content-type") || "";
  if (type.includes("application/x-ndjson") && r.body) {
    const reader = r.body.pipeThrough(new TextDecoderStream()).getReader();
    let buf = "", done = null;
    for (;;) {
      const { value, done: end } = await reader.read();
      if (value) buf += value;
      let i;
      while ((i = buf.indexOf("\n")) >= 0) {
        const line = buf.slice(0, i).trim();
        buf = buf.slice(i + 1);
        if (!line) continue;
        const ev = JSON.parse(line);
        if (ev.ev === "error") { const e = new Error(ev.error); e.code = ev.error; throw e; }
        if (ev.ev === "done") done = ev;
        else onEvent(ev);
      }
      if (end) break;
    }
    if (!done) throw Object.assign(new Error("internal"), { code: "internal" });
    return done;
  }
  const data = type.includes("application/json") ? await r.json() : null;
  if (!r.ok) { const e = new Error((data && data.error) || `HTTP ${r.status}`); e.code = data && data.error; throw e; }
  return data;
}

/** Convert files one by one; open the last success in Review. */
export async function convertFiles(files) {
  files = [...files];
  if (job || !files.length) return;
  const ctl = new AbortController();
  job = { files, i: 0, results: files.map(() => null), pages: 0, pageInfo: [], rows: [], columns: [], flags: 0, live: false, t0: Date.now(), ctl };
  ctx.show("processing");
  render();
  timer = setInterval(paintFacts, 1000);
  let last = null;
  try {
    for (const [i, f] of files.entries()) {
      job.i = i;
      Object.assign(job, { pages: 0, pageInfo: [], rows: [], columns: [], flags: 0, live: false, t0: Date.now() });
      render();
      try {
        // Cancel answers at once, whatever the transport is doing.
        const aborted = new Promise((_, rej) => ctl.signal.addEventListener("abort", () => rej(new Error("cancelled")), { once: true }));
        const res = await Promise.race([convertOne(f, (ev) => onStream(ev), ctl.signal), aborted]);
        job.results[i] = { ok: true, rows: res.doc.summary.rows, open: res.doc.summary.open };
        last = res;
      } catch (e) {
        if (ctl.signal.aborted) break;
        job.results[i] = { ok: false };
        toast(`${f.name || ""}: ${errorText(e)}`, true);
      }
      paintStrip();
    }
  } finally {
    const cancelled = ctl.signal.aborted;
    const n0 = files.length, ok = job.results.filter((r) => r?.ok).length;
    clearInterval(timer);
    job = null;
    if (cancelled) { toast(t("pr_cancelled")); ctx.show("home"); }
    else if (last) { if (n0 > 1) toast(t("pr_batch_done", { ok: n(ok), n: n(n0) })); emit("doc", last.doc, last.id); }
    else ctx.show("home");
  }
}

export function cancel() {
  if (!job) return false;
  job.ctl.abort();
  return true;
}

// ---- streaming events (proposed contract; see the feature header)
function onStream(ev) {
  if (!job) return;
  if (ev.ev === "start") { job.pages = ev.pages || 0; job.live = true; }
  if (ev.ev === "page") {
    job.live = true;
    if (ev.columns?.length) job.columns = ev.columns;
    job.rows.push(...(ev.rows || []));
    job.flags += ev.flags || 0;
    job.pageInfo[ev.i] = { rows: (ev.rows || []).length, flags: ev.flags || 0 };
  }
  render();
}

/** Pages whose event has arrived. */
const pagesRead = () => job.pageInfo.filter(Boolean).length;
/** Every page has arrived, and the document has not: its checks are running. */
const allRead = () => job.live && job.pages > 0 && pagesRead() >= job.pages;
/** The first page with no event yet. */
const nextPage = () => { const k = job.pageInfo.findIndex((p) => !p); return k >= 0 ? k : job.pageInfo.length; };

// ---- render
const lines = () => [h("i", { class: "w60" }), h("i"), h("i"), h("i"), h("i"), h("i"), h("i", { class: "w70" })];

/** The tiles shown, around the current one: a long document or a folder must not push it off
 *  the strip. The count beside them and the Match bar below stay on the whole file. */
const TILES = 9;
function tileRange(cur, total) {
  const from = Math.max(0, Math.min(cur - (TILES >> 1), total - TILES));
  return Array.from({ length: Math.min(TILES, total) }, (_, k) => from + k);
}

function tiles() {
  if (job.live && job.pages) {
    const next = nextPage();
    return tileRange(next, job.pages).map((p) => {
      const info = job.pageInfo[p];
      if (info) return h("div", { class: "pg" }, h("span", { class: "no" }, n(p + 1)), ...lines(), h("b", { class: info.flags ? "w" : "", html: icon(info.flags ? "warning_f" : "checkmark", 12) }, " ", n(info.flags || info.rows)));
      if (p === next) return h("div", { class: "pg cur" }, h("span", { class: "done" }), h("span", { class: "no" }, n(p + 1)), ...lines(), h("span", { class: "beam" }));
      return h("div", { class: "pg todo" }, h("span", { class: "no" }, n(p + 1)), ...lines());
    });
  }
  return tileRange(job.i, job.files.length).map((i) => {
    const f = job.files[i];
    const r = job.results[i];
    const title = f.name || "";
    if (r) return h("div", { class: "pg", title }, h("span", { class: "no" }, n(i + 1)), ...lines(),
      r.ok ? h("b", { class: r.open ? "w" : "", html: icon(r.open ? "warning_f" : "checkmark", 12) }, " ", n(r.open || r.rows)) : h("b", { class: "bad", html: icon("dismiss", 12) }, " ", t("pr_tile_err")));
    if (i === job.i) return h("div", { class: "pg cur", title }, h("span", { class: "no" }, n(i + 1)), ...lines(), h("span", { class: "beam run" }));
    return h("div", { class: "pg todo", title }, h("span", { class: "no" }, n(i + 1)), ...lines());
  });
}

let els = {};
function paintFacts() {
  if (!job || !els.facts) return;
  const f = job.files[job.i];
  const s = Math.max(0, Math.round((Date.now() - job.t0) / 1000));
  els.facts.textContent = "";
  const paged = job.live && job.pages;
  els.facts.append(
    h("span", {}, h("b", {}, paged ? t(allRead() ? "pr_all_read" : "pr_pages_read", { i: n(pagesRead()), n: n(job.pages) }) : t("pr_reading_file", { name: f.name || "—" }))),
    h("span", {}, paged ? `${t("pr_rows_so_far", { n: n(job.rows.length) })} · ${t("pr_elapsed", { s: n(s) })}` : job.files.length > 1 ? t("pr_file_i", { i: n(job.i + 1), n: n(job.files.length) }) : t("pr_elapsed", { s: n(s) })),
    job.live ? h("span", { class: job.flags ? "w" : "" }, job.flags ? h("span", { html: icon("warning_f", 12) }) : null, " ", job.flags ? t("pr_flags_so_far", { n: n(job.flags) }) : t("pr_no_flags_yet")) : h("span", { class: "faint" }, job.files.length > 1 ? t("pr_elapsed", { s: n(s) }) : ""));
}

function paintStrip() {
  if (!job || !els.strip) return;
  const paged = job.live && job.pages;
  const total = paged ? job.pages : job.files.length;
  const done = paged ? pagesRead() : job.results.filter(Boolean).length;
  els.count.textContent = "";
  // Pages: how many are read. Files: which one is being read.
  els.count.append(h("b", {}, n(paged ? done : Math.min(done + 1, total))), h("span", {}, `/ ${n(total)}`));
  els.pages.textContent = "";
  els.pages.append(...tiles());
  els.strip.style.setProperty("--pr", `${Math.round((done / Math.max(total, 1)) * 100)}%`);
  paintFacts();
}

function liveTable() {
  const cols = job.columns;
  const tbl = h("table", { class: "grid", role: "grid" },
    h("thead", {}, h("tr", {}, h("th", { class: "idx" }, "#"), ...cols.map((c) => h("th", {}, h("span", { dir: "auto" }, c.header || c.key))))),
    h("tbody", {}, ...job.rows.slice(-40).map((row, k, arr) => h("tr", { class: k === arr.length - 1 ? "live" : "" },
      h("td", { class: "idx" }, n(job.rows.length - arr.length + k + 1)),
      ...cols.map((c) => { const cell = row.cells?.find((x) => x.col === c.key); return h("td", { dir: "auto" }, cell?.raw ?? ""); }))),
    ...[0, 1, 2].map(() => h("tr", { class: "skel" }, h("td", { class: "idx" }), ...cols.map(() => h("td", {}, h("i")))))));
  return h("div", { class: "pane pr-live" }, h("div", { class: "bar" }, h("span", { class: "lbl", html: icon("table") }, " ", t("pr_live_t")), h("span", { class: "hint" }, t("pr_live_d"))), h("div", { class: "tbl" }, tbl));
}

function render() {
  if (!root || !job) return;
  const f = job.files[job.i];
  root.textContent = "";
  els = {};
  els.count = h("div", { class: "count" });
  els.facts = h("div", { class: "facts", "aria-live": "polite" });
  els.pages = h("div", { class: "pages" });
  els.strip = h("div", { class: "strip pr-strip" }, els.count, els.facts, els.pages,
    h("div", { class: "acts" }, h("button", { class: "btn", onclick: cancel }, t("pr_cancel"), " ", h("kbd", {}, "Esc"))));
  const body = job.live && job.columns.length ? liveTable()
    : h("div", { class: "pane pr-wait" },
      h("div", { class: "sheet" }, h("div", { class: "paper-mini" }, ...lines(), ...lines(), h("span", { class: "scan" }))),
      h("h2", {}, t("pr_wait_t")), h("p", {}, t("pr_wait_d")), job.live && job.pages > 1 ? h("p", {}, t("pr_groups")) : null);
  root.append(
    h("div", { class: "cmd" },
      h("div", { class: "file" }, h("span", { class: "fi", html: icon(/\.pdf$/i.test(f.name || "") ? "document_pdf" : "image", 20) }),
        h("span", {}, h("b", {}, h("bdi", {}, f.name || "—")), h("small", {}, job.files.length > 1 ? t("pr_file_i", { i: n(job.i + 1), n: n(job.files.length) }) : t(`mode_${state.mode}`)))),
      h("span", { class: "grow" }), modePill(state.mode),
      h("span", { class: "chip accent state" }, h("span", { class: "spin" }), " ", t("pr_reading"))),
    els.strip,
    h("div", { class: "pr-body" }, body),
    h("div", { class: "match" }, h("div", { class: "st busy" }, h("span", { class: "spin" }), h("span", {}, t(allRead() ? "pr_match_checking" : "pr_match_busy"), h("small", {}, t("pr_match_busy_d")))),
      h("div", { class: "track" }, h("span", { class: "tl" }, h("b", {}, t("rv_match"))),
        h("div", { class: `zip${(job.pages || job.files.length) > 40 ? " dense" : ""}` }, ...Array.from({ length: Math.max(job.pages || job.files.length, 1) }, (_, p) => {
          const next = job.live ? nextPage() : job.i;
          return h("span", { class: `sg ${(job.live ? job.pageInfo[p] : p < next) ? "" : p === next ? "part" : "todo"}` });
        })))));
  paintStrip();
}

export default {
  name: "processing",
  view: true,
  init(c) { ctx = c; root = c.root; },
  onEscape() { return state.view === "processing" && cancel(); },
};
