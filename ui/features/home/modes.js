// The status pill and the nav privacy box follow the ACTIVE mode / the document's privacy
// class (doc@1 `privacy`: local | private | public | depends). Never a static claim.
// Used by home, processing and review. Strings live in home/strings.js (pill_*, privacy_*).
import { state } from "../../core/state.js";
import { t } from "../../core/i18n.js";
import { h } from "../../core/dom.js";
import { icon } from "../../core/icons.js";

const PILL = { local: "local", private: "online-private", public: "online-public", depends: "online-private" };

/** Privacy class of a mode before any document exists (online modes are not offered yet). */
export function modePrivacy(mode) {
  return mode === "online" ? "depends" : "local";
}

/** The status pill: where the pages go, and the mode. */
export function modePill(mode = state.mode, privacy = modePrivacy(mode), provider = null) {
  const p = PILL[privacy] ? privacy : "local";
  const main = p === "local" ? t("pill_local", { mode: t(`mode_${mode}`) }) : t(`pill_${p}`, { provider: provider || t("pill_provider") });
  return h("span", { class: `pill ${PILL[p]}`, title: t(`privacy_${p}_d`), html: `<span class="dot"></span>${icon(p === "local" ? "lock_closed" : "cloud", 12)}` },
    " ", main, p === "local" ? h("small", {}, ` · ${t("pill_offline")}`) : null);
}

/** Update the nav privacy box (built by main.js) to the active privacy class. */
export function syncNavPrivacy(privacy = modePrivacy(state.mode)) {
  const box = document.getElementById("privacy");
  if (!box) return;
  const p = PILL[privacy] ? privacy : "local";
  box.classList.toggle("public", p === "public");
  box.classList.toggle("private", p === "private" || p === "depends");
  const span = box.querySelector("span");
  if (!span) return;
  span.textContent = "";
  span.append(h("b", {}, p === "local" ? t("privacy_local_t") : t(`privacy_${p}_t`)), p === "local" ? t("privacy_local_d") : t(`privacy_${p}_d`));
}
