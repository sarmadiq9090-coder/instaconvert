// DRAFT receiver for InstaConvert's opt-in "help improve" statistics (instaconvert/improve@1).
// Not deployed. The app ships with an empty endpoint (platform::improve::ENDPOINT), so nothing
// reaches this until the owner deploys it and a release sets the endpoint.
//
// - POST only, gzip JSON `{schema, batch, corrections, confusions}`: the PC's own aggregate,
//   two count maps sorted by key (no records, no order). At most 256 KiB on the wire, 4 MiB
//   unpacked, MAX_KEYS keys per map, each count 1..MAX_COUNT (the PC's own caps).
// - Strict validation that mirrors platform::improve: exact keys, enums, known-format reader
//   ids, single characters from the allowed set, no duplicate keys. One bad entry refuses the
//   whole upload.
// - One D1 batch (a transaction) of five statements: the batch id, old ids out, the daily
//   counter, and one INSERT … SELECT FROM json_each(?) upsert per map (so the statement count
//   never grows with the upload). A retried batch (same id, kept two ISO weeks; the PC drops
//   a batch unsent after 7 days) is answered 204 and stored once.
// - Only aggregate counts are stored, with the ISO week of receipt. No IP, header, user agent
//   or time finer than a week.
// - Rate limit per IP in this isolate's memory only, keyed by a salted hash whose salt is
//   random, never stored and replaced daily. A daily global cap of uploads.
// - Every key counts `n` (corrected values) and `uploads` (batches that had it, so roughly
//   PCs per week). Reading the results: only through the *_public views, which hide keys
//   seen in fewer than 5 uploads (k-threshold on contributors); never publish raw tables.
// - Nothing is logged (no console.* calls; observability is off in wrangler.toml).

const SCHEMA = "instaconvert/improve@1";
const MAX_BODY = 256 * 1024;
const MAX_UNPACKED = 4 * 1024 * 1024;
const MAX_KEYS = 1024;
const MAX_COUNT = 20;
const MAX_READERS = 4;
const PER_IP_PER_HOUR = 3;
const DEFAULT_DAILY_CAP = 5000;
const KEEP_BATCH_DAYS = 14;

const CORR_KEYS = ["app", "readers", "script", "kind", "layout", "cols", "pages", "n"];
const CONF_KEYS = ["app", "readers", "script", "kind", "read", "fixed", "n"];
const ENUMS = {
  script: ["arabic-indic", "western", "latin", "arabic"],
  kind: ["amount", "date", "serial", "text-token"],
  layout: ["statement", "ledger", "invoice", "table", "other"],
  cols: ["0", "1-3", "4-6", "7-9", "10+"],
  pages: ["1", "2-5", "6-20", "21+"],
};

// Digits (western, Arabic-Indic, Persian), Arabic and Latin letters, separators and signs:
// the same set as platform::improve::pair_char.
function pairChar(c) {
  if (typeof c !== "string" || [...c].length !== 1) return false;
  const p = c.codePointAt(0);
  return (
    (p >= 0x30 && p <= 0x39) ||
    (p >= 0x660 && p <= 0x669) ||
    (p >= 0x6f0 && p <= 0x6f9) ||
    (p >= 0x621 && p <= 0x64a) ||
    (p >= 0x41 && p <= 0x5a) ||
    (p >= 0x61 && p <= 0x7a) ||
    ",./:-+()%\u066B\u066C\u060C\u2212".includes(c)
  );
}

function readerOk(id) {
  return typeof id === "string" && /^[a-z][a-z0-9-]{0,31}$/.test(id) && !/[0-9]{2}/.test(id);
}

function exactKeys(o, keys) {
  if (!o || typeof o !== "object" || Array.isArray(o)) return false;
  const k = Object.keys(o);
  return k.length === keys.length && keys.every((x) => k.includes(x));
}

