// The status pill and the nav privacy box follow the ACTIVE mode / the document's privacy
// class (doc@1 `privacy`: local | private | public | depends). Never a static claim.
// Used by home, processing and review. Strings live in home/strings.js (pill_*, privacy_*).
// The nav privacy box belongs to the shell: we only emit("privacy", cls, provider).
import { state, emit } from "../../core/state.js";
import { t } from "../../core/i18n.js";
import { h } from "../../core/dom.js";
import { icon } from "../../core/icons.js";

const PILL = { local: "local", private: "online-private", public: "online-public", depends: "online-private" };

/** Names for a document's provider id. */
function providerName(p) {
  return { azure: "Azure", gemini: "Gemini", chat: "Chat" }[p] || p;
}

/** Privacy class of a mode before any document exists. */
export function modePrivacy(mode) {
  return mode === "online" ? "depends" : "local";
}

/** The status pill: where the pages go, and the mode. */
export function modePill(mode = state.mode, privacy = modePrivacy(mode), providerId = null) {
  const p = PILL[privacy] ? privacy : "local";
  const provider = providerName(providerId);
  const main = p === "local" ? t("pill_local", { mode: t(`mode_${mode}`) }) : t(`pill_${p}`, { provider: provider || t("pill_provider") });
  return h("span", { class: `pill ${PILL[p]}`, title: t(`privacy_${p}_d`, { provider: provider || t("pill_provider") }), html: `<span class="dot"></span>${icon(p === "local" ? "lock_closed" : "cloud", 12)}` },
    " ", main, p === "local" ? h("small", {}, ` · ${t("pill_offline")}`) : null);
}

/** Tell the shell the active privacy class; main.js updates the nav privacy box
 *  (texts privacy_<cls>_t/_d: local in core/strings.js, the others in home/strings.js). */
export function syncNavPrivacy(privacy = modePrivacy(state.mode), provider = null) {
  emit("privacy", PILL[privacy] ? privacy : "local", providerName(provider));
}
