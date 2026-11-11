// Online reading: Settings card, and the steps after a document was read on the PC.
// Home arms it for the next document; on "doc" this feature asks which service, shows what goes
// where, and only then sends. Nothing here holds a key after the field is cleared: the server
// only ever answers whether one is saved. Errors come from the server as codes; their ar and en
// texts come from /reasons (online_*). Cross-feature: emits "doc"; home calls armOnline();
// settings calls onlineCard().
import { api } from "../../core/api.js";
import { state, emit, on } from "../../core/state.js";
import { registerStrings, t, n, reason } from "../../core/i18n.js";
import { h, toast, modal } from "../../core/dom.js";
import strings from "./strings.js";

registerStrings("online", strings);

const TOKEN = document.querySelector('meta[name="ic-token"]')?.content ?? "";
let armed = false, ctx = null;

// v1 ships local-only (owner, 2026-11-10): this one switch hides every online control in the UI.
// The code, strings, server routes and engines stay dormant; set it to true to bring them back.
export const ONLINE_UI = false;

export function armOnline(v) { armed = ONLINE_UI && !!v; }
export function onlineArmed() { return ONLINE_UI && armed && !!state.settings?.online_enabled; }

function errText(e) {
  const code = e.code || e.message;
  return String(code).startsWith("online_") ? reason(code) : t("err_generic", { e: e.message });
}

const INFO = {
  azure: { title: "onl_azure_t", label: "onl_azure_label", desc: "onl_azure_d" },
  gemini: { title: "onl_gemini_t", label: "onl_gemini_label", desc: "onl_gemini_d" },
  chat: { title: "onl_chat_t", label: "onl_chat_label", desc: "onl_chat_d" },
};

const tag = (id, privacy) => h("span", { class: `onl-tag ${privacy}` }, t(INFO[id].label));

// ---- Settings

function keyForm(p, status, refresh) {
  const key = h("input", { type: "password", autocomplete: "off", spellcheck: "false", dir: "ltr", "aria-label": t("onl_key"), placeholder: p.has_key ? t("onl_replace") : "" });
  const endpoint = p.id === "azure" ? h("input", { type: "url", autocomplete: "off", spellcheck: "false", dir: "ltr", value: status.azure_endpoint || "", placeholder: "https://<resource>.cognitiveservices.azure.com" }) : null;
  const model = p.id === "gemini" ? h("input", { type: "text", autocomplete: "off", spellcheck: "false", dir: "ltr", value: status.gemini_model || "" }) : null;
  const save = async () => {
    const typed = key.value;
    key.value = "";
    try {
      // The address and the model can change with no new key. The server keeps only valid ones.
      const patch = {};
      if (endpoint && !typed) patch.azure_endpoint = endpoint.value;
      if (model) patch.gemini_model = model.value;
      if (Object.keys(patch).length) {
        state.settings = await api.put("/settings", { ...state.settings, ...patch });
        if (endpoint && !typed && endpoint.value.trim() && !state.settings.azure_endpoint) throw Object.assign(new Error("online_bad_endpoint"), { code: "online_bad_endpoint" });
      }
      if (typed) {
        const body = { key: typed };
        if (endpoint) body.endpoint = endpoint.value;
        await api.put(`/online/key/${p.id}`, body);
        state.settings = await api.get("/settings");
      }
      emit("settings", state.settings);
      toast(t("onl_saved"));
      refresh();
    } catch (e) { toast(errText(e), true); }
  };
  const del = async () => {
    try { await api.del(`/online/key/${p.id}`); toast(t("onl_deleted")); refresh(); } catch (e) { toast(errText(e), true); }
  };
  return h("div", { class: "onl-form" },
    h("div", { class: "hd" }, t(INFO[p.id].title), tag(p.id, p.privacy)),
    h("p", {}, t(INFO[p.id].desc)),
    endpoint ? h("label", {}, t("onl_endpoint"), endpoint) : null,
    model ? h("label", {}, t("onl_model"), model) : null,
    h("label", {}, t("onl_key"), key),
    h("div", { class: "acts" },
      h("button", { class: "btn primary sm", onclick: save }, t("onl_save")),
      p.has_key ? h("button", { class: "btn subtle sm", onclick: del }, t("onl_delete_key")) : null,
      h("small", {}, p.has_key ? t("onl_key_saved") : t("onl_key_none"))));
}

