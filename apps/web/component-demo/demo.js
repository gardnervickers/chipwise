// Standalone harness for the mode switch and the layers popover. Every value on this page is a
// hand-written fixture: nothing is generated, checked or computed, and there is no 3D view. Intents
// change only this page's demo view state, the way the owner applies them to ws.view in the app.
import { renderModeNav, bindModeNav } from "../src/ui/mode-nav.js";
import { renderLayersPanel, bindLayersPanel } from "../src/ui/layers-panel.js";

const $ = (id) => document.getElementById(id);
const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
const clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v));

const ALL = ["shown", "ghost", "hidden"];
const ON_OFF = ["shown", "hidden"];
const NO_STOCK = "needs in-process stock: no residual-stock backend yet";
const SKETCH = "fixture sketch for this page, not a computed toolpath";

const TOOLPATH_BADGES = {
  "not-generated": { tone: "off", text: "not generated" },
  stale: { tone: "stale", text: "stale" },
  failed: { tone: "error", text: "failed" },
  none: null,
};
const MODE_NOTES = {
  features: ["Features", "The feature list and inspector belong to the owner's shell. This page only shows that the mode changed."],
  toolpaths: ["Toolpaths", "The program list belongs to the owner. Nothing is generated on this page, so no operation has a result."],
  simulate: ["Simulate", "The timeline and event list belong to the owner. No result exists here: nothing to play and no events to list."],
};

function fixture() {
  return {
    mode: "features",
    open: true,
    bound: true,
    selection: { kind: "fixture", id: "fx-fixed-jaw" },
    // Placeholder only: no camera exists on this page and nothing here changes it.
    camera: { view: "iso", target: [0, 0, 6], distance: 240 },
    toolpathsBadge: "not-generated",
    simulateAvailable: true,
    sectionAvailable: true,
    counts: { mode: 0, selection: 0, camera: 0 },
    log: [],
    layers: [
      { id: "part", label: "Target part", group: "part", state: "shown", allowed: ALL, opacity: 1, available: true },
      { id: "stock", label: "Original stock", group: "stock", state: "ghost", allowed: ALL, opacity: 0.35, available: true },
      { id: "remaining", label: "Remaining material", group: "stock", state: "hidden", allowed: [], available: false, status: "not_configured", reason: NO_STOCK },
      { id: "removed", label: "Removed material", group: "stock", state: "hidden", allowed: [], available: false, status: "not_configured", reason: NO_STOCK },
      { id: "fx-fixed-jaw", label: "Fixed jaw", group: "fixtures", state: "ghost", allowed: ALL, opacity: 0.4, available: true, checked: true },
      { id: "fx-moving-jaw", label: "Moving jaw", group: "fixtures", state: "hidden", allowed: ALL, opacity: 0.4, available: true, checked: true },
      { id: "fx-parallel-front", label: "Parallel (front)", group: "fixtures", state: "shown", allowed: ALL, available: true, checked: true },
      { id: 'fx-<rear>&"q"', label: "Parallel (rear) <i>&</i>", group: "fixtures", state: "shown", allowed: ALL, available: true, checked: true },
      { id: "tool", label: "Tool", group: "paths", state: "shown", allowed: ALL, available: true, status: "illustrative", reason: "fixture marker; no motions on this page" },
      { id: "holder", label: "Holder", group: "paths", state: "hidden", allowed: [], available: false, status: "unavailable", reason: "holder geometry not provided" },
      { id: "path-cut", label: "Cut moves", group: "paths", state: "shown", allowed: ON_OFF, available: true, status: "illustrative", reason: SKETCH },
      { id: "path-rapid", label: "Rapid moves", group: "paths", state: "shown", allowed: ON_OFF, available: true, status: "illustrative" },
      { id: "path-link", label: "Link moves", group: "paths", state: "hidden", allowed: ON_OFF, available: true, status: "stale", reason: "stale styling example; no generation exists here" },
      { id: "path-plunge", label: "Plunge moves", group: "paths", state: "shown", allowed: ON_OFF, available: true, status: "illustrative" },
      { id: "regions", label: "Regions", group: "overlays", state: "shown", allowed: ON_OFF, available: true },
      { id: "pins", label: "Issue pins", group: "overlays", state: "shown", allowed: ON_OFF, available: true },
      { id: "edges", label: "Edges", group: "overlays", state: "hidden", allowed: ON_OFF, available: true },
    ],
    section: { enabled: false, axis: "z", offset: 12, min: -2, max: 30, flip: false },
  };
}

let s = fixture();

