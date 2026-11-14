// Run: node worker.test.js (Node 22). D1 is stood in for by node:sqlite with schema.sql, so
// the real SQL (json_each upserts, views, the transaction) runs. Synthetic data only.
import w from "./worker.js";
import { gzipSync } from "node:zlib";
import { readFileSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";
import assert from "node:assert/strict";

// The part of the D1 API the worker uses; `batch` is one transaction, like D1's.
function d1() {
  const db = new DatabaseSync(":memory:");
  db.exec(readFileSync(new URL("./schema.sql", import.meta.url), "utf8"));
  const state = { failAfter: -1, statements: [] };
  return {
    db,
    state,
    prepare: (sql) => ({
      bind: (...a) => ({
        sql,
        run: () => db.prepare(sql).run(...a),
        first: async () => db.prepare(sql).get(...a) ?? null,
      }),
    }),
    batch: async (stmts) => {
      state.statements.push(stmts.length);
      db.exec("BEGIN");
      try {
        stmts.forEach((s, i) => {
          if (i === state.failAfter) throw new Error("injected");
          s.run();
        });
        db.exec("COMMIT");
      } catch (e) {
        db.exec("ROLLBACK");
        state.failAfter = -1;
        throw e;
      }
    },
  };
}

const DB = d1();
const all = (sql) => DB.db.prepare(sql).all();
const corr = { app: "0.1", readers: ["text-layer"], script: "arabic-indic", kind: "amount", layout: "statement", cols: "4-6", pages: "1", n: 3 };
const conf = { app: "0.1", readers: ["text-layer"], script: "arabic-indic", kind: "amount", read: "٨", fixed: "٣", n: 2 };
let seq = 0;
const id = () => (seq++).toString(16).padStart(32, "0");
const ok = (b = id()) => ({ schema: "instaconvert/improve@1", batch: b, corrections: [corr], confusions: [conf] });
let ipn = 0;
const post = (obj, raw, ip) =>
  w.fetch(
    new Request("https://x.example/v1/improve", {
      method: "POST",
      headers: { "Content-Type": "application/json", "Content-Encoding": "gzip", "CF-Connecting-IP": ip ?? `10.0.${ipn >> 8}.${ipn++ & 255}` },
      body: raw ?? gzipSync(JSON.stringify(obj)),
    }),
    { DB },
  );

// Stored once, and a retry of the same batch is not counted again.
const first = ok();
assert.equal((await post(first)).status, 204);
assert.equal((await post(first)).status, 204, "retry");
assert.deepEqual(all("SELECT n, uploads FROM corrections").map((r) => [r.n, r.uploads]), [[3, 1]]);
assert.deepEqual(all("SELECT read_char, fixed_char, n, uploads FROM confusions").map((r) => [r.read_char, r.fixed_char, r.n, r.uploads]), [["٨", "٣", 2, 1]]);
assert.match(all("SELECT week FROM batches")[0].week, /^\d{4}-W\d{2}$/, "batch ids are kept by ISO week");

// Refused whole.
for (const bad of [
  { ...ok(), extra: 1 },
  { ...ok(), corrections: [{ ...corr, n: 21 }] },
  { ...ok(), corrections: [corr, corr] },
  { ...ok(), confusions: [{ ...conf, read: "84" }] },
  { ...ok(), corrections: [{ ...corr, amount: "8450" }] },
  { ...ok(), corrections: [{ ...corr, app: "0.1.0" }] },
  { ...ok(), confusions: Array.from({ length: 1025 }, () => conf) },
  { ...ok("x") },
])
  assert.equal((await post(bad)).status, 400, JSON.stringify(bad).slice(0, 80));
assert.equal((await post(null, new Uint8Array(300 * 1024))).status, 413);

// Atomic: a failure in the middle stores nothing, not even the batch id.
DB.state.failAfter = 4;
const failed = ok();
assert.equal((await post(failed)).status, 503);
assert.deepEqual(all("SELECT n, uploads FROM corrections").map((r) => [r.n, r.uploads]), [[3, 1]]);
assert.equal(all(`SELECT 1 FROM batches WHERE batch = '${failed.batch}'`).length, 0);
assert.equal((await post(failed)).status, 204, "the resend then goes through");

// k-threshold on contributors: n alone never shows a key, five uploads do.
assert.equal(all("SELECT * FROM corrections_public").length, 0, "2 uploads");
const rare = { ...corr, kind: "date", n: 20 };
assert.equal((await post({ ...ok(), corrections: [rare], confusions: [] })).status, 204);
for (let i = 0; i < 3; i++) assert.equal((await post(ok())).status, 204);
const pub = all("SELECT kind, n, uploads FROM corrections_public").map((r) => [r.kind, r.n, r.uploads]);
assert.deepEqual(pub, [["amount", 15, 5]], "five uploads shown; one upload with n = 20 hidden");

// The largest aggregate the PC sends: 1024 keys per map, still five statements.
const scripts = ["arabic-indic", "western", "latin", "arabic"];
const kinds = ["amount", "date", "serial", "text-token"];
const layouts = ["statement", "ledger", "invoice", "table", "other"];
const cols = ["0", "1-3", "4-6", "7-9", "10+"];
const pages = ["1", "2-5", "6-20", "21+"];
const bigC = [];
for (const s of scripts) for (const k of kinds) for (const l of layouts) for (const c of cols) for (const p of pages) bigC.push({ app: "0.1", readers: ["text-layer"], script: s, kind: k, layout: l, cols: c, pages: p, n: 20 });
const chars = [..."0123456789٠١٢٣٤٥٦٧٨٩abcdefghijklmnopqrstuvwxyz"];
const bigP = [];
for (const a of chars) for (const b of chars) if (a !== b && bigP.length < 1024) bigP.push({ app: "0.1", readers: [], script: "western", kind: "amount", read: a, fixed: b, n: 20 });
const big = { schema: "instaconvert/improve@1", batch: id(), corrections: bigC.slice(0, 1024), confusions: bigP };
const z = gzipSync(JSON.stringify(big));
assert.ok(z.length <= 256 * 1024, `${z.length} bytes`);
DB.state.statements = [];
assert.equal((await post(null, z)).status, 204);
assert.deepEqual(DB.state.statements, [5], "one statement per map, whatever the size");
assert.equal(all("SELECT count(*) AS c FROM corrections")[0].c, 1024, "the two keys from before are merged in");
assert.deepEqual(all("SELECT n, uploads FROM corrections WHERE kind = 'amount' AND script = 'arabic-indic' AND layout = 'statement' AND cols = '4-6' AND pages = '1'").map((r) => [r.n, r.uploads]), [[35, 6]]);
assert.equal(all("SELECT count(*) AS c FROM confusions")[0].c, 1024 + 1);

// Rate limit: the same IP four times in an hour.
const codes = [];
for (let i = 0; i < 4; i++) codes.push((await post(ok(), undefined, "9.9.9.9")).status);
assert.deepEqual(codes, [204, 204, 204, 429]);
console.log("worker tests ok");