/** The Settings card. `row` and `sw` are the settings feature's own helpers. */
export async function onlineCard({ row, sw, refresh }) {
  if (!ONLINE_UI) return null;
  const card = h("section", { class: "se-card" }, row(t("onl_setting"), t("onl_setting_d"), sw()));
  if (!state.settings.online_enabled) return card;
  const status = await api.get("/online/status").catch(() => null);
  if (!status) return card;
  for (const p of status.providers) {
    if (p.needs_key) card.append(keyForm(p, status, refresh));
    else card.append(h("div", { class: "onl-form" }, h("div", { class: "hd" }, t(INFO[p.id].title), tag(p.id, p.privacy)), h("p", {}, t(INFO[p.id].desc))));
  }
  return card;
}

// ---- After a local read

function pickProvider(status, held) {
  return modal((box, close) => box.append(
    h("h2", {}, t("onl_pick_t")),
    h("p", {}, t(held ? "onl_pick_unread" : "onl_pick_d")),
    h("div", { class: "onl-list" }, ...status.providers.map((p) => h("button", { class: "onl-pick", disabled: !p.ready, onclick: () => close(p) },
      h("b", {}, t(INFO[p.id].title), tag(p.id, p.privacy)),
      h("small", {}, t(INFO[p.id].desc)),
      p.ready ? null : h("small", {}, h("b", {}, t("onl_needs_key")))))),
    h("div", { class: "acts" }, h("button", { class: "btn", autofocus: true, onclick: () => close(null) }, t("common_cancel")))));
}

/** What goes where. The safe choice has the focus. Resolves to the body for /send, or null. */
function confirmSend(plan) {
  const isPublic = plan.privacy === "public";
  const ack = isPublic ? h("input", { type: "checkbox", id: "onl-ack" }) : null;
  const mb = (plan.bytes / (1024 * 1024)).toFixed(1);
  return modal((box, close) => {
    const send = h("button", { class: "btn primary", disabled: isPublic, onclick: () => close({ plan: plan.plan, confirm: true, ack_not_private: isPublic && ack.checked }) }, t("onl_send"));
    if (ack) ack.addEventListener("change", () => { send.disabled = !ack.checked; });
    box.append(
      h("h2", {}, t("onl_confirm_t")),
      h("dl", { class: "onl-facts" },
        h("dt", {}, t("onl_what")), h("dd", {}, t("onl_what_v", { n: n(plan.pages), mb: n(mb) })),
        h("dt", {}, t("onl_where")), h("dd", {}, plan.label, " · ", h("bdi", { dir: "ltr" }, plan.host)),
        h("dt", {}, t("onl_how")), h("dd", {}, t("onl_how_v"))),
      h("div", { class: `onl-warn ${plan.privacy}` }, h("b", {}, t(INFO[plan.provider].label)), t(INFO[plan.provider].desc)),
      ack ? h("label", { class: "onl-ack", for: "onl-ack" }, ack, h("span", {}, t("onl_ack"))) : null,
      h("div", { class: "acts" }, h("button", { class: "btn", autofocus: true, onclick: () => close(null) }, t("onl_stay")), send));
  });
}

async function reloadDoc(id) {
  const d = await api.get(`/docs/${id}`).catch(() => null);
  if (d) emit("doc", d, id);
}

/** POST /send and follow its NDJSON lines. */
async function sendStream(id, body, onEvent) {
  const r = await fetch(`/api/app/docs/${id}/online/send`, { method: "POST", body: JSON.stringify(body), headers: { "X-IC-Token": TOKEN, "Content-Type": "application/json" } });
  const type = r.headers.get("content-type") || "";
  if (!type.includes("application/x-ndjson") || !r.body) {
    const data = type.includes("application/json") ? await r.json() : {};
    throw Object.assign(new Error(data.error || `HTTP ${r.status}`), { code: data.error });
  }
  const reader = r.body.pipeThrough(new TextDecoderStream()).getReader();
  let buf = "", last = null;
  for (;;) {
    const { value, done } = await reader.read();
    if (value) buf += value;
    let i;
    while ((i = buf.indexOf("\n")) >= 0) {
      const line = buf.slice(0, i).trim();
      buf = buf.slice(i + 1);
      if (!line) continue;
      const ev = JSON.parse(line);
      onEvent(ev);
      last = ev;
    }
    if (done) break;
  }
  if (!last || last.ev === "error") throw Object.assign(new Error(last?.error || "internal"), { code: last?.error });
  return last;
}