// ---- view models, built the way the owner builds them from ws.view --------------------------------

const modeVM = () => ({
  mode: s.mode,
  modes: [
    { id: "features", label: "Features", available: true, badge: { tone: "warning", text: "2" } },
    { id: "toolpaths", label: "Toolpaths", available: true, ...(TOOLPATH_BADGES[s.toolpathsBadge] ? { badge: TOOLPATH_BADGES[s.toolpathsBadge] } : {}) },
    s.simulateAvailable
      ? { id: "simulate", label: "Simulate", available: true, badge: { tone: "off", text: "not run" } }
      : { id: "simulate", label: "Simulate", available: false, reason: "needs a current or stale result" },
  ],
});

const selectedFixture = (l) => l.group === "fixtures" && s.selection?.kind === "fixture" && s.selection.id === l.id;

const layersVM = () => ({
  open: s.open,
  layers: s.layers.map((l) => ({ ...l, selected: selectedFixture(l) })),
  section: { ...s.section, available: s.sectionAvailable },
  hiddenButChecked: s.layers.filter((l) => l.state === "hidden" && l.checked).map((l) => l.label),
});

// ---- intents: demo view state only ----------------------------------------------------------------

function apply(intent) {
  s.log.unshift(JSON.stringify(intent));
  s.log.length = Math.min(s.log.length, 40);
  const layer = intent.id != null ? s.layers.find((l) => l.id === intent.id) : null;
  if (intent.type === "mode" && intent.mode !== s.mode && MODE_NOTES[intent.mode]) {
    s.mode = intent.mode;
    s.counts.mode++;
  } else if (intent.type === "layer" && layer?.available && layer.allowed.includes(intent.state)) {
    layer.state = intent.state;
  } else if (intent.type === "opacity" && layer?.available && Number.isFinite(intent.value)) {
    layer.opacity = clamp(intent.value, 0.1, 1);
  } else if (intent.type === "section" && s.sectionAvailable) {
    const p = intent.patch || {}, sec = s.section;
    if (typeof p.enabled === "boolean") sec.enabled = p.enabled;
    if (typeof p.flip === "boolean") sec.flip = p.flip;
    if (["x", "y", "z"].includes(p.axis)) sec.axis = p.axis;
    if (Number.isFinite(p.offset)) sec.offset = clamp(p.offset, sec.min, sec.max);
  } else if (intent.type === "selectFixture" && layer?.group === "fixtures") {
    if (s.selection?.id !== layer.id) s.counts.selection++;
    s.selection = { kind: "fixture", id: layer.id };
  } else if (intent.type === "toggleOpen") {
    s.open = !s.open;
  }
  schedule();
}

// ---- render ---------------------------------------------------------------------------------------

const last = new WeakMap();
// Replace a host's HTML only when it changed, and put focus back on the same data-fk control.
function keep(host, html) {
  if (last.get(host) === html) return;
  const active = document.activeElement;
  const fk = host.contains(active) ? active.getAttribute("data-fk") : null;
  host.innerHTML = html;
  last.set(host, html);
  if (fk) host.querySelector(`[data-fk="${CSS.escape(fk)}"]`)?.focus();
}

let frame = 0;
let dragging = false;
const schedule = () => { frame ||= requestAnimationFrame(() => { frame = 0; render(); }); };

function render() {
  keep($("mode-nav"), renderModeNav(modeVM()));
  // Replacing a range mid-drag would drop the pointer, so the popover waits for pointerup.
  if (!dragging) keep($("layers"), renderLayersPanel(layersVM()));

  const [title, note] = MODE_NOTES[s.mode];
  keep($("mode-panel"), `<h2>${esc(title)} <span class="cw-demo-tag">owner panel placeholder</span></h2><p>${esc(note)}</p>`);

  const sel = s.selection ? s.layers.find((l) => l.id === s.selection.id) : null;
  const sec = s.section;
  const c = s.camera;
  const hidden = layersVM().hiddenButChecked;
  keep($("view-state"), `<dl class="cw-demo-dl">
      <dt>Mode</dt><dd><b>${esc(s.mode)}</b></dd>
      <dt>Selection</dt><dd>${sel ? `${esc(s.selection.kind)} · <code>${esc(sel.id)}</code><br>${esc(sel.label)} · ${esc(sel.state)}` : "none"}</dd>
      <dt>Camera</dt><dd>${esc(c.view)} · target (${c.target.join(", ")}) · ${c.distance} mm<br><small>placeholder; nothing on this page moves it</small></dd>
      <dt>Layers</dt><dd>${s.open ? "open" : "closed"} · ${s.layers.filter((l) => l.state === "hidden").length} hidden</dd>
      <dt>Hidden, in checks</dt><dd>${hidden.length ? esc(hidden.join(", ")) : "none"}</dd>
      <dt>Section</dt><dd>${s.sectionAvailable ? `${sec.enabled ? "on" : "off"} · ${sec.axis.toUpperCase()} · ${sec.offset} mm${sec.flip ? " · flipped" : ""}` : "unavailable"}</dd>
      <dt>Changes</dt><dd>mode ${s.counts.mode} · selection ${s.counts.selection} · camera ${s.counts.camera}</dd>
      <dt>Bindings</dt><dd>${s.bound ? "bound" : "unbound: controls emit nothing"}</dd>
    </dl>`);
  keep($("intent-log"), s.log.length
    ? s.log.map((line, i) => `<li><span class="cw-demo-n">${s.log.length - i}</span><code>${esc(line)}</code></li>`).join("")
    : `<li class="cw-demo-muted">No intents yet. Use the mode switch or the layers popover.</li>`);
}

