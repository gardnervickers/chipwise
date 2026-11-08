// Layers popover for the viewport: show / ghost / hide per layer, opacity, fixture selection and the
// section plane. Renders an HTML string from the owner's view model and reports changes as intents;
// it keeps no state of its own. Everything here is display only: no control switches a check on or
// off, and "checked" on a row only says the layer takes part in checks, never that a check passed.
// Controls use data-cw-* attributes only, so main.js's own delegated handlers never see them.

const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
const list = (a) => (Array.isArray(a) ? a : []);
const finite = (v) => typeof v === "number" && Number.isFinite(v);
const clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v));

const GROUPS = [["part", "Part"], ["stock", "Stock"], ["fixtures", "Fixtures"], ["paths", "Paths and tool"], ["overlays", "Overlays"]];
const GROUP_IDS = GROUPS.map(([g]) => g);
const STATES = [["shown", "Show", "Shown solid"], ["ghost", "Ghost", "Shown see-through"], ["hidden", "Hide", "Hidden in view"]];
const STATE_IDS = STATES.map(([s]) => s);
const STATUS = ["current", "stale", "illustrative", "not_configured", "unavailable"];
const AXES = ["x", "y", "z"];
// Opacity never reaches 0: a fully transparent layer would be hidden without the "still checked" chip.
const OPACITY_MIN = 0.1, OPACITY_MAX = 1, OPACITY_STEP = 0.05;

const HIDDEN_HELP = "Display only. Hiding a layer never takes it out of checking: it is still included whenever checks run. This does not say a check has run or that any result is current.";
const CHECKED_HELP = "Takes part in checks when they run. Display does not change this, and it is not a result.";

// vm = { open, layers: [...], section: { available, enabled, axis, offset, min, max, flip }, hiddenButChecked: [label] }
export function renderLayersPanel(vm) {
  const open = vm?.open === true;
  const layers = list(vm?.layers);
  const hidden = list(vm?.hiddenButChecked).map((l) => String(l ?? "")).filter(Boolean);
  const hiddenCount = layers.filter((l) => l?.state === "hidden").length;
  const chip = hidden.length ? `<span class="cw-layers-chip" title="${esc(HIDDEN_HELP)}">Hidden in view · still checked: ${esc(hidden.join(", "))}<span class="cw-layers-sr">. ${esc(HIDDEN_HELP)}</span></span>` : "";
  const toggle = `<button type="button" class="cw-layers-toggle${open ? " cw-layers-toggle-open" : ""}" data-cw-layers="toggle" data-fk="cw-layers:toggle" aria-expanded="${open}" title="${open ? "Close" : "Open"} the layers panel (view only)">
    <span>Layers</span>${hiddenCount ? `<span class="cw-layers-count">${hiddenCount} hidden</span>` : ""}<span class="cw-layers-caret" aria-hidden="true">▾</span></button>`;
  if (!open) return `<div class="cw-layers"><div class="cw-layers-bar">${chip}${toggle}</div></div>`;

  const groups = [...GROUPS, ["", "Other"]].map(([g, title]) => {
    const rows = layers.filter((l) => (g ? l?.group === g : !GROUP_IDS.includes(l?.group)));
    return rows.length ? `<div class="cw-layers-group"><div class="cw-layers-group-head">${esc(title)}</div>${rows.map(renderRow).join("")}</div>` : "";
  }).join("");

  return `<div class="cw-layers"><div class="cw-layers-bar">${chip}${toggle}</div>
    <div class="cw-layers-pop" role="group" aria-label="Layers">
      <div class="cw-layers-head"><b class="cw-layers-title">Layers</b><span class="cw-layers-note">View only · saved in this browser, not in the project · never turns a check on or off</span>
        <button type="button" class="cw-layers-close" data-cw-layers="close" data-fk="cw-layers:close" title="Close the layers panel" aria-label="Close the layers panel">×</button></div>
      ${hidden.length ? `<p class="cw-layers-help">${esc(HIDDEN_HELP)}</p>` : ""}
      <div class="cw-layers-body">
        ${groups || `<p class="cw-layers-empty">No layers in this view.</p>`}
        ${renderSection(vm?.section)}
      </div>
    </div></div>`;
}