async function runSend(id, provider) {
  const plan = await api.post(`/docs/${id}/online/plan`, { provider });
  const body = await confirmSend(plan);
  if (!body) return;
  let job = null, closeProgress = () => {};
  const line = h("p", {}, t("onl_sending"));
  modal((box, close) => {
    closeProgress = close;
    box.append(h("h2", {}, t("onl_sending")), line, h("div", { class: "acts" }, h("button", { class: "btn", onclick: () => { if (job) api.post(`/jobs/${job}/cancel`).catch(() => {}); } }, t("common_cancel"))));
  });
  try {
    const done = await sendStream(id, body, (ev) => {
      if (ev.ev === "start") { job = ev.job; line.textContent = t("onl_page_i", { i: n(1), n: n(ev.pages) }); plan.pages = ev.pages; }
      if (ev.ev === "page") line.textContent = t("onl_page_i", { i: n(Math.min(ev.i + 2, plan.pages)), n: n(plan.pages) });
    });
    closeProgress();
    emit("doc", done.doc, id);
    toast(done.provider_kept ? t("onl_kept") : t("onl_done"));
  } catch (e) {
    closeProgress();
    // Images may have left before the failure: the document's marks must show that.
    await reloadDoc(id);
    toast(errText(e), true);
  }
}

async function copyImage(id, page) {
  try {
    const blob = await fetch(`/api/app/docs/${id}/page/${page}`, { headers: { "X-IC-Token": TOKEN } }).then((r) => r.blob());
    await navigator.clipboard.write([new ClipboardItem({ "image/png": blob })]);
    toast(t("onl_copied"));
  } catch { toast(t("onl_copy_failed"), true); }
}

async function saveImage(id, page) {
  try {
    const url = await api.imageUrl(`/docs/${id}/page/${page}`);
    const a = h("a", { href: url, download: `page-${page + 1}.png` });
    a.click();
    setTimeout(() => URL.revokeObjectURL(url), 60_000);
  } catch (e) { toast(errText(e), true); }
}

async function runChat(id) {
  const go = await modal((box, close) => box.append(
    h("h2", {}, t("onl_chat_t2")),
    h("div", { class: "onl-warn depends" }, h("b", {}, t("onl_chat_label")), t("onl_chat_d")),
    h("p", {}, t("onl_chat_ask")),
    h("div", { class: "acts" }, h("button", { class: "btn", autofocus: true, onclick: () => close(false) }, t("common_cancel")), h("button", { class: "btn primary", onclick: () => close(true) }, t("onl_chat_go")))));
  if (!go) return;
  const start = await api.post(`/docs/${id}/online/handoff/start`, { confirm: true });
  emit("doc", start.doc, id);
  for (let page = 0; page < start.pages; page++) {
    const more = await modal((box, close) => {
      const answer = h("textarea", { dir: "ltr", spellcheck: "false", "aria-label": t("onl_paste") });
      const last = page + 1 >= start.pages;
      const use = async () => {
        try {
          const r = await api.post(`/docs/${id}/online/handoff/${page}`, { answer: answer.value });
          emit("doc", r.doc, id);
          close(true);
        } catch (e) { toast(errText(e), true); }
      };
      box.append(
        h("h2", {}, t("onl_chat_t2")),
        h("p", {}, t("onl_page_i", { i: n(page + 1), n: n(start.pages) })),
        h("div", { class: "onl-steps" },
          h("div", {}, t("onl_step1")),
          h("div", { class: "row" },
            h("button", { class: "btn", onclick: () => navigator.clipboard.writeText(start.prompt).then(() => toast(t("onl_copied")), () => toast(t("onl_copy_failed"), true)) }, t("onl_copy_prompt")),
            h("button", { class: "btn", onclick: () => copyImage(id, page) }, t("onl_copy_image")),
            h("button", { class: "btn", onclick: () => saveImage(id, page) }, t("onl_save_image"))),
          h("div", {}, t("onl_step2")),
          answer),
        h("div", { class: "acts" }, h("button", { class: "btn", onclick: () => close(false) }, t("common_close")), h("button", { class: "btn primary", onclick: use }, last ? t("onl_finish") : t("onl_next"))));
    });
    if (!more) return;
  }
  toast(t("onl_done"));
}

async function afterLocalRead(id) {
  try {
    const status = await api.get("/online/status");
    const { held } = await api.get(`/docs/${id}/online/state`);
    if (!status.enabled) return;
    const p = await pickProvider(status, held);
    if (p) {
      if (p.needs_key) await runSend(id, p.id);
      else await runChat(id);
    }
  } catch (e) {
    toast(errText(e), true);
  }
  // Nothing has read it: there is nothing to review or export, so do not leave it open as if there were.
  const after = await api.get(`/docs/${id}/online/state`).catch(() => null);
  if (after?.held) {
    toast(t("onl_unread"), true);
    ctx?.show("home");
  }
}

export default {
  name: "online",
  init(c) {
    ctx = c;
    if (!ONLINE_UI) return;
    on("doc", (_d, id) => {
      if (!armed) return;
      armed = false; // One document, one choice.
      if (state.settings?.online_enabled) afterLocalRead(id);
    });
  },
};
