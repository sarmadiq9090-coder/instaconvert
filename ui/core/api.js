// Calls to the local server. Every /api request carries the per-launch token.
const TOKEN = document.querySelector('meta[name="ic-token"]')?.content ?? "";

async function call(method, path, body, headers = {}) {
  const h = { "X-IC-Token": TOKEN, ...headers };
  let b = body;
  if (body !== undefined && !(body instanceof Blob) && !(body instanceof ArrayBuffer)) {
    h["Content-Type"] = "application/json";
    b = JSON.stringify(body);
  }
  const r = await fetch(`/api/app${path}`, { method, headers: h, body: b });
  const type = r.headers.get("content-type") || "";
  const data = type.includes("application/json") ? await r.json() : await r.blob();
  if (!r.ok) {
    const e = new Error((data && data.error) || `HTTP ${r.status}`);
    e.code = data && data.error;
    throw e;
  }
  return data;
}

export const api = {
  get: (p) => call("GET", p),
  post: (p, body) => call("POST", p, body ?? {}),
  put: (p, body) => call("PUT", p, body),
  del: (p) => call("DELETE", p),
  upload: (p, blob, headers) => call("POST", p, blob, headers),
  /** An image as a blob: URL (CSP-safe; the token never goes in a URL). */
  async imageUrl(p) {
    const b = await call("GET", p);
    return URL.createObjectURL(b);
  },
};