function renderRow(l) {
  const id = String(l?.id ?? "");
  const label = String(l?.label || id);
  const usable = l?.available === true;
  const state = STATE_IDS.includes(l?.state) ? l.state : "";
  const allowed = STATE_IDS.filter((s) => list(l?.allowed).includes(s));
  const isFixture = l?.group === "fixtures";
  const selected = isFixture && l?.selected === true;
  const status = STATUS.includes(l?.status) ? l.status : "";
  const reason = l?.reason ? String(l.reason) : "";
  const k = (part) => `cw-layers:${esc(id)}:${part}`;

  const name = isFixture
    ? `<button type="button" class="cw-layers-pick" data-cw-layer-select data-fk="${k("select")}" aria-pressed="${selected}"${usable ? "" : " disabled"} title="${esc(selected ? `${label} is selected` : `Select ${label}`)}">${esc(label)}</button>`
    : `<span class="cw-layers-label">${esc(label)}</span>`;
  const tags = [
    selected ? `<span class="cw-layers-tag cw-layers-tag-sel">selected</span>` : "",
    status ? `<span class="cw-layers-tag cw-layers-tag-${status}">${status}</span>` : "",
    !status && !usable ? `<span class="cw-layers-tag cw-layers-tag-unavailable">unavailable</span>` : "",
    l?.checked === true ? `<span class="cw-layers-tag cw-layers-tag-checked" title="${esc(CHECKED_HELP)}">in checks</span>` : "",
  ].join("");
  // Every allowed state, plus the current one so it always reads as pressed.
  const shown = STATES.filter(([s]) => allowed.includes(s) || s === state);
  const seg = `<div class="seg cw-layers-seg" role="group" aria-label="${esc(label)} display">${shown.map(([s, text, title]) => {
    const on = s === state;
    const ok = usable && allowed.includes(s);
    return `<button type="button" class="mini cw-layers-state${on ? " on" : ""}" data-cw-layer-state="${s}" data-fk="${k(s)}" aria-pressed="${on}"${ok ? "" : " disabled"} title="${esc(ok ? title : usable ? `${title}: not offered for this layer` : `${title}: layer unavailable`)}">${text}</button>`;
  }).join("")}</div>`;
  const opacity = finite(l?.opacity) ? clamp(l.opacity, OPACITY_MIN, OPACITY_MAX) : null;
  const slider = opacity == null ? "" : `<label class="cw-layers-slider"><span class="cw-layers-slider-label">Opacity</span>
    <input type="range" class="cw-layers-range" min="${OPACITY_MIN}" max="${OPACITY_MAX}" step="${OPACITY_STEP}" value="${opacity}" data-cw-layer-opacity data-fk="${k("opacity")}"${usable && state !== "hidden" ? "" : " disabled"} aria-label="${esc(label)} opacity">
    <output class="cw-layers-out">${Math.round(opacity * 100)}%</output></label>`;

  return `<div class="cw-layers-row${usable ? "" : " cw-layers-row-off"}${selected ? " cw-layers-row-sel" : ""}" data-cw-layer-row="${esc(id)}" data-cw-available="${usable}" data-cw-allowed="${allowed.join(" ")}" data-cw-state="${state}">
    <span class="cw-layers-swatch cw-layers-swatch-${GROUP_IDS.includes(l?.group) ? l.group : "other"} cw-layers-swatch-${usable ? state || "hidden" : "off"}" aria-hidden="true"></span>
    <div class="cw-layers-name">${name}<span class="cw-layers-tags">${tags}</span>${reason ? `<span class="cw-layers-reason">${esc(reason)}</span>` : ""}</div>
    ${seg}${slider}
  </div>`;
}

function stepFor(span) {
  const raw = span / 200, p = 10 ** Math.floor(Math.log10(raw)), m = raw / p;
  return (m < 1.5 ? 1 : m < 3.5 ? 2 : m < 7.5 ? 5 : 10) * p;
}

function renderSection(sec) {
  if (!sec) return "";
  const usable = sec.available === true;
  const enabled = usable && sec.enabled === true;
  const ranged = finite(sec.min) && finite(sec.max) && sec.min < sec.max;
  const step = ranged ? stepFor(sec.max - sec.min) : 1;
  const digits = Math.max(0, -Math.floor(Math.log10(step)));
  const offset = ranged ? clamp(finite(sec.offset) ? sec.offset : sec.min, sec.min, sec.max) : null;
  const live = enabled ? "" : " disabled";
  const toggle = (key, on, text, title) => `<button type="button" class="mini cw-layers-state cw-layers-solo${on ? " on" : ""}" data-cw-section="${key}" data-fk="cw-layers:section:${key}" aria-pressed="${on}"${key === "enabled" ? (usable ? "" : " disabled") : live} title="${esc(title)}">${text}</button>`;
  return `<div class="cw-layers-group cw-layers-sec" data-cw-section-root data-cw-available="${usable}" data-cw-enabled="${enabled}">
    <div class="cw-layers-group-head">Section plane ${usable ? "" : `<span class="cw-layers-tag cw-layers-tag-unavailable">unavailable</span>`}</div>
    <div class="cw-layers-sec-row">
      ${toggle("enabled", enabled, enabled ? "On" : "Off", usable ? (enabled ? "Turn the section plane off" : "Cut the view with a section plane") : "Section plane unavailable")}
      <div class="seg cw-layers-seg" role="group" aria-label="Section axis">${AXES.map((a) => `<button type="button" class="mini cw-layers-state${sec.axis === a ? " on" : ""}" data-cw-section="axis" data-cw-value="${a}" data-fk="cw-layers:section:axis:${a}" aria-pressed="${sec.axis === a}"${live} title="Section normal to ${a.toUpperCase()}">${a.toUpperCase()}</button>`).join("")}</div>
      ${toggle("flip", sec.flip === true, "Flip", "Show the other side of the plane")}
    </div>
    ${ranged ? `<label class="cw-layers-slider"><span class="cw-layers-slider-label">Offset</span>
      <input type="range" class="cw-layers-range" min="${sec.min}" max="${sec.max}" step="${step}" value="${offset}" data-cw-section="offset" data-fk="cw-layers:section:offset"${live} aria-label="Section offset">
      <output class="cw-layers-out">${offset.toFixed(digits)} mm</output></label>`
      : `<p class="cw-layers-reason">No offset range in the view model.</p>`}
  </div>`;
}