function common(e) {
  if (typeof e.app !== "string" || !/^[0-9]{1,3}\.[0-9]{1,3}$/.test(e.app)) return false;
  if (!ENUMS.script.includes(e.script) || !ENUMS.kind.includes(e.kind)) return false;
  if (!Array.isArray(e.readers) || e.readers.length > MAX_READERS || !e.readers.every(readerOk)) return false;
  for (let i = 1; i < e.readers.length; i++) if (!(e.readers[i - 1] < e.readers[i])) return false;
  return Number.isInteger(e.n) && e.n >= 1 && e.n <= MAX_COUNT;
}

function validCorrection(e) {
  return exactKeys(e, CORR_KEYS) && common(e) && ENUMS.layout.includes(e.layout) && ENUMS.cols.includes(e.cols) && ENUMS.pages.includes(e.pages);
}

function validConfusion(e) {
  return exactKeys(e, CONF_KEYS) && common(e) && pairChar(e.read) && pairChar(e.fixed) && e.read !== e.fixed;
}

const corrKey = (e) => JSON.stringify([e.app, e.readers.join(","), e.script, e.kind, e.layout, e.cols, e.pages]);
const confKey = (e) => JSON.stringify([e.app, e.readers.join(","), e.script, e.kind, e.read, e.fixed]);

// Every entry valid and every key once.
function validList(list, valid, key) {
  if (!Array.isArray(list) || list.length > MAX_KEYS || !list.every(valid)) return false;
  return new Set(list.map(key)).size === list.length;
}

// ISO week of a date, e.g. "2026-W46".
function isoWeek(d) {
  const t = new Date(Date.UTC(d.getUTCFullYear(), d.getUTCMonth(), d.getUTCDate()));
  const day = t.getUTCDay() || 7;
  t.setUTCDate(t.getUTCDate() + 4 - day);
  const y0 = new Date(Date.UTC(t.getUTCFullYear(), 0, 1));
  const w = Math.ceil(((t - y0) / 86400000 + 1) / 7);
  return `${t.getUTCFullYear()}-W${String(w).padStart(2, "0")}`;
}

// --- per-IP limit, memory only -------------------------------------------------------------
let salt = null;
let saltDay = "";
const hits = new Map(); // hash -> {n, reset}

async function ipKey(ip) {
  const day = new Date().toISOString().slice(0, 10);
  if (!salt || saltDay !== day) {
    salt = crypto.getRandomValues(new Uint8Array(32));
    saltDay = day;
    hits.clear();
  }
  const data = new Uint8Array([...salt, ...new TextEncoder().encode(ip)]);
  const h = new Uint8Array(await crypto.subtle.digest("SHA-256", data));
  return [...h.slice(0, 12)].map((b) => b.toString(16).padStart(2, "0")).join("");
}

async function limited(ip) {
  const k = await ipKey(ip || "none");
  const now = Date.now();
  for (const [key, v] of hits) if (v.reset <= now) hits.delete(key);
  const v = hits.get(k) || { n: 0, reset: now + 3600_000 };
  v.n += 1;
  hits.set(k, v);
  return v.n > PER_IP_PER_HOUR;
}

// --- body ----------------------------------------------------------------------------------
async function readCapped(stream, max) {
  const reader = stream.getReader();
  const parts = [];
  let total = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    total += value.length;
    if (total > max) {
      await reader.cancel();
      return null;
    }
    parts.push(value);
  }
  const out = new Uint8Array(total);
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
}

const answer = (status, extra = {}) => new Response(null, { status, headers: { "Cache-Control": "no-store", ...extra } });

