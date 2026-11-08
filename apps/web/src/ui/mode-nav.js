// Workspace mode switch for the top bar: Features, Toolpaths, Simulate. Renders an HTML string from
// the owner's view model and reports clicks as intents; it keeps no state of its own. Controls use
// data-cw-* attributes only, so main.js's own delegated handlers never see them.

const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
const MODES = ["features", "toolpaths", "simulate"];
const TONES = ["ok", "warning", "error", "stale", "off"];

// vm = { mode, modes: [{ id, label, available, reason?, badge?: { tone, text } }] }
export function renderModeNav(vm) {
  const modes = Array.isArray(vm?.modes) ? vm.modes : [];
  const tabs = modes.map((m) => {
    const id = String(m?.id ?? "");
    const label = String(m?.label || id);
    const on = id === vm?.mode;
    const usable = m?.available === true;
    const reason = usable ? "" : String(m?.reason || "Not available");
    const badge = m?.badge && m.badge.text != null && String(m.badge.text) !== ""
      ? { tone: TONES.includes(m.badge.tone) ? m.badge.tone : "off", text: String(m.badge.text) } : null;
    const title = [label, badge?.text, usable ? "" : `unavailable: ${reason}`].filter(Boolean).join(" · ");
    // Unavailable modes stay focusable (aria-disabled, not disabled) so the reason tooltip shows;
    // bindModeNav refuses them all the same.
    return `<button type="button" class="cw-nav-tab${on ? " cw-nav-on" : ""}${usable ? "" : " cw-nav-off"}" data-cw-nav-mode="${esc(id)}" data-cw-available="${usable}" data-fk="cw-nav:${esc(id)}" aria-pressed="${on}"${usable ? "" : ` aria-disabled="true"`} title="${esc(title)}">
      <span class="cw-nav-label">${esc(label)}</span>${badge ? `<span class="cw-nav-badge cw-nav-badge-${badge.tone}">${esc(badge.text)}</span>` : ""}${usable ? "" : `<span class="cw-nav-sr"> (unavailable: ${esc(reason)})</span>`}</button>`;
  });
  return `<div class="cw-nav" role="group" aria-label="Workspace mode">${tabs.join("")}</div>`;
}

// Emits { type: "mode", mode } for an available mode other than the current one. Returns unbind.
export function bindModeNav(host, onIntent) {
  const click = (e) => {
    const el = typeof e.target?.closest === "function" ? e.target.closest("[data-cw-nav-mode]") : null;
    if (!el || !host.contains(el)) return;
    if (el.disabled || el.getAttribute("aria-disabled") === "true" || el.getAttribute("data-cw-available") !== "true") return;
    if (el.getAttribute("aria-pressed") === "true") return;
    const mode = el.getAttribute("data-cw-nav-mode");
    if (MODES.includes(mode)) onIntent({ type: "mode", mode });
  };
  host.addEventListener("click", click);
  return () => host.removeEventListener("click", click);
}