// Emits layer, opacity, section, selectFixture and toggleOpen intents. Disabled, unavailable or not
// allowed controls emit nothing, even for synthetic events. Returns unbind.
export function bindLayersPanel(host, onIntent) {
  const find = (e, sel) => {
    const el = typeof e.target?.closest === "function" ? e.target.closest(sel) : null;
    return el && host.contains(el) ? el : null;
  };
  const dead = (el) => el.disabled || el.getAttribute("aria-disabled") === "true";
  const rowOf = (el) => {
    const row = el.closest("[data-cw-layer-row]");
    return row && host.contains(row) && row.getAttribute("data-cw-layer-row") && row.getAttribute("data-cw-available") === "true" ? row : null;
  };
  // The on/off toggle needs an available plane; axis, flip and offset also need it switched on.
  const sectionOk = (el, key) => {
    const root = el.closest("[data-cw-section-root]");
    if (!root || !host.contains(root) || root.getAttribute("data-cw-available") !== "true") return false;
    return key === "enabled" || root.getAttribute("data-cw-enabled") === "true";
  };
  const pressed = (el) => el.getAttribute("aria-pressed") === "true";

  const click = (e) => {
    let el;
    if ((el = find(e, "[data-cw-layers]"))) {
      if (!dead(el) && ["toggle", "close"].includes(el.getAttribute("data-cw-layers"))) onIntent({ type: "toggleOpen" });
      return;
    }
    if ((el = find(e, "[data-cw-layer-state]"))) {
      const row = rowOf(el), state = el.getAttribute("data-cw-layer-state");
      if (!row || dead(el) || pressed(el) || !STATE_IDS.includes(state)) return;
      if (!(row.getAttribute("data-cw-allowed") || "").split(" ").includes(state)) return;
      onIntent({ type: "layer", id: row.getAttribute("data-cw-layer-row"), state });
      return;
    }
    if ((el = find(e, "[data-cw-layer-select]"))) {
      const row = rowOf(el);
      if (row && !dead(el) && !pressed(el)) onIntent({ type: "selectFixture", id: row.getAttribute("data-cw-layer-row") });
      return;
    }
    if ((el = find(e, "button[data-cw-section]"))) {
      const key = el.getAttribute("data-cw-section");
      if (dead(el) || !sectionOk(el, key)) return;
      if (key === "enabled" || key === "flip") onIntent({ type: "section", patch: { [key]: !pressed(el) } });
      else if (key === "axis") {
        const axis = el.getAttribute("data-cw-value");
        if (AXES.includes(axis) && !pressed(el)) onIntent({ type: "section", patch: { axis } });
      }
    }
  };

  // Ranges report on input only (no change listener), so one drag step is one intent.
  const input = (e) => {
    let el;
    if ((el = find(e, "input[data-cw-layer-opacity]"))) {
      const row = rowOf(el), v = Number(el.value);
      if (row && !dead(el) && row.getAttribute("data-cw-state") !== "hidden" && Number.isFinite(v)) onIntent({ type: "opacity", id: row.getAttribute("data-cw-layer-row"), value: clamp(v, OPACITY_MIN, OPACITY_MAX) });
      return;
    }
    if ((el = find(e, 'input[data-cw-section="offset"]'))) {
      const v = Number(el.value), lo = Number(el.min), hi = Number(el.max);
      if (dead(el) || !sectionOk(el, "offset") || ![v, lo, hi].every(Number.isFinite) || lo >= hi) return;
      onIntent({ type: "section", patch: { offset: clamp(v, lo, hi) } });
    }
  };

  host.addEventListener("click", click);
  host.addEventListener("input", input);
  return () => {
    host.removeEventListener("click", click);
    host.removeEventListener("input", input);
  };
}