export default {
  async fetch(request, env) {
    if (request.method !== "POST") return answer(405, { Allow: "POST" });
    if (new URL(request.url).pathname !== "/v1/improve") return answer(404);
    if ((request.headers.get("Content-Encoding") || "").toLowerCase() !== "gzip") return answer(415);
    if (!(request.headers.get("Content-Type") || "").toLowerCase().startsWith("application/json")) return answer(415);
    const declared = Number(request.headers.get("Content-Length") || "0");
    if (declared > MAX_BODY) return answer(413);
    if (!request.body) return answer(400);
    if (await limited(request.headers.get("CF-Connecting-IP"))) return answer(429, { "Retry-After": "3600" });

    const packed = await readCapped(request.body, MAX_BODY);
    if (!packed) return answer(413);
    let unpacked;
    try {
      const s = new Blob([packed]).stream().pipeThrough(new DecompressionStream("gzip"));
      unpacked = await readCapped(s, MAX_UNPACKED);
    } catch {
      return answer(400);
    }
    if (!unpacked) return answer(413);
    let p;
    try {
      p = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(unpacked));
    } catch {
      return answer(400);
    }
    if (!exactKeys(p, ["schema", "batch", "corrections", "confusions"]) || p.schema !== SCHEMA) return answer(400);
    if (typeof p.batch !== "string" || !/^[0-9a-f]{32}$/.test(p.batch)) return answer(400);
    if (!validList(p.corrections, validCorrection, corrKey) || !validList(p.confusions, validConfusion, confKey)) return answer(400);
    if (p.corrections.length + p.confusions.length === 0) return answer(400);

    // A retry of a batch already stored: nothing more.
    if (await env.DB.prepare("SELECT 1 AS x FROM batches WHERE batch = ?1").bind(p.batch).first()) return answer(204);
    const day = new Date().toISOString().slice(0, 10);
    const cap = Number(env.DAILY_CAP || DEFAULT_DAILY_CAP);
    const today = await env.DB.prepare("SELECT uploads FROM daily WHERE day = ?1").bind(day).first();
    if (today && today.uploads >= cap) return answer(503, { "Retry-After": "86400" });

    const week = isoWeek(new Date());
    const oldWeek = isoWeek(new Date(Date.now() - KEEP_BATCH_DAYS * 86400000));
    const corrections = JSON.stringify(
      p.corrections.map((e) => ({ app: e.app, readers: e.readers.join(","), script: e.script, kind: e.kind, layout: e.layout, cols: e.cols, pages: e.pages, n: e.n })),
    );
    const confusions = JSON.stringify(
      p.confusions.map((e) => ({ app: e.app, readers: e.readers.join(","), script: e.script, kind: e.kind, read: e.read, fixed: e.fixed, n: e.n })),
    );
    const j = (k) => `json_extract(value, '$.${k}')`;
    const stmts = [
      // Fails the whole transaction if the same batch arrives twice at once.
      env.DB.prepare("INSERT INTO batches (batch, week) VALUES (?1, ?2)").bind(p.batch, week),
      env.DB.prepare("DELETE FROM batches WHERE week < ?1").bind(oldWeek),
      env.DB.prepare("INSERT INTO daily (day, uploads) VALUES (?1, 1) ON CONFLICT(day) DO UPDATE SET uploads = uploads + 1").bind(day),
      // `WHERE true`: SQLite needs it to read ON CONFLICT after INSERT … SELECT.
      env.DB.prepare(
        "INSERT INTO corrections (week, app, readers, script, kind, layout, cols, pages, n, uploads) " +
          `SELECT ?1, ${["app", "readers", "script", "kind", "layout", "cols", "pages", "n"].map(j).join(", ")}, 1 FROM json_each(?2) WHERE true ` +
          "ON CONFLICT(week, app, readers, script, kind, layout, cols, pages) DO UPDATE SET n = n + excluded.n, uploads = uploads + 1",
      ).bind(week, corrections),
      env.DB.prepare(
        "INSERT INTO confusions (week, app, readers, script, kind, read_char, fixed_char, n, uploads) " +
          `SELECT ?1, ${["app", "readers", "script", "kind", "read", "fixed", "n"].map(j).join(", ")}, 1 FROM json_each(?2) WHERE true ` +
          "ON CONFLICT(week, app, readers, script, kind, read_char, fixed_char) DO UPDATE SET n = n + excluded.n, uploads = uploads + 1",
      ).bind(week, confusions),
    ];
    try {
      // D1 runs a batch as one transaction: all of it is stored, or none.
      await env.DB.batch(stmts);
    } catch {
      if (await env.DB.prepare("SELECT 1 AS x FROM batches WHERE batch = ?1").bind(p.batch).first()) return answer(204);
      return answer(503, { "Retry-After": "86400" });
    }
    return answer(204);
  },
};
