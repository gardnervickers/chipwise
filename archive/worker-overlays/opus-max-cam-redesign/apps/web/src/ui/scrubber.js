// The operation timeline: the program's spine and the primary scrub surface.
//
// Persistent DOM. The bar, the track (pointer-capture target), the band nodes and the playhead
// are created once per timeline structure and updated in place: a drag never loses its target.
// A structural change that arrives during a drag is deferred until the drag ends. Layout is
// measured from the track itself and re-applied in place on resize. The readout always shows
// the info passed with the latest update(), never a cached copy.
//
// Bands are operations in program order over the accepted posted motion; the playhead is
// continuous across bands. Operations without posted motion (refused, blocked) are hatched stubs
// after the end: they have no duration to show.
import { text } from "./dom.js";
import { icon } from "./icons.js";
import { layoutTrack, rulerTicks } from "../model/timeline.js";
import { fmtDuration, fmtInt } from "../model/labels.js";

export const SPEEDS = { time: [1, 2, 5, 10, 25, 50, 100], motion: [10, 25, 50, 100, 250, 500] };
const hex = (value) => `#${(value >>> 0).toString(16).padStart(6, "0")}`;
const rgba = (value, alpha) => `rgba(${(value >> 16) & 255}, ${(value >> 8) & 255}, ${value & 255}, ${alpha})`;
const shade = (value, k) => `rgb(${[16, 8, 0].map((s) => Math.round(((value >> s) & 255) * k)).join(", ")})`;

function h(tag, className = "", attrs = {}) {
  const el = document.createElement(tag);
  if (className) el.className = className;
  for (const [key, value] of Object.entries(attrs)) {
    if (value == null || value === false) continue;
    if (key === "text") el.textContent = String(value);
    else el.setAttribute(key, value === true ? "" : String(value));
  }
  return el;
}
const setIcon = (el, name, cls = "") => { el.innerHTML = text(icon(name, cls)); };

