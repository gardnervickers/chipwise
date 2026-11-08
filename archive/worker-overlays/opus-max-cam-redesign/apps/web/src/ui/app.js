// The application: one session (one ProjectStore), one selection, one camera, one playhead.
// Workspaces change emphasis only.
//
// One authoritative cursor (state.cursor = {completed, fraction}) over the current source (the
// retained native archive, or the accepted posted paths) drives every playhead-linked thing at
// once through setCursor(): clock, playhead, band fills, readout, current operation row, inspector
// (selection follows the playhead), tool + holder pose, path progress, the NC line and the native
// remaining-stock request. A clicked selection holds until the next scrub, step or play.
import { html, render } from "./dom.js";
import { icon } from "./icons.js";
import { createScrubber, SPEEDS } from "./scrubber.js";
import * as V from "./views.js";
import { createContextBuilder } from "./context.js";
import { contextKeyFor, createFeatureCorrections } from "./feature-corrections.js";
import { setupToModel } from "../model/sources.js";
import { nativeCurvePosition } from "../../compute/operation-timeline.js";
import { simulationEvents } from "../model/checks.js";
import { fmt, fmtInt, opTitle, toolTag, featureTitle, featureLocation, regionTitle, toSetup, stockOf } from "../model/labels.js";

const $ = (id) => document.getElementById(id);
const hexColor = (value) => `#${(value >>> 0).toString(16).padStart(6, "0")}`;
const DEFAULT_LAYERS = { part: true, original: true, remaining: true, fixtures: true, tool: true, holder: true, feed: true, rapid: true, upcoming: true };
const PART = 0xc4ccd6;
const blend = (a, b, t) => { const c = [16, 8, 0].map((s) => Math.round(((a >> s) & 255) * (1 - t) + ((b >> s) & 255) * t)); return (c[0] << 16) | (c[1] << 8) | c[2]; };
const formatSeconds = (s) => { const r = Math.round(s); return r >= 60 ? `${Math.floor(r / 60)}:${String(r % 60).padStart(2, "0")}` : `${r}s`; };
const sameCursor = (a, b) => Boolean(a && b) && a.completed === b.completed && a.fraction === b.fraction;
// Timeline, readout, list and inspector all name a captured tool ID by its library T number.
const toolText = (ctx, id) => toolTag(ctx.doc, ctx.result, id);

