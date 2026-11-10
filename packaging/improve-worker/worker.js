// DRAFT receiver for InstaConvert's opt-in "help improve" statistics (instaconvert/improve@1).
// Not deployed. The app ships with an empty endpoint (platform::improve::ENDPOINT), so nothing
// reaches this until the owner deploys it and a release sets the endpoint.
//
// - POST only, gzip JSON `{schema, records}`, at most 256 KiB on the wire, 4 MiB unpacked.
// - Strict validation that mirrors platform::improve::Record::valid: exact keys, enums,
//   single-character pairs from the allowed set. One bad record refuses the whole upload.
// - Only aggregate counts are stored (no row per upload, so records of one PC cannot be
//   linked), with the ISO week of receipt. No IP, header, user agent or time finer than a week.
// - Rate limit per IP in this isolate's memory only, keyed by a salted hash whose salt is
//   random, never stored and replaced daily. A daily global cap of uploads (D1 counter).
// - Nothing is logged (no console.* calls; observability is off in wrangler.toml).

const SCHEMA = "instaconvert/improve@1";
const MAX_BODY = 256 * 1024;
const MAX_UNPACKED = 4 * 1024 * 1024;
const MAX_RECORDS = 20000;
const MAX_PAIRS = 8;
const MAX_READERS = 4;
const PER_IP_PER_HOUR = 3;
const DEFAULT_DAILY_CAP = 5000;

const KEYS = ["schema", "app", "readers", "script", "kind", "pairs", "layout", "cols", "pages"];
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
  if ([...c].length !== 1) return false;
  const p = c.codePointAt(0);
  return (
    (p >= 0x30 && p <= 0x39) ||
    (p >= 0x660 && p <= 0x669) ||
    (p >= 0x6f0 && p <= 0x6f9) ||
    (p >= 0x621 && p <= 0x64a) ||
    (p >= 0x41 && p <= 0x5a) ||
    (p >= 0x61 && p <= 0x7a) ||
    ",./:-+()%٫٬،−".includes(c)
  );
}

function readerOk(id) {
  return typeof id === "string" && /^[a-z][a-z0-9-]{0,31}$/.test(id) && !/[0-9]{2}/.test(id);
}

function validRecord(r) {
  if (!r || typeof r !== "object" || Array.isArray(r)) return false;
  const keys = Object.keys(r);
  if (keys.length !== KEYS.length || !KEYS.every((k) => keys.includes(k))) return false;
  if (r.schema !== SCHEMA) return false;
  if (typeof r.app !== "string" || !/^[0-9]\.[0-9]{1,2}\.[0-9]{1,3}$/.test(r.app)) return false;
  for (const [k, ok] of Object.entries(ENUMS)) if (!ok.includes(r[k])) return false;
  if (!Array.isArray(r.readers) || r.readers.length > MAX_READERS || !r.readers.every(readerOk)) return false;
  for (let i = 1; i < r.readers.length; i++) if (!(r.readers[i - 1] < r.readers[i])) return false;
  if (!Array.isArray(r.pairs) || r.pairs.length > MAX_PAIRS) return false;
  for (const p of r.pairs) {
    if (!Array.isArray(p) || p.length !== 2) return false;
    const [a, b] = p;
    if (typeof a !== "string" || typeof b !== "string" || a === b || !pairChar(a) || !pairChar(b)) return false;
  }
  return true;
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
    let payload;
    try {
      payload = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(unpacked));
    } catch {
      return answer(400);
    }
    if (!payload || typeof payload !== "object" || Array.isArray(payload)) return answer(400);
    const pk = Object.keys(payload);
    if (pk.length !== 2 || payload.schema !== SCHEMA || !Array.isArray(payload.records)) return answer(400);
    if (payload.records.length === 0 || payload.records.length > MAX_RECORDS) return answer(400);
    if (!payload.records.every(validRecord)) return answer(400);

    // Daily global cap: counted before anything is stored.
    const cap = Number(env.DAILY_CAP || DEFAULT_DAILY_CAP);
    const day = new Date().toISOString().slice(0, 10);
    const row = await env.DB.prepare(
      "INSERT INTO daily (day, uploads) VALUES (?1, 1) ON CONFLICT(day) DO UPDATE SET uploads = uploads + 1 RETURNING uploads",
    )
      .bind(day)
      .first();
    if (!row || row.uploads > cap) return answer(503, { "Retry-After": "86400" });

    // Aggregate in memory: one count per combination, no per-upload row.
    const week = isoWeek(new Date());
    const corrections = new Map();
    const confusions = new Map();
    for (const r of payload.records) {
      const readers = r.readers.join(",");
      const ck = JSON.stringify([r.app, readers, r.script, r.kind, r.layout, r.cols, r.pages]);
      corrections.set(ck, (corrections.get(ck) || 0) + 1);
      for (const [a, b] of r.pairs) {
        const pk2 = JSON.stringify([r.app, readers, r.script, r.kind, a, b]);
        confusions.set(pk2, (confusions.get(pk2) || 0) + 1);
      }
    }
    const stmts = [];
    const upC = env.DB.prepare(
      "INSERT INTO corrections (week, app, readers, script, kind, layout, cols, pages, n) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) " +
        "ON CONFLICT(week, app, readers, script, kind, layout, cols, pages) DO UPDATE SET n = n + excluded.n",
    );
    for (const [k, n] of corrections) stmts.push(upC.bind(week, ...JSON.parse(k), n));
    const upP = env.DB.prepare(
      "INSERT INTO confusions (week, app, readers, script, kind, read_char, fixed_char, n) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) " +
        "ON CONFLICT(week, app, readers, script, kind, read_char, fixed_char) DO UPDATE SET n = n + excluded.n",
    );
    for (const [k, n] of confusions) stmts.push(upP.bind(week, ...JSON.parse(k), n));
    for (let i = 0; i < stmts.length; i += 100) await env.DB.batch(stmts.slice(i, i + 100));
    return answer(204);
  },
};