// ---- bindings, knobs and the forged-event probe ---------------------------------------------------

let unbind = [];
function bind() {
  unbind = [bindModeNav($("mode-nav"), apply), bindLayersPanel($("layers"), apply)];
}
bind();

$("layers").addEventListener("pointerdown", (e) => { if (e.target.matches?.('input[type="range"]')) dragging = true; });
const endDrag = () => { if (dragging) { dragging = false; schedule(); } };
window.addEventListener("pointerup", endDrag);
window.addEventListener("pointercancel", endDrag);
// While the popover is not re-rendered, keep the dragged slider's readout honest.
$("layers").addEventListener("input", (e) => {
  const out = dragging && e.target.closest?.("label")?.querySelector("output");
  if (!out) return;
  const v = Number(e.target.value);
  out.textContent = e.target.hasAttribute("data-cw-layer-opacity") ? `${Math.round(v * 100)}%` : `${e.target.value} mm`;
});

const knobs = {
  "knob-simulate": (el) => { s.simulateAvailable = el.checked; },
  "knob-section": (el) => { s.sectionAvailable = el.checked; },
  "knob-badge": (el) => { s.toolpathsBadge = el.value; },
  "knob-bound": (el) => {
    s.bound = el.checked;
    unbind.forEach((u) => u());
    unbind = [];
    if (s.bound) bind();
  },
};
for (const [id, set] of Object.entries(knobs)) $(id).addEventListener("change", (e) => { set(e.target); schedule(); });
$("knob-clear").addEventListener("click", () => {
  if (s.selection) s.counts.selection++;
  s.selection = null;
  schedule();
});
$("knob-reset").addEventListener("click", () => {
  unbind.forEach((u) => u());
  s = fixture();
  bind();
  $("knob-simulate").checked = $("knob-section").checked = $("knob-bound").checked = true;
  $("knob-badge").value = s.toolpathsBadge;
  $("probe-result").textContent = "";
  schedule();
});

// Fires clicks and inputs at every disabled, unavailable, not-allowed or already-active control,
// once as rendered and once with its disabled attributes stripped, and counts what the components
// emit. A counting listener is bound alongside the demo's own for the duration of the probe. The
// section On and Flip toggles are left out when enabled: pressing them again is a real change.
const PROBED = '[disabled], [aria-disabled="true"], [aria-pressed="true"]:not([data-cw-section="enabled"]):not([data-cw-section="flip"])';
$("knob-probe").addEventListener("click", () => {
  let emitted = 0, fired = 0;
  const count = () => { emitted++; };
  const probes = [bindModeNav($("mode-nav"), count), bindLayersPanel($("layers"), count)];
  for (const host of [$("mode-nav"), $("layers")]) {
    for (const el of host.querySelectorAll(PROBED)) {
      const saved = ["disabled", "aria-disabled"].map((a) => [a, el.getAttribute(a)]);
      for (const strip of [false, true]) {
        if (strip) { el.removeAttribute("disabled"); el.removeAttribute("aria-disabled"); }
        el.dispatchEvent(el.matches('input[type="range"]') ? new Event("input", { bubbles: true }) : new MouseEvent("click", { bubbles: true }));
        fired++;
      }
      for (const [a, v] of saved) if (v != null) el.setAttribute(a, v);
    }
  }
  probes.forEach((u) => u());
  $("probe-result").textContent = `${fired} forged events → ${emitted} intent${emitted === 1 ? "" : "s"} emitted.`;
});

render();