export function createApp({ session, viewport, params = new URLSearchParams() }) {
  const root = $("app");
  const state = {
    workspace: ["features", "toolpaths", "program"].includes(params.get("workspace")) ? params.get("workspace") : "toolpaths",
    selection: null, hover: null, tip: null, noteFocus: null,
    layers: { ...DEFAULT_LAYERS }, showOpen: false, isolate: false,
    featureFilter: "all", dev: params.has("dev"), pop: null,
    basis: params.get("basis") === "motion" ? "motion" : "time",
    cursor: { completed: 0, fraction: 0 }, playing: false, speed: 10,
    // What the remaining-stock layer shows: the native snapshot's own cursor, which may lag.
    stockView: null,
  };
  const buildContext = createContextBuilder(session);
  const context = () => buildContext(state);

  // ---------------------------------------------------------------- scrubber
  let resumeAfterScrub = false;
  const scrubber = createScrubber($("dock"), {
    // A seek is applied only to the artifact and basis it was measured against.
    onSeek: (value, { dragging, timeline, basis }) => {
      const ctx = context();
      if (!ctx.tl || timeline !== ctx.tl || basis !== ctx.basis) return;
      setCursor(ctx.source.cursorAt(ctx.basis, value));
      if (!dragging) invalidate();
    },
    onScrubStart: () => { if (state.playing) { resumeAfterScrub = true; pause(); } },
    // Resume only after a drag that ended on the same artifact; a retired drag never resumes.
    onScrubEnd: ({ retired = false } = {}) => {
      const resume = resumeAfterScrub && !retired;
      resumeAfterScrub = false;
      if (resume) play(); else invalidate();
    },
    onSelectOp: (opId, { jump, stub }) => { if (opId) select({ kind: "operation", id: opId }, { jump: Boolean(jump) && !stub }); },
    onMarker: (marker) => openMarker(marker),
    onTransport: (name) => transport(name),
    onSpeed: (speed) => { state.speed = speed; },
    onBasis: (basis) => {
      if (basis !== state.basis) { scrubber.retireDrag(); resumeAfterScrub = false; }
      state.basis = basis;
      if (!SPEEDS[basis].includes(state.speed)) state.speed = basis === "time" ? 10 : 50;
      invalidate();
    },
    onAction: (name) => act(name),
  });

  function scrubModel(ctx) {
    const compact = state.workspace === "features";
    if (!ctx.tl) {
      const f = session.freshness;
      const regen = session.liveAvailable ? { label: f === "never" ? "Generate toolpaths" : "Regenerate", act: "generate" } : null;
      const empty = session.pending ? { icon: "refresh", text: "Generating toolpaths…" }
        : ctx.showingResult && ctx.result && !(ctx.result.programs ?? []).length
          ? { icon: "alert", text: `The engine refused this result before any posted motion${ctx.events.length ? `. ${ctx.events.length} diagnostic${ctx.events.length === 1 ? "" : "s"} in Issues` : ""}.`, action: ctx.events.length ? { label: "Show diagnostic", act: "first-diagnostic" } : regen }
        : f === "stale" ? { icon: "alert", text: session.lastRetirement === "cancel" ? "Generation was cancelled. No toolpaths are current." : "The timeline returns when toolpaths are generated for your edits.", action: regen }
          : ctx.outcome?.error ? { icon: "alert", text: `Posted paths can't be shown: ${ctx.outcome.error.message}` }
            : f === "failed" ? { icon: "alert", text: "Generation failed.", action: regen }
              : { icon: "toolpaths", text: "No toolpaths yet.", action: regen };
      return { empty, compact };
    }
    const tl = ctx.tl;
    const doc = ctx.doc;
    const markers = [];
    tl.stubs.forEach((stub, i) => {
      if (stub.outcome?.status === "refused") markers.push({ stub: i, tone: "bad", opId: stub.opId, witness: true, title: "Refused. Click to see why." });
    });
    for (const band of tl.bands) {
      if (!band.opId) continue;
      const value = tl.cum[ctx.basis][band.start];
      if (band.outcome?.status === "uncertain") markers.push({ value, tone: "warn", opId: band.opId, title: `${fmtInt(band.outcome.uncertain)} uncertain motions` });
      const notes = ctx.notes.byOp.get(band.opId);
      if (notes?.length) markers.push({ value, tone: "note", opId: band.opId, title: `Setup note (${notes.length}). Click to read it.` });
    }
    // Native archive diagnostics at their recorded position (only reconstructible ones are seekable).
    for (const event of simulationEvents(ctx.events)) {
      if (event.beforeCompleted == null) continue;
      const cursor = ctx.source.clamp({ completed: event.beforeCompleted, fraction: 0 });
      markers.push({ value: ctx.source.valueAt(ctx.basis, cursor), tone: event.tone, opId: event.opId, event: event.id,
        cursor: event.reconstructible ? cursor : null, title: `Engine diagnostic (${event.status}, ${event.scope})${event.reconstructible ? "" : ": stock before it isn't reconstructible"}` });
    }
    const opOf = (id) => ctx.opsById.get(id);
    const bandTool = (id) => toolText(ctx, id);
    const span = (band) => (ctx.basis === "time" ? formatSeconds(tl.cum.time[band.end] - tl.cum.time[band.start]) : `${fmtInt(band.end - band.start)} motions`);
    const total = ctx.basis === "time" ? `${formatSeconds(tl.total.time)} nominal` : `${fmtInt(tl.n)} motions`;
    return {
      timeline: tl, basis: ctx.basis, compact, playing: state.playing, speed: state.speed,
      selectedOp: state.selection?.kind === "operation" ? state.selection.id : null,
      focusOps: state.selection?.kind === "feature" && ctx.relatedOps.size ? ctx.relatedOps : null,
      markers, labelsKey: doc.operations.map((o) => o.id).join(","),
      summary: `${tl.bands.length} posted operations · ${total} · click one to select it`,
      badge: ctx.outcome.origin === "recorded"
        ? html`<span class="tag accent" title="Real engine output recorded ${new Date(session.recording.recordedAt).toLocaleString()}; not generated in this session">Recorded result</span>`
        : ctx.source.kind === "native" ? html`<span class="tag" title="Generated in this session; scrubbing the engine's retained stock simulation">Simulated stock</span>`
          : html`<span class="tag" title="Generated in this session for revision ${session.store.revision}">Generated now</span>`,
      bandMeta: (band) => {
        const o = opOf(band.opId);
        const label = o ? opTitle(doc, o, ctx.result) : "Program (operation ranges unavailable)";
        return { hue: ctx.hues.get(band.opId) ?? 0x5b6b80, label, meta: `${bandTool(band.toolId)} · ${span(band)}`, title: `${label} · ${bandTool(band.toolId)} · ${span(band)}` };
      },
      stubMeta: (stub) => {
        if (stub.unretained) return { tone: "unk", label: "Not retained", meta: "No simulation", title: "The archive kept only the earlier motions; the rest isn't simulated or seekable." };
        const o = opOf(stub.opId);
        const label = o ? opTitle(doc, o, ctx.result) : "Operation";
        const refused = stub.outcome?.status === "refused";
        return { tone: refused ? "bad" : "unk", label, meta: refused ? "Refused" : "Not generated", title: `${label}: ${refused ? "refused by the engine" : "not generated"}. Click for details.` };
      },
    };
  }

  // Readout in work (setup) coordinates. Native: the archive's own tip and tool; at an exact
  // boundary the previous tool stays put and a tool change into the next operation is named, not drawn.
  function nowInfo(ctx) {
    const pose = ctx.pose;
    if (!pose || !ctx.tl) return "";
    const op = ctx.opsById.get(pose.operationId);
    const hue = hexColor(ctx.hues.get(pose.operationId) ?? 0x5b6b80);
    let where;
    if (pose.native) {
      const w = pose.tipSetup;
      const incoming = pose.boundary && pose.incomingOperationId ? ctx.source.nativeTimeline.operationRanges.find((r) => r.operationId === pose.incomingOperationId) : null;
      const change = incoming && !incoming.toolIds.includes(pose.toolId) ? html`<span class="muted">Tool change to ${toolText(ctx, incoming.toolIds[0])} next (not simulated)</span>` : "";
      where = html`<span class="muted num">X ${fmt(w[0], 2)}  Y ${fmt(w[1], 2)}  Z ${fmt(w[2], 2)}</span>${change}`;
      return html`<span class="sw" style="background:${hue}"></span><b>${op ? opTitle(ctx.doc, op, ctx.result) : "–"}</b>
        <span class="muted">${toolText(ctx, pose.toolId ?? pose.assembly?.id)} · motion ${fmtInt(pose.motion + 1)} of ${fmtInt(ctx.tl.n)} · ${pose.kind ?? ""}${pose.ncLine ? ` · line ${fmtInt(pose.ncLine)}` : ""}</span>${where}`;
    }
    where = pose.point
      ? (() => { const w = toSetup(ctx.setup.frame, pose.point); return html`<span class="muted num">X ${fmt(w[0], 2)}  Y ${fmt(w[1], 2)}  Z ${fmt(w[2], 2)}</span>`; })()
      : html`<span class="muted">Tool change: the approach isn't in the NC</span>`;
    return html`<span class="sw" style="background:${hue}"></span><b>${op ? opTitle(ctx.doc, op, ctx.result) : "–"}</b>
      <span class="muted">${toolText(ctx, pose.toolId)} · motion ${fmtInt(pose.motion + 1)} of ${fmtInt(ctx.tl.n)} · ${pose.code} · line ${fmtInt(pose.ncLine)}</span>${where}`;
  }

  // ---------------------------------------------------------------- remaining stock (native seeks)
  // Every cursor change asks for the native stock at that cursor. The client coalesces requests;
  // a snapshot is applied only while the same outcome and archive are current, and it carries its
  // own cursor, which is shown when it lags the playhead.
  // With a diagnostic open, the stock requested is its pre-event state {beforeCompleted, 0}, which a
  // zero-frame archive can still answer without any timeline.
  let stockOwner = null;
  let stockDrawn = false; // whether the viewport currently holds a native stock snapshot
  const clearStockLayer = () => { if (stockDrawn) { stockDrawn = false; viewport?.setRemainingStock(null); } };
  function requestStock(ctx = context()) {
    const sim = ctx.simulation;
    const cursor = state.diagnostic?.cursor ?? (ctx.source?.kind === "native" ? ctx.cursor : null);
    if (!sim?.taskId || sim.stock === "unavailable" || !cursor) {
      // Nothing applies (retired, released, no cursor): never leave stale stock drawn.
      stockOwner = null;
      state.stockView = sim?.stock === "unavailable" ? { status: "unavailable", reason: sim.stockReason } : null;
      clearStockLayer();
      return;
    }
    if (stockOwner !== sim) { stockOwner = sim; state.stockView = { status: "pending", cursor: null }; clearStockLayer(); }
    if (!state.layers.remaining) return;
    if (state.stockView?.status === "ready" && sameCursor(state.stockView.cursor, cursor)) return;
    state.stockView = { ...state.stockView, requested: cursor, status: state.stockView?.cursor ? "lagging" : "pending" };
    session.seekStock(cursor).then((snapshot) => {
      if (!snapshot || stockOwner !== sim || context().simulation !== sim) return;
      viewport?.setRemainingStock(snapshot.stock, snapshot.setupTransform);
      stockDrawn = true;
      const now = state.diagnostic?.cursor ?? context().cursor;
      state.stockView = { status: sameCursor(snapshot.nativeCursor, now) ? "ready" : "lagging", cursor: snapshot.nativeCursor,
        provisional: snapshot.provisional, volume: snapshot.stock.volume, model: snapshot.stock.model };
      renderOverlay();
    }, (error) => {
      if (error?.name === "AbortError") return;
      if (stockOwner === sim) { state.stockView = { status: "unavailable", reason: error.message }; renderOverlay(); }
    });
    renderOverlay();
  }
  function renderOverlay() { render($("view-ui"), V.viewOverlay(context())); }

  // ---------------------------------------------------------------- viewport sync
  let sceneKey = null, pathKey = null, faceKey = null, viewName = "iso";
  function syncViewport(ctx) {
    if (!viewport) return;
    if (faceKey !== ctx.faceFeature) { viewport.setFaceFeatures(ctx.faceFeature); faceKey = ctx.faceFeature; }
    const setup = ctx.setup;
    const key = JSON.stringify([setup?.frame, stockOf(setup), setup?.fixtures]);
    if (key !== sceneKey) {
      const first = sceneKey === null;
      sceneKey = key;
      viewport.setSetup({ frame: setup.frame, stock: stockOf(setup), fixtures: setup.fixtures });
      viewport.setToolAxis(setup.frame);
      if (first) viewport.view(viewName);
    }
    const geometry = ctx.showingResult ? ctx.outcome.geometry : null;
    if (pathKey !== geometry) { viewport.setPaths(geometry, ctx.hues); pathKey = geometry; }
    const ws = state.workspace;
    const faceColors = new Map();
    for (const [face, fid] of ctx.faceFeature) {
      const selected = state.selection?.kind === "feature" && state.selection.id === fid;
      const hovered = state.hover?.kind === "feature" && state.hover.id === fid;
      let color = null;
      if (selected) color = 0x2b6ce6;
      else if (hovered) color = 0x7aa5f0;
      else if (ctx.relatedFeatures.has(fid)) color = 0x5d8fe8;
      else if (ws === "features") {
        const f = ctx.doc.features.find((x) => x.id === fid);
        const problem = f && ctx.featureProblem(f);
        const opId = ctx.opsForFeature.get(fid)?.[0];
        color = problem?.tone === "bad" ? blend(PART, 0xd92d20, 0.55) : problem ? blend(PART, 0xdf9417, 0.6) : opId ? blend(PART, ctx.hues.get(opId), 0.55) : null;
      }
      if (color != null) faceColors.set(face, color);
    }
    const native = ctx.source?.kind === "native";
    // Native stock applies to the current accepted result at the playable native cursor, or at an
    // open diagnostic's pre-event cursor even when no timeline exists (zero-frame archive).
    const stockApplies = Boolean(ctx.simulation?.taskId && ctx.simulation.stock !== "unavailable" && (native || state.diagnostic?.cursor));
    viewport.setEmphasis({
      faceColors,
      layers: ws === "features" ? { part: true, original: true, remaining: false, fixtures: true, paths: false }
        : { ...state.layers, remaining: stockApplies && state.layers.remaining, paths: true },
      fixtureMode: ws === "features" ? "ghost" : "solid",
      selectedFixture: state.selection?.kind === "setup" ? state.selection.id : null,
      hoverFixture: state.hover?.kind === "setup" ? state.hover.id : null,
    });
    const sel = state.selection;
    const focus = sel?.kind === "operation" ? new Set([sel.id]) : sel?.kind === "feature" && ctx.relatedOps.size ? ctx.relatedOps : null;
    viewport.recolor(focus, state.isolate ? 0.95 : 0.62);
    const witness = [];
    if (ctx.showingResult) for (const outcome of ctx.result?.operationOutcomes ?? []) witness.push(...(ctx.witnessFor(outcome.id) ?? []));
    // Native diagnostic witnesses: setup-mm tips, transformed once with the archive's capture.
    if (native) for (const event of simulationEvents(ctx.events)) for (const tip of event.witnesses) witness.push({ point: setupToModel(ctx.source.setupTransform, tip), radius: 2.5, tone: event.tone });
    viewport.setMarkers(witness);
    viewport.setDiagnostic(state.workspace !== "features" ? diagnosticOverlay(ctx) : null);
    syncPose(ctx);
  }

  function syncPose(ctx) {
    if (!viewport) return;
    const show = state.workspace !== "features" && ctx.pose;
    const pose = show ? ctx.pose : null;
    viewport.setProgress(show ? ctx.source.doneSegments(ctx.cursor) : Infinity, pose && !pose.native ? pose : null);
    const tool = pose && !pose.native ? ctx.result?.tools?.find((t) => t.id === pose.toolId) : null;
    viewport.setPose(pose, tool, { tool: state.layers.tool, holder: state.layers.holder }, pose?.native ? ctx.source.setupTransform : null);
  }

  // ---------------------------------------------------------------- rendering
  let scheduled = false;
  let disposed = false;
  function invalidate() { if (!scheduled && !disposed) { scheduled = true; requestAnimationFrame(renderAll); } }

  function renderAll() {
    scheduled = false;
    if (disposed) return;
    const ctx = context();
    root.dataset.workspace = state.workspace;
    root.dataset.loading = "false";
    render($("hdr"), V.header(ctx));
    render($("status"), V.statusBar(ctx));
    render($("view-ui"), V.viewOverlay(ctx));
    render($("side"), sidePanel(ctx));
    $("side").dataset.curOp = String(ctx.curOpId);
    if (state.workspace === "program") { detachCorrections(); renderNcShell(ctx); }
    else renderInspector(ctx);
    scrubber.setModel(scrubModel(ctx));
    scrubber.update(ctx.tl ? ctx.source.valueAt(ctx.basis, ctx.cursor) : 0, ctx.tl ? nowInfo(ctx) : "");
    syncViewport(ctx);
    requestStock(ctx);
    renderLayer(ctx);
  }

  const sidePanel = (ctx) => (state.workspace === "features" ? V.featuresSide(ctx) : state.workspace === "toolpaths" ? V.toolpathsSide(ctx) : V.programSide(ctx));

  // The inspector and the durable correction target it presents (null: no Corrections slot).
  // A raw mesh pick ("picked") never yields a target; the Features list does.
  function inspector(ctx) {
    const s = state.selection;
    if (s?.kind === "operation" && ctx.opsById.has(s.id)) return { view: V.operationInspector(ctx, ctx.opsById.get(s.id)), target: { operationId: s.id } };
    if (s?.kind === "feature") { const f = ctx.doc.features.find((x) => x.id === s.id); if (f) return { view: V.featureInspector(ctx, f), target: s.picked ? null : { featureId: f.id } }; }
    if (s?.kind === "region") { const r = ctx.doc.regions.find((x) => x.id === s.id); if (r) return { view: V.regionInspector(ctx, r), target: { regionId: r.id } }; }
    if (s?.kind === "add") return { view: V.missedInspector(ctx), target: {} };
    if (s?.kind === "setup") return { view: V.setupInspector(ctx, s.id), target: null };
    if (state.workspace === "toolpaths" && ctx.curOpId && ctx.opsById.has(ctx.curOpId)) return { view: V.operationInspector(ctx, ctx.opsById.get(ctx.curOpId)), target: { operationId: ctx.curOpId } };
    return { view: V.emptyInspector(), target: null };
  }

  // ---------------------------------------------------------------- feature corrections
  // The component pulls everything through the Session: describe/apply on its editor, and the
  // context identity (document, catalog, setup ID) the editor checks on apply. Its slot is ONE
  // persistent element; the inspector markup only reserves its place, so a host re-render moves
  // it back without repainting it. The component owns drafts, Escape and its focus memory, which
  // it applies when mounted on a NEW element; with the same element reattached, the host only
  // puts back focus that was in that exact, still-attached field (never into another item).
  const slot = document.createElement("div");
  slot.setAttribute("data-fc-slot", "");
  const corrections = createFeatureCorrections({
    describe: (target) => session.describeCorrection(target),
    apply: (intent) => session.applyCorrection(intent),
    context: () => contextKeyFor({ document: session.document, catalog: session.catalog, setupId: session.setupId }),
    label: (kind, id) => correctionLabel(kind, id),
    onApplied: () => { keepOutsideFocus(); invalidate(); },
    onSelect: (target) => selectTarget(target),
  });
  function correctionLabel(kind, id) {
    const doc = session.document;
    if (kind === "feature") {
      const f = doc.features.find((x) => x.id === id);
      const loc = f && featureLocation(f, doc.setups[0]);
      return f ? `${featureTitle(f)}${loc ? ` at X${fmt(loc[0], 2)} Y${fmt(loc[1], 2)}` : ""}` : null;
    }
    if (kind === "region") { const r = doc.regions.find((x) => x.id === id); return r ? regionTitle(doc, r) : null; }
    if (kind === "operation") { const i = doc.operations.findIndex((o) => o.id === id); return i >= 0 ? `${i + 1} · ${opTitle(doc, doc.operations[i], session.result)}` : null; }
    return null;
  }
  // A created hole/region (or its operation), or an item with an unfinished draft, selected by its
  // durable ID; {} is the add-only "Missed something?" entry.
  function selectTarget(target) {
    if (target?.featureId) select({ kind: "feature", id: target.featureId });
    else if (target?.regionId) select({ kind: "region", id: target.regionId });
    else if (target?.operationId) select({ kind: "operation", id: target.operationId });
    else if (target && typeof target === "object" && !Object.keys(target).length) select({ kind: "add", id: "missed" });
  }
  // Focus the user moved outside the slot while a correction was applied stays there.
  function keepOutsideFocus() {
    const outside = document.activeElement;
    if (!outside || outside === document.body || slot.contains(outside)) return;
    setTimeout(() => { if (outside.isConnected && slot.contains(document.activeElement)) outside.focus({ preventScroll: true }); }, 0);
  }
  function renderInspector(ctx) {
    const insp = $("insp");
    const { view, target } = inspector(ctx);
    const active = document.activeElement;
    const kept = active && active !== slot && slot.contains(active) ? { el: active, start: active.selectionStart, end: active.selectionEnd } : null;
    render(insp, view);
    const place = target ? insp.querySelector("[data-fc-slot]") : null;
    if (!place) { detachCorrections(); return; }
    corrections.show(target);
    if (place !== slot) place.replaceWith(slot);
    corrections.mount(slot);
    // Only focus that was already inside the slot is put back (a re-render detached it).
    if (kept && kept.el.isConnected && document.activeElement !== kept.el) {
      kept.el.focus({ preventScroll: true });
      if (Number.isInteger(kept.start)) { try { kept.el.setSelectionRange(kept.start, kept.end); } catch { /* not a text field */ } }
    }
  }
  function detachCorrections() { corrections.unmount(); slot.remove(); }

  function renderLayer(ctx) {
    const parts = [];
    if (state.pop) {
      const rect = document.querySelector(`[data-pop="${state.pop}"]`)?.getBoundingClientRect();
      if (rect) {
        const content = state.pop === "issues" ? V.issuesPopover(ctx) : V.projectMenu(ctx);
        const style = state.pop === "issues"
          ? `left:${Math.max(8, rect.left - 120)}px;bottom:${window.innerHeight - rect.top + 6}px;width:420px`
          : `left:${rect.left}px;top:${rect.bottom + 6}px;width:360px`;
        parts.push(html`<div class="pop" role="dialog" style="${style}">${content}</div>`);
      }
    }
    if (state.dev) parts.push(html`<div class="dev">${V.developerPanel(ctx)}</div>`);
    render($("layer"), parts);
  }

  // ---------------------------------------------------------------- NC listing (virtualized)
  let nc = null; // { key, rows, rowOfLine, observer }
  function renderNcShell(ctx) {
    const insp = $("insp");
    // A listing needs an actual posted program; an accepted refusal can have none.
    const key = ctx.showingResult && ctx.result?.programs?.some((p) => typeof p?.nc === "string") ? ctx.outcome : null;
    const present = Boolean(insp.querySelector("[data-nc]")) || (!key && insp.dataset.nc === "empty");
    const created = nc?.key !== key || !present;
    if (created) {
      nc?.observer?.disconnect();
      insp.__html = null;
      render(insp, V.ncPanel(ctx));
      insp.dataset.nc = key ? "listing" : "empty";
      nc = { key, ...(key ? buildNcRows(ctx) : { rows: [], rowOfLine: new Map() }) };
      const scroller = insp.querySelector("[data-nc]");
      if (scroller) {
        scroller.querySelector("[data-nc-inner]").style.height = `${nc.rows.length * 20}px`;
        scroller.addEventListener("scroll", () => paintNc(false));
        nc.observer = new ResizeObserver(() => paintNc(false));
        nc.observer.observe(scroller);
      }
    }
    paintNc(created);
  }
  // Sections from the posted program's own operation attribution (independent of the source).
  function buildNcRows(ctx) {
    const lines = ctx.result.programs.find((p) => typeof p?.nc === "string").nc.split("\n");
    if (lines.at(-1) === "") lines.pop();
    const starts = new Map();
    const motions = ctx.outcome.geometry?.motions ?? [];
    let previousEnd = 0;
    for (let i = 0; i < motions.length; i++) {
      const m = motions[i];
      if (!m.operationId || (i > 0 && motions[i - 1].operationId === m.operationId)) continue;
      let line = m.ncLine;
      for (let n = m.ncLine - 1; n > previousEnd; n--) if (/^T\d+\s*$/.test(lines[n - 1])) { line = n; break; }
      starts.set(line, m.operationId);
      const last = motions.findLastIndex((x) => x.operationId === m.operationId);
      previousEnd = motions[last]?.ncLine ?? m.ncLine;
    }
    const rows = [], rowOfLine = new Map();
    lines.forEach((text, i) => {
      if (starts.has(i + 1)) rows.push({ sec: starts.get(i + 1) });
      rowOfLine.set(i + 1, rows.length);
      rows.push({ n: i + 1, text });
    });
    return { rows, rowOfLine };
  }
  const escapeText = (t) => String(t).replace(/[&<>]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;" })[c]);
  function paintNc(scrollToCurrent) {
    const scroller = $("insp").querySelector("[data-nc]");
    if (!scroller || !nc?.rows.length) return;
    const ctx = context();
    const line = ctx.pose?.ncLine ?? null;
    const curRow = nc.rowOfLine.get(line);
    if (scrollToCurrent && curRow != null) {
      const top = curRow * 20, h = scroller.clientHeight;
      if (top < scroller.scrollTop + 40 || top > scroller.scrollTop + h - 60) scroller.scrollTop = Math.max(0, top - h / 3);
    }
    const first = Math.max(0, Math.floor(scroller.scrollTop / 20) - 10);
    const last = Math.min(nc.rows.length, Math.ceil((scroller.scrollTop + scroller.clientHeight) / 20) + 10);
    const doc = session.document;
    const out = [];
    for (let i = first; i < last; i++) {
      const row = nc.rows[i];
      if (row.sec) {
        const op = doc.operations.find((o) => o.id === row.sec);
        out.push(`<div class="nc-line sec" style="top:${i * 20}px"><span class="sw" style="background:${hexColor(ctx.hues.get(row.sec) ?? 0x5b6b80)}"></span>${escapeText(op ? `${doc.operations.indexOf(op) + 1} · ${opTitle(doc, op, session.outcome?.result)}` : "Operation")}</div>`);
        continue;
      }
      const t = row.text;
      const cls = /^G0(\s|$)/.test(t) ? "rapid" : /^[(%MTS]|^G(?:17|18|19|2[01]|4\d|5\d|6\d|80|9\d)\b/.test(t) ? "meta" : "";
      out.push(`<div class="nc-line ${cls}${row.n === line ? " cur" : ""}" data-line="${row.n}" style="top:${i * 20}px"><span class="ln">${row.n}</span><span class="tx">${escapeText(t)}</span></div>`);
    }
    scroller.querySelector("[data-nc-inner]").innerHTML = out.join("");
  }

  // ---------------------------------------------------------------- the authoritative cursor
  function setCursor(cursor, { fromNc = false } = {}) {
    let ctx = context();
    if (!ctx.tl) return;
    // Retiring a diagnostic removes its label AND its trial geometry at once, even for a
    // same-operation scrub or drag where no full render follows.
    if (state.diagnostic) { state.diagnostic = null; stockOwner = null; viewport?.setDiagnostic(null); renderOverlay(); }
    state.cursor = ctx.source.clamp(cursor);
    ctx = context();
    // Selection follows the operation under the playhead (a click holds until the next move).
    let selectionMoved = false;
    if (state.workspace !== "features" && ctx.curOpId && !(state.selection?.kind === "operation" && state.selection.id === ctx.curOpId)) {
      state.selection = { kind: "operation", id: ctx.curOpId };
      state.noteFocus = null;
      selectionMoved = true;
      ctx = context();
    }
    scrubber.update(ctx.source.valueAt(ctx.basis, ctx.cursor), nowInfo(ctx));
    syncPose(ctx);
    const side = $("side");
    if (selectionMoved || side.dataset.curOp !== String(ctx.curOpId)) {
      side.dataset.curOp = String(ctx.curOpId);
      render(side, sidePanel(ctx));
      if (state.workspace !== "program") renderInspector(ctx);
      scrubber.setModel(scrubModel(ctx));
      syncViewport(ctx);
    } else if (state.workspace === "toolpaths") {
      const bar = side.querySelector(`[data-id="${CSS.escape(String(ctx.curOpId))}"] .op-progress > i`);
      if (bar && ctx.opProgress != null) bar.style.width = `${(ctx.opProgress * 100).toFixed(1)}%`;
    }
    if (state.workspace === "program") paintNc(!fromNc);
    requestStock(ctx);
  }
  const positionOf = (cursor) => cursor.completed + cursor.fraction;
  function transport(name) {
    const ctx = context();
    if (!ctx.tl) return;
    if (name === "play") { togglePlay(); return; }
    pause();
    const source = ctx.source;
    const p = positionOf(ctx.cursor);
    if (name === "start") setCursor(source.cursorAt(ctx.basis, 0));
    else if (name === "end") setCursor(source.end());
    else if (name === "next") setCursor({ completed: Math.floor(p + 1e-9) + 1, fraction: 0 });
    else if (name === "prev") setCursor({ completed: Math.max(Math.ceil(p - 1e-9) - 1, 0), fraction: 0 });
    else if (name === "nextOp" || name === "prevOp") {
      const bands = ctx.tl.bands;
      const k = ctx.cursor.completed - (source.first ?? 0);
      const here = bands.findIndex((b) => k >= b.start && k < b.end);
      const startOfHere = here >= 0 ? positionOf(source.opStart(bands[here].opId) ?? { completed: 0, fraction: 0 }) : 0;
      const target = name === "nextOp" ? bands[here + 1] : (p - startOfHere > 0.5 ? bands[here] : bands[here - 1]);
      const cursor = target ? source.opStart(target.opId) : null;
      if (cursor) setCursor(cursor);
    }
    invalidate();
  }

  // ---------------------------------------------------------------- playback (one RAF loop)
  let raf = 0, lastFrame = 0;
  function play() {
    const ctx = context();
    if (!ctx.tl || state.playing) return;
    if (positionOf(ctx.cursor) >= positionOf(ctx.source.end()) - 1e-9) setCursor(ctx.source.cursorAt(ctx.basis, 0));
    state.playing = true;
    lastFrame = performance.now();
    raf = requestAnimationFrame(tick);
    scrubber.setModel(scrubModel(context()));
  }
  function pause() {
    if (!state.playing) return;
    state.playing = false;
    if (raf) globalThis.cancelAnimationFrame?.(raf);
    raf = 0;
    scrubber.setModel(scrubModel(context()));
    invalidate();
  }
  function togglePlay() { if (state.playing) pause(); else play(); }
  function tick(now) {
    raf = 0;
    if (!state.playing) return;
    const dt = Math.min(Math.max((now - lastFrame) / 1000, 0), 0.1);
    lastFrame = now;
    const ctx = context();
    if (!ctx.tl) { pause(); return; }
    const value = ctx.source.valueAt(ctx.basis, ctx.cursor) + dt * state.speed;
    if (value >= ctx.tl.total[ctx.basis]) { setCursor(ctx.source.end()); pause(); return; }
    setCursor(ctx.source.cursorAt(ctx.basis, value));
    raf = requestAnimationFrame(tick);
  }

  // ---------------------------------------------------------------- selection & workspace
  function select(next, { jump = false } = {}) {
    state.selection = next;
    if (jump && next?.kind === "operation") {
      const ctx = context();
      const band = ctx.tl?.bands.find((b) => b.opId === next.id);
      const k = ctx.cursor.completed - (ctx.source?.first ?? 0);
      if (band && !(k >= band.start && k < band.end)) {
        const cursor = ctx.source.opStart(next.id);
        if (cursor) { pause(); setCursor(cursor); }
      }
    }
    invalidate();
  }
  function setWorkspace(ws) {
    if (state.workspace === ws) return;
    state.workspace = ws;
    state.pop = null;
    state.tip = null;
    invalidate();
  }
  function focusWitness(opId) {
    const points = context().witnessFor(opId);
    if (points?.length && viewport) viewport.focus(points[0].point, 0.4);
  }
  // Timeline markers: notes open the operation's setup notes; refusals show the refused targets;
  // native diagnostics seek their reconstructible stock state and centre their witness.
  function openMarker(marker) {
    if (marker?.event) {
      const event = simulationEvents(context().events).find((e) => e.id === marker.event);
      if (event) openDiagnostic(event);
      return;
    }
    if (!marker?.opId) return;
    if (state.workspace === "program" && marker.tone === "note") setWorkspace("toolpaths");
    select({ kind: "operation", id: marker.opId }, { jump: marker.stub == null });
    if (marker.tone === "note") state.noteFocus = marker.opId;
    if (marker.witness) focusWitness(marker.opId);
    invalidate();
  }
  // A native diagnostic is a rejected TRIAL motion: absent from retained frames and from the NC.
  // The committed playhead and stock go to its pre-event state {beforeCompleted, 0} only (the
  // witness fraction is within the trial curve, never a retained cursor); the trial curve, its
  // witness and the trial tool pose are a separate overlay. No trial removal or time is claimed.
  function openDiagnostic(event) {
    const ctx = context();
    const cursor = event.reconstructible && event.beforeCompleted != null ? { completed: event.beforeCompleted, fraction: 0 } : null;
    pause();
    if (cursor && ctx.tl) setCursor(cursor);
    state.diagnostic = { id: event.id, cursor };
    if (event.opId && ctx.opsById.has(event.opId)) state.selection = { kind: "operation", id: event.opId };
    const transform = ctx.simulation?.setupTransform;
    if (event.witnesses.length && viewport && transform) viewport.focus(setupToModel(transform, event.witnesses[0]), 0.4);
    stockOwner = null;
    requestStock();
    invalidate();
  }
  function diagnosticOverlay(ctx) {
    const event = state.diagnostic && simulationEvents(ctx.events).find((e) => e.id === state.diagnostic.id);
    const transform = ctx.simulation?.setupTransform;
    if (!event || !transform) return null;
    const toModel = (p) => setupToModel(transform, p);
    let curve = [];
    if (event.curve) {
      try { for (let i = 0; i <= 48; i++) curve.push(toModel(nativeCurvePosition(event.curve, i / 48))); }
      catch { curve = [event.curve.start, event.curve.end].filter(Array.isArray).map(toModel); }
    }
    const assembly = ctx.simulation.toolAssemblies?.find((a) => a.id === event.toolId) ?? null;
    return { curve, witnesses: event.witnesses.map(toModel), tone: event.tone,
      pose: event.witnesses[0] && assembly ? { point: toModel(event.witnesses[0]), assembly } : null, transform };
  }
  function showNote(opId) {
    setWorkspace("toolpaths");
    state.pop = null;
    select({ kind: "operation", id: opId }, { jump: true });
    state.noteFocus = opId;
    invalidate();
  }

  // ---------------------------------------------------------------- actions
  async function act(name, el) {
    try {
      if (name === "undo") session.undo();
      else if (name === "redo") session.redo();
      else if (name === "save") { const saved = session.save(); state.pop = null; toast(saved.ok ? "Saved in this browser." : saved.reason); }
      else if (name === "reopen") { if (!session.reopenSaved()) toast("Nothing saved in this browser."); state.pop = null; }
      else if (name === "revert") { session.revert(); state.pop = null; resetCursor(); }
      else if (name === "generate") { state.pop = null; pause(); invalidate(); const run = await session.generate(); if (run.status === "accepted") resetCursor(); else if (run.status === "busy") toast(run.reason); }
      else if (name === "cancel") session.cancel();
      else if (name === "cancel-correction") session.cancelCorrection();
      else if (name === "dev") state.dev = !state.dev;
      else if (name === "toggle-show") state.showOpen = !state.showOpen;
      else if (name === "include") { const op = session.document.operations.find((o) => o.id === el?.dataset.id); if (op) session.setEnabled(op.id, !op.enabled); }
      else if (name === "reset-tool") session.resetTool(el.dataset.id);
      else if (name === "jump-op") select({ kind: "operation", id: el.dataset.id }, { jump: true });
      else if (name === "isolate") state.isolate = !state.isolate;
      else if (name === "show-witness") focusWitness(el.dataset.id);
      else if (name === "close-diagnostic") { state.diagnostic = null; stockOwner = null; requestStock(); }
      else if (name === "first-diagnostic") { const first = simulationEvents(context().events)[0]; if (first) openDiagnostic(first); }
      else if (name === "download") await download();
    } catch (error) {
      console.error(error);
      toast(error.message);
    }
    invalidate();
  }
  async function download() {
    const bundle = await session.exportBundle();
    const blob = new Blob([bundle.bytes], { type: bundle.mimeType });
    const a = document.createElement("a");
    a.href = URL.createObjectURL(blob);
    a.download = bundle.filename;
    a.click();
    setTimeout(() => URL.revokeObjectURL(a.href), 2000);
    toast("Download started.");
  }
  function toast(text) {
    const el = document.createElement("div");
    el.className = "pop";
    el.setAttribute("role", "status");
    el.style.cssText = "position:fixed;z-index:30;left:50%;bottom:44px;transform:translateX(-50%);min-width:0;padding:8px 12px";
    el.textContent = text;
    document.body.appendChild(el);
    setTimeout(() => el.remove(), 2600);
  }

  const teardown = [];
  const listen = (type, fn) => { document.addEventListener(type, fn); teardown.push(() => document.removeEventListener(type, fn)); };
  listen("click", (event) => {
    const t = event.target;
    if (t.closest("#dock")) return; // the timeline handles its own controls
    const popTrigger = t.closest("[data-pop]");
    if (popTrigger) { state.pop = state.pop === popTrigger.dataset.pop ? null : popTrigger.dataset.pop; invalidate(); return; }
    if (state.pop && !t.closest(".pop")) { state.pop = null; invalidate(); }
    const ws = t.closest("[data-ws]");
    if (ws) { setWorkspace(ws.dataset.ws); return; }
    const note = t.closest("[data-note-op]");
    if (note) { showNote(note.dataset.noteOp); return; }
    const sim = t.closest("[data-event]");
    if (sim) { state.pop = null; openMarker({ event: sim.dataset.event, cursor: sim.dataset.completed ? { completed: Number(sim.dataset.completed), fraction: 0 } : null }); return; }
    const scenario = t.closest("[data-scenario]");
    if (scenario) { pause(); session.useScenario(scenario.dataset.scenario); state.pop = null; state.selection = null; resetCursor(); invalidate(); return; }
    const goto = t.closest("[data-goto]");
    if (goto) { setWorkspace(goto.dataset.goto); state.pop = null; }
    const view = t.closest("[data-view]");
    if (view && viewport) { if (view.dataset.view !== "fit") viewName = view.dataset.view; viewport.view(viewName); return; }
    const layer = t.closest("[data-layer]");
    if (layer) { if (!layer.disabled) { state.layers[layer.dataset.layer] = !state.layers[layer.dataset.layer]; invalidate(); } return; }
    const filter = t.closest("[data-filter]");
    if (filter) { state.featureFilter = filter.dataset.filter; invalidate(); return; }
    const actEl = t.closest("[data-act]");
    if (actEl && actEl.tagName !== "SELECT") { event.preventDefault(); act(actEl.dataset.act, actEl); return; }
    const line = t.closest("[data-line]");
    if (line) { seekLine(Number(line.dataset.line)); return; }
    const selEl = t.closest("[data-select]");
    if (selEl && !t.closest("select")) select({ kind: selEl.dataset.select, id: selEl.dataset.id }, { jump: selEl.dataset.select === "operation" });
  });
  listen("keydown", (event) => {
    const row = event.target.closest?.(".op-row[data-select]");
    if (row && (event.key === "Enter" || event.key === " ") && event.target === row) { event.preventDefault(); select({ kind: "operation", id: row.dataset.id }, { jump: true }); return; }
    const typing = event.target.closest?.("input, select, textarea");
    const mod = event.metaKey || event.ctrlKey;
    // Text fields (correction drafts) keep their own undo; project undo is everywhere else.
    if (mod && event.key.toLowerCase() === "z") { if (typing && typing.tagName !== "SELECT") return; event.preventDefault(); if (event.shiftKey) session.redo(); else session.undo(); return; }
    if (mod && event.key.toLowerCase() === "s") { event.preventDefault(); act("save"); return; }
    // The corrections component owns its keys (Escape discards a draft there).
    if (typing || mod || event.altKey || event.target.closest?.("[data-fc-slot]")) return;
    if (["1", "2", "3"].includes(event.key)) { setWorkspace(V.WORKSPACES[Number(event.key) - 1].id); return; }
    if (event.key === " " && !event.target.closest?.("button")) { event.preventDefault(); togglePlay(); return; }
    if (event.key === "ArrowRight" || event.key === "ArrowLeft") { event.preventDefault(); transport(event.key === "ArrowRight" ? (event.shiftKey ? "nextOp" : "next") : (event.shiftKey ? "prevOp" : "prev")); return; }
    if (event.key === "Home") { transport("start"); return; }
    if (event.key === "End") { transport("end"); return; }
    if (event.key.toLowerCase() === "f" && viewport) { viewport.view(viewName); return; }
    if (event.key.toLowerCase() === "g") { act("generate"); return; }
    if (event.key === "Escape") { if (state.pop) state.pop = null; else { state.selection = null; state.noteFocus = null; } invalidate(); }
  });
  listen("change", (event) => {
    const el = event.target;
    if (el.matches?.('select[data-act="tool"]')) {
      try { if (el.value) session.setTool(el.dataset.id, el.value); else session.resetTool(el.dataset.id); }
      catch (error) { toast(error.message); }
    }
  });
  function seekLine(line) {
    const cursor = context().source?.cursorForNcLine(line);
    if (!cursor) return;
    pause();
    setCursor(cursor, { fromNc: true });
    paintNc(false);
  }

  // ---------------------------------------------------------------- viewport picking and hover
  // A feature reached through a mesh-face pick is marked "picked": it is shown, but it never
  // authorizes a correction target (the face-to-feature rows aren't a qualified identity).
  function onPick(hit) {
    if (!hit || hit.kind === "part") { state.selection = null; invalidate(); return; }
    select(hit.kind === "feature" ? { kind: "feature", id: hit.id, picked: true } : { kind: hit.kind, id: hit.id });
  }
  function onHover(hit, event) {
    const next = hit && hit.kind !== "part" ? { kind: hit.kind, id: hit.id } : null;
    const changed = state.hover?.id !== next?.id;
    state.hover = next;
    if (next && event) {
      const rect = $("view").getBoundingClientRect();
      const doc = session.document;
      const label = next.kind === "feature" ? featureTitle(doc.features.find((f) => f.id === next.id) ?? { values: {} }) : doc.setups[0]?.fixtures?.find((f) => f.id === next.id)?.name;
      state.tip = label ? { x: event.clientX - rect.left, y: event.clientY - rect.top, text: label } : null;
    } else state.tip = null;
    const tipEl = $("view-ui").querySelector(".view-tip");
    if (!changed && tipEl && state.tip) { tipEl.style.left = `${state.tip.x}px`; tipEl.style.top = `${state.tip.y}px`; return; }
    if (changed) invalidate();
  }

  function resetCursor() {
    const ctx = context();
    if (!ctx.tl) { state.cursor = { completed: 0, fraction: 0 }; return; }
    const wanted = params.has("t") ? Number(params.get("t")) : 0.36;
    const fraction = Math.min(Math.max(Number.isFinite(wanted) ? wanted : 0.36, 0), 1);
    state.cursor = ctx.source.cursorAt(ctx.basis, fraction * ctx.tl.total[ctx.basis]);
    if (ctx.curOpId === null || state.workspace !== "features") {
      const next = context();
      if (next.curOpId) state.selection = { kind: "operation", id: next.curOpId };
    }
  }

  // A retired or replaced outcome/source (edit, undo, reopen, scenario, generate, archive ready or
  // released) synchronously retires a held drag and its resume latch, and stops playback.
  let shownSource = context().source;
  let shownOutcome = session.outcome;
  let shownSimulation = context().simulation;
  let shownChecking = session.correctionChecking;
  teardown.push(session.subscribe(() => {
    // A correction check reuses the engine worker: playback and any held drag stop first.
    if (session.correctionChecking && !shownChecking) { scrubber.retireDrag(); resumeAfterScrub = false; pause(); }
    shownChecking = session.correctionChecking;
    if (session.outcome !== shownOutcome) {
      shownOutcome = session.outcome;
      if (state.diagnostic) { state.diagnostic = null; viewport?.setDiagnostic(null); }
      stockOwner = null;
      requestStock(); // clears a stale stock layer now, not at the next frame
    } else if (context().simulation !== shownSimulation) {
      // Same result, archive changed (released for a check, timeline ready): stock follows now.
      stockOwner = null;
      requestStock();
    }
    shownSimulation = context().simulation;
    const ctx = context();
    if (ctx.source !== shownSource) {
      const previous = shownSource;
      shownSource = ctx.source;
      scrubber.retireDrag();
      resumeAfterScrub = false;
      pause();
      // The same accepted result moving from posted paths to its native archive keeps the place.
      if (ctx.source && previous && previous.timeline && ctx.outcome && previous.kind !== ctx.source.kind) {
        state.cursor = ctx.source.cursorAt("motion", previous.valueAt("motion", state.cursor));
      }
      if (ctx.source) state.cursor = ctx.source.clamp(state.cursor);
    }
    invalidate();
  }));

  resetCursor();
  renderAll();
  if (params.get("generate") === "1" && session.liveAvailable) act("generate");
  // App/Session replacement: the component releases its listeners and drafts; nothing renders after.
  const dispose = () => {
    pause(); scrubber.retireDrag(); disposed = true;
    for (const undo of teardown.splice(0)) undo();
    corrections.dispose(); slot.remove();
  };
  return { state, invalidate, onPick, onHover, session, act, select, setWorkspace, transport, setCursor, togglePlay, play, pause, renderAll, context, scrubber, corrections, slot, dispose };
}