export function createScrubber(root, handlers = {}) {
  // ---- persistent skeleton
  const bar = h("div", "dock-bar");
  const transport = h("div", "transport");
  const button = (act, label, iconName, cls = "icon-btn") => {
    const b = h("button", cls, { type: "button", "data-act": act, "aria-label": label, title: label });
    setIcon(b, iconName);
    b.addEventListener("click", () => handlers.onTransport?.(act));
    return b;
  };
  const btnStart = button("start", "Program start (Home)", "skipBack");
  const btnPrev = button("prev", "Previous motion (←) · previous operation (⇧←)", "stepBack");
  const btnPlay = button("play", "Play (Space)", "play", "play");
  const btnNext = button("next", "Next motion (→) · next operation (⇧→)", "stepFwd");
  const btnEnd = button("end", "Program end (End)", "skipFwd");
  transport.append(btnStart, btnPrev, btnPlay, btnNext, btnEnd);
  const speed = h("select", "speed", { "aria-label": "Playback speed" });
  speed.addEventListener("change", () => handlers.onSpeed?.(Number(speed.value)));
  const readout = h("div", "readout");
  const clock = h("b", "", { text: "–" });
  const total = h("span", "muted");
  readout.append(clock, total);
  const now = h("div", "now");
  const seg = h("div", "seg", { role: "group", "aria-label": "Timeline basis" });
  const btnTime = h("button", "", { type: "button", "data-basis": "time", text: "Time" });
  const btnMotion = h("button", "", { type: "button", "data-basis": "motion", text: "Motions", title: "Every posted motion has equal width" });
  for (const b of [btnTime, btnMotion]) b.addEventListener("click", () => { if (!b.disabled) handlers.onBasis?.(b.getAttribute("data-basis")); });
  seg.append(btnTime, btnMotion);
  const badge = h("span", "dock-badge");
  const title = h("span", "dock-title", { text: "Operations" });
  const summary = h("span", "muted dock-summary");
  bar.append(title, transport, speed, readout, now, summary, seg, badge);

  const wrap = h("div", "track-wrap");
  const track = h("div", "track", { role: "slider", tabindex: "0", "aria-label": "Program position", "aria-valuemin": "0" });
  const layer = h("div", "track-layer");
  const playhead = h("div", "playhead");
  track.append(layer, playhead);
  const ruler = h("div", "ruler");
  wrap.append(track, ruler);
  const empty = h("div", "dock-empty");
  root.replaceChildren(bar, wrap, empty);

  // ---- state
  let model = null;
  let pending = null;          // structural model deferred while dragging
  let structureKey = null;
  let layout = null;
  let width = 0;
  let bands = [];              // { el, done, data }
  let stubs = [];
  let ticks = [];
  let markers = [];            // { el, data }
  let lastValue = 0;
  let lastInfo = "";
  let drag = null;
  let applied = {};

  const ids = new WeakMap();
  let nextId = 1;
  const idOf = (object) => { if (!object) return 0; if (!ids.has(object)) ids.set(object, nextId++); return ids.get(object); };

  function setModel(next) {
    if (drag) {
      // A held drag belongs to one artifact (timeline) and basis. If either changes, the drag is
      // retired at once: no commit seek, no selection, no resume. Only a structural change of the
      // SAME artifact and basis (labels, markers, compact) waits for the release.
      const same = Boolean(next) && !next.empty && next.timeline === model?.timeline && next.basis === model?.basis;
      if (!same) retireDrag();
      else if (keyOf(next) !== structureKey) {
        // Same artifact and basis: keep the captured nodes, apply the state in place now and the
        // structure (markers, labels, compact) after release.
        pending = next;
        model = { ...model, selectedOp: next.selectedOp, focusOps: next.focusOps, playing: next.playing, speed: next.speed, badge: next.badge, summary: next.summary };
        applyState();
        return;
      }
    }
    model = next;
    pending = null;
    // The empty state is rebuilt only when its content changes, so its button keeps its node.
    if (next?.empty) { if (keyOf(next) !== structureKey || empty.hidden) showEmpty(next); return; }
    empty.hidden = true;
    bar.hidden = false;
    wrap.hidden = false;
    root.classList.toggle("compact", Boolean(next?.compact));
    if (keyOf(next) !== structureKey) build();
    applyState();
  }

  const keyOf = (m) => (!m || m.empty ? `empty:${m?.empty?.text ?? ""}:${m?.empty?.action?.label ?? ""}:${m?.compact ? 1 : 0}` : [idOf(m.timeline), m.basis, m.compact ? 1 : 0,
    m.markers.map((x) => `${x.tone}:${x.opId}:${x.stub ?? x.value}`).join(","), m.labelsKey ?? ""].join("|"));

  function showEmpty(next) {
    structureKey = keyOf(next);
    layer.replaceChildren();
    bands = []; stubs = []; ticks = []; markers = []; layout = null;
    bar.hidden = true;
    wrap.hidden = true;
    empty.hidden = false;
    root.classList.toggle("compact", Boolean(next.compact));
    empty.replaceChildren();
    const glyph = h("span"); setIcon(glyph, next.empty.icon ?? "toolpaths");
    empty.append(glyph, h("span", "", { text: next.empty.text }));
    if (next.empty.action) {
      const b = h("button", "btn sm primary", { type: "button", text: next.empty.action.label });
      b.addEventListener("click", () => handlers.onAction?.(next.empty.action.act));
      empty.append(b);
    }
  }

  // Rebuild band/stub/tick/marker nodes for a new timeline structure (never during a drag).
  function build() {
    structureKey = keyOf(model);
    const { timeline } = model;
    layer.replaceChildren();
    bands = timeline.bands.map((band) => {
      const meta = model.bandMeta(band);
      const el = h("div", "band", { "data-op": band.opId ?? "", title: meta.title });
      el.style.cssText = `--band-bg:${rgba(meta.hue, 0.13)};--band-line:${rgba(meta.hue, 0.28)};--band-done:${rgba(meta.hue, 0.34)};--band-ink:${shade(meta.hue, 0.5)};--band-solid:${hex(meta.hue)}`;
      const done = h("div", "done");
      el.append(done, h("div", "lbl", { text: meta.label }), h("div", "meta", { text: meta.meta }));
      layer.append(el);
      return { el, done, band };
    });
    stubs = timeline.stubs.map((stub) => {
      const meta = model.stubMeta(stub);
      const el = h("div", `band stub${meta.tone === "bad" ? " bad" : ""}`, { "data-op": stub.opId, "data-stub": "1", title: meta.title });
      el.append(h("div", "lbl", { text: meta.label }), h("div", "meta", { text: meta.meta }));
      layer.append(el);
      return { el, stub };
    });
    ticks = model.compact ? [] : timeline.toolChanges.filter((c) => c.motion > 0).map((change) => {
      const el = h("div", "tchange");
      layer.append(el);
      return { el, change };
    });
    markers = model.compact ? [] : model.markers.map((data) => {
      const el = h("button", `marker ${data.tone}`, { type: "button", title: data.title, "aria-label": data.title, "data-marker": "1" });
      el.addEventListener("click", (event) => { event.stopPropagation(); handlers.onMarker?.(data); });
      layer.append(el);
      return { el, data };
    });
    applied = {};
    relayout();
  }

  // Measured layout, applied in place. Safe during a drag. Until the track has a measured width
  // (first layout), retry for a few frames; the ResizeObserver covers everything after that.
  let retries = 0;
  function relayout() {
    if (!model || model.empty) return;
    const measured = track.getBoundingClientRect?.().width || track.clientWidth || 0;
    if (measured <= 0) { if (retries++ < 30) requestAnimationFrame(relayout); return; }
    retries = 0;
    width = measured;
    layout = layoutTrack(model.timeline, model.basis, width);
    const cum = model.timeline.cum[model.basis];
    layout.bands.forEach((band, i) => {
      const { el } = bands[i];
      const gapL = i ? 1.5 : 0;
      el.style.left = `${band.x + gapL}px`;
      el.style.width = `${Math.max(band.w - gapL - 1.5, 2)}px`;
      el.classList.toggle("narrow", band.w < 74);
    });
    layout.stubs.forEach((stub, i) => { stubs[i].el.style.left = `${stub.x}px`; stubs[i].el.style.width = `${stub.w}px`; });
    for (const { el, change } of ticks) el.style.left = `${layout.toX(cum[change.motion])}px`;
    for (const { el, data } of markers) el.style.left = `${data.stub != null ? (layout.stubs[data.stub]?.x ?? 0) + 10 : layout.toX(data.value)}px`;
    // The ruler is not a drag target; it is rebuilt from the measured layout.
    ruler.replaceChildren();
    if (!model.compact) {
      const totalValue = model.timeline.total[model.basis];
      const legends = [markers.some((m) => m.data.tone === "note") && ["note", "Setup note"], markers.some((m) => m.data.tone === "bad") && ["bad", "Refused or violation"],
        markers.some((m) => m.data.tone === "warn") && ["warn", "Uncertain"]].filter(Boolean);
      // Tick labels yield to the legend instead of running underneath it.
      const reserve = legends.length ? legends.reduce((sum, [, label]) => sum + label.length * 6.5 + 30, 0) : 0;
      for (const v of rulerTicks(model.basis, totalValue, Math.max(3, Math.floor(layout.area / 110)))) {
        const x = layout.toX(v);
        if (reserve && x > layout.area - reserve - 24) continue;
        const span = h("span", "", { text: model.basis === "time" ? fmtDuration(v) : fmtInt(v) });
        span.style.left = `${x}px`;
        ruler.append(span);
      }
      if (legends.length) {
        const legend = h("span", "ruler-legends");
        for (const [tone, label] of legends) legend.append(h("em", `ruler-legend ${tone}`, { text: label }));
        ruler.append(legend);
      }
    }
    update(lastValue, undefined);
  }

  // In-place state: selection, focus, play state, speed, basis, labels.
  function applyState() {
    if (!model || model.empty) return;
    const { timeline, basis } = model;
    const sel = model.selectedOp, focus = model.focusOps;
    for (const { el, band } of bands) {
      el.classList.toggle("sel", sel != null && band.opId === sel);
      el.classList.toggle("dim", Boolean(focus) && !focus.has(band.opId));
    }
    for (const { el, stub } of stubs) el.classList.toggle("sel", sel != null && stub.opId === sel);
    if (applied.playing !== model.playing) {
      applied.playing = model.playing;
      setIcon(btnPlay, model.playing ? "pause" : "play");
      btnPlay.setAttribute("aria-label", model.playing ? "Pause (Space)" : "Play (Space)");
      btnPlay.title = model.playing ? "Pause (Space)" : "Play (Space)";
    }
    if (applied.basis !== basis) {
      applied.basis = basis;
      speed.replaceChildren(...SPEEDS[basis].map((s) => h("option", "", { value: String(s), text: basis === "time" ? `${s}×` : `${s}/s` })));
    }
    if (applied.speed !== model.speed || speed.value !== String(model.speed)) { applied.speed = model.speed; speed.value = String(model.speed); }
    btnTime.setAttribute("aria-pressed", String(basis === "time"));
    btnMotion.setAttribute("aria-pressed", String(basis === "motion"));
    btnTime.disabled = !timeline.timeKnown;
    btnTime.title = timeline.timeKnown ? "Nominal time: posted feed rates and the declared rapid rate. No acceleration, dwell or tool-change time." : "Nominal time is unknown for some motions";
    const totalText = `/ ${basis === "time" ? fmtDuration(timeline.total.time) : fmtInt(timeline.total.motion)} ${basis === "time" ? "nominal" : "motions"}`;
    if (total.textContent !== totalText) total.textContent = totalText;
    if (summary.textContent !== (model.summary ?? "")) summary.textContent = model.summary ?? "";
    const badgeHtml = model.badge ? text(model.badge) : "";
    if (applied.badge !== badgeHtml) { applied.badge = badgeHtml; badge.innerHTML = badgeHtml; }
    track.setAttribute("aria-valuemax", String(timeline.total[basis]));
  }

  // Fast path: playhead, progress fills, clock and readout.
  function update(value, info) {
    lastValue = value;
    if (info !== undefined) lastInfo = info;
    if (!model || model.empty || !layout) return;
    playhead.style.transform = `translateX(${layout.toX(value)}px)`;
    layout.bands.forEach((band, i) => {
      const t = value <= band.v0 ? 0 : value >= band.v1 ? 1 : (value - band.v0) / Math.max(band.v1 - band.v0, 1e-9);
      bands[i].done.style.width = `${(t * 100).toFixed(2)}%`;
    });
    track.setAttribute("aria-valuenow", String(Math.round(value)));
    clock.textContent = model.basis === "time" ? fmtDuration(value) : fmtInt(Math.floor(value));
    const infoHtml = typeof lastInfo === "string" ? lastInfo : text(lastInfo);
    if (now.__html !== infoHtml) { now.__html = infoHtml; now.innerHTML = infoHtml; }
  }

  // ---- pointer: press seeks, drag scrubs continuously across bands, a click also selects.
  const valueAtEvent = (event) => {
    const rect = track.getBoundingClientRect();
    return layout ? layout.toValue(event.clientX - rect.left) : 0;
  };
  const opAt = (target) => {
    for (let el = target; el && el !== track; el = el.parentNode) if (el.getAttribute?.("data-op") != null) return { op: el.getAttribute("data-op") || null, stub: el.getAttribute("data-stub") != null };
    return null;
  };
  const isMarker = (target) => { for (let el = target; el && el !== track; el = el.parentNode) if (el.getAttribute?.("data-marker") != null) return true; return false; };

  // Ends the drag. `commit` (a release) seeks the final position and may select; `retired` (the
  // artifact or basis changed underneath) does neither and tells the app not to resume playback.
  function finish(event, commit, retired = false) {
    const d = drag;
    if (!d) return;
    drag = null;
    track.classList.remove("dragging");
    try { if (track.hasPointerCapture?.(d.id)) track.releasePointerCapture(d.id); } catch { /* already released */ }
    if (commit && !retired && event && layout) handlers.onSeek?.(valueAtEvent(event), { dragging: false, timeline: model.timeline, basis: model.basis });
    if (commit && !retired && !d.moved && d.op) handlers.onSelectOp?.(d.op, { jump: false });
    handlers.onScrubEnd?.({ committed: Boolean(commit) && !retired, retired });
    if (!retired && pending) { const next = pending; pending = null; setModel(next); }
  }
  function retireDrag() {
    if (!drag) return false;
    pending = null;
    finish(null, false, true);
    return true;
  }

  track.addEventListener("pointerdown", (event) => {
    if (event.button !== 0 || event.isPrimary === false || !model || model.empty || !layout) return;
    if (isMarker(event.target)) return;
    if (drag) finish(null, false); // a stale drag never latches
    const hit = opAt(event.target);
    if (hit?.stub) { handlers.onSelectOp?.(hit.op, { stub: true }); return; }
    if (model.compact) { if (hit?.op) handlers.onSelectOp?.(hit.op, { jump: true }); return; }
    event.preventDefault();
    drag = { id: event.pointerId, x: event.clientX, moved: false, op: hit?.op ?? null };
    track.classList.add("dragging");
    try { track.setPointerCapture(event.pointerId); } catch { /* capture unavailable: moves on the track still work */ }
    track.focus?.({ preventScroll: true });
    handlers.onScrubStart?.();
    handlers.onSeek?.(valueAtEvent(event), { dragging: true, timeline: model.timeline, basis: model.basis });
  });
  track.addEventListener("pointermove", (event) => {
    if (!drag || event.pointerId !== drag.id) return;
    if (Math.abs(event.clientX - drag.x) > 3) drag.moved = true;
    handlers.onSeek?.(valueAtEvent(event), { dragging: true, timeline: model.timeline, basis: model.basis });
  });
  track.addEventListener("pointerup", (event) => { if (drag && event.pointerId === drag.id) finish(event, true); });
  track.addEventListener("pointercancel", (event) => { if (drag && event.pointerId === drag.id) finish(event, false); });
  track.addEventListener("lostpointercapture", (event) => { if (drag && event.pointerId === drag.id) finish(null, false); });
  globalThis.addEventListener?.("blur", () => finish(null, false));
  track.addEventListener("dblclick", (event) => {
    const hit = opAt(event.target);
    if (hit?.op && !hit.stub && !model?.compact) handlers.onSelectOp?.(hit.op, { jump: true });
  });
  track.addEventListener("keydown", (event) => {
    const map = { ArrowLeft: event.shiftKey ? "prevOp" : "prev", ArrowRight: event.shiftKey ? "nextOp" : "next", Home: "start", End: "end" };
    if (map[event.key]) { event.preventDefault(); event.stopPropagation(); handlers.onTransport?.(map[event.key]); }
  });

  // Re-measure whenever the track's own box changes (first layout, fonts, window, panels).
  new ResizeObserver(() => {
    const next = track.getBoundingClientRect?.().width || track.clientWidth || 0;
    if (next > 0 && Math.abs(next - width) > 0.5) relayout();
  }).observe(track);
  globalThis.document?.fonts?.ready?.then?.(() => relayout());

  return {
    setModel, update, relayout,
    // Synchronously retire a held drag (artifact or basis replaced). Returns whether one was held.
    retireDrag,
    get dragging() { return Boolean(drag); },
    elements: { root, bar, track, layer, playhead, now, clock, btnPlay },
  };
}
