// Run: node worker.test.js (Node 22). A mock D1; synthetic data only.
import w from "./worker.js";
import { gzipSync } from "node:zlib";
import assert from "node:assert/strict";
const batches = new Set(); let stored = []; let failNext = false;
const db = {
  prepare(sql) { return { bind(...a) { return { sql, a, first: async () => (sql.startsWith("SELECT 1") ? (batches.has(a[0]) ? { x: 1 } : null) : sql.startsWith("SELECT uploads") ? null : null) }; } }; },
  batch: async (s) => {
    if (failNext) { failNext = false; throw new Error("x"); }
    const ins = s[0]; if (batches.has(ins.a[0])) throw new Error("dup"); batches.add(ins.a[0]); stored.push(...s.slice(3));
  },
};
const corr = { app: "0.1", readers: ["text-layer"], script: "arabic-indic", kind: "amount", layout: "statement", cols: "4-6", pages: "1", n: 3 };
const conf = { app: "0.1", readers: ["text-layer"], script: "arabic-indic", kind: "amount", read: "٨", fixed: "٣", n: 2 };
const ok = (b = "a".repeat(32)) => ({ schema: "instaconvert/improve@1", batch: b, corrections: [corr], confusions: [conf] });
let ipn = 0;
const post = (obj, raw) => w.fetch(new Request("https://x.example/v1/improve", { method: "POST", headers: { "Content-Type": "application/json", "Content-Encoding": "gzip", "CF-Connecting-IP": `10.0.0.${ipn++}` }, body: raw ?? gzipSync(JSON.stringify(obj)) }), { DB: db });
assert.equal((await post(ok())).status, 204);
assert.equal(stored.length, 2);
assert.equal((await post(ok())).status, 204, "retry");
assert.equal(stored.length, 2, "a retried batch is stored once");
for (const bad of [
  { ...ok("b".repeat(32)), extra: 1 },
  { ...ok("c".repeat(32)), corrections: [{ ...corr, n: 21 }] },
  { ...ok("d".repeat(32)), corrections: [corr, corr] },
  { ...ok("e".repeat(32)), confusions: [{ ...conf, read: "84" }] },
  { ...ok("f".repeat(32)), corrections: [{ ...corr, amount: "8450" }] },
  { ...ok("f".repeat(32)), corrections: [{ ...corr, app: "0.1.0" }] },
  { ...ok("f".repeat(32)), confusions: Array.from({ length: 1025 }, () => conf) },
  { ...ok("x") },
]) assert.equal((await post(bad)).status, 400, JSON.stringify(bad).slice(0, 80));
assert.equal((await post(null, new Uint8Array(300 * 1024))).status, 413);
failNext = true;
assert.equal((await post(ok("1".repeat(32)))).status, 503, "a failed transaction stores nothing");
assert.equal(stored.length, 2);
// Rate limit: the same IP four times in an hour.
const same = (o) => w.fetch(new Request("https://x.example/v1/improve", { method: "POST", headers: { "Content-Type": "application/json", "Content-Encoding": "gzip", "CF-Connecting-IP": "9.9.9.9" }, body: gzipSync(JSON.stringify(o)) }), { DB: db });
const codes = [];
for (let i = 0; i < 4; i++) codes.push((await same(ok(String(i).repeat(32)))).status);
assert.deepEqual(codes, [204, 204, 204, 429]);
console.log("worker tests ok", stored.map((s) => s.a.join("|")).slice(0, 2));
