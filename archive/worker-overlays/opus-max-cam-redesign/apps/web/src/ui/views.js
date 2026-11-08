// Render functions over one context (see app.js `context()`). No state lives here.
import { html, raw } from "./dom.js";
import { icon } from "./icons.js";
import {
  fmt, fmtInt, fmtDuration, signed, val, originOf, toolLabel, toolName, toolShort, toolById, toolTag, toolsForKind,
  opKind, opTitle, opSubtitle, opTool, kindName, featureTitle, featureLocation, featureStatus, isRelationFeature, regionTitle, stockOf,
} from "../model/labels.js";
import { outcomeStatus, readiness, resultSummary, COVERAGE_SCOPE, roundForDisplay, sentence, simulationEvents } from "../model/checks.js";

export const WORKSPACES = [
  { id: "features", label: "Features", n: 1 },
  { id: "toolpaths", label: "Toolpaths", n: 2 },
  { id: "program", label: "Program", n: 3 },
];
const hex = (value) => `#${(value >>> 0).toString(16).padStart(6, "0")}`;
const kindIcon = (kind) => ({ facing: "face", roughing: "rough", holes: "drill", pocket: "rough", contour: "rough" })[kind] ?? "toolpaths";
const isSel = (ctx, kind, id) => ctx.st.selection?.kind === kind && ctx.st.selection.id === id;
const sel = (kind, id) => raw(` data-select="${kind}" data-id="${id}"`);
const statusTag = (status) => (status ? html`<span class="tag ${status.tone === "ok" ? "" : status.tone}">${status.text}</span>` : "");

// ---------------------------------------------------------------- header

export function header(ctx) {
  const { s, st } = ctx;
  const counts = ctx.problemCounts;
  const save = s.dirty
    ? html`<span class="save-state"><span class="dot"></span>Unsaved changes</span>`
    : html`<span class="save-state">${s.savedAt ? `Saved ${new Date(s.savedAt).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })}` : "No changes"}</span>`;
  return html`
    <div class="hdr-left">
      <div class="brand"><span class="brand-mark">${icon("mark")}</span>Chipwise</div>
      <span class="hdr-sep"></span>
      <button class="project-btn" data-pop="project" aria-haspopup="menu">
        <span class="project-name ellipsis">${s.sample.name}</span>
        ${s.mode === "recorded"
          ? html`<span class="tag accent" title="Real engine output recorded for this sample; not generated in this session">${s.scenario.id === "sample" ? "Recorded sample" : `Recorded · ${s.scenario.label}`}</span>`
          : html`<span class="tag" title="${s.sample.description}">Sample part</span>`}
        ${icon("chevronDown", "sm")}
      </button>
      ${save}
    </div>
    <nav class="tabs" role="tablist" aria-label="Workspaces">
      ${WORKSPACES.map((w) => html`<button class="tab" role="tab" data-ws="${w.id}" aria-selected="${st.workspace === w.id}" title="${w.label} (${w.n})">
        <span class="step">${w.n}</span>${w.label}${counts[w.id]?.n ? html`<span class="count ${counts[w.id].bad ? "bad" : ""}">${counts[w.id].n}</span>` : ""}</button>`)}
    </nav>
    <div class="hdr-right">
      <button class="icon-btn" data-act="undo" title="Undo (⌘Z)" aria-label="Undo" ${s.store.canUndo ? "" : "disabled"}>${icon("undo")}</button>
      <button class="icon-btn" data-act="redo" title="Redo (⇧⌘Z)" aria-label="Redo" ${s.store.canRedo ? "" : "disabled"}>${icon("redo")}</button>
      <button class="btn" data-act="save" title="Save the project in this browser (⌘S)">${icon("save")}Save</button>
      ${generateButton(ctx)}
    </div>`;
}

function generateButton(ctx) {
  const { s } = ctx;
  if (s.pending) {
    return html`<button class="btn" data-act="cancel" title="Cancel the running generation">${icon("refresh", "spin")}Generating… <span class="muted">Cancel</span></button>`;
  }
  // A correction's native check uses the same engine worker; Generate waits for it.
  if (s.correctionChecking) {
    return html`<button class="btn" data-act="cancel-correction" title="Cancel the correction's native check. Nothing is saved; the displayed result stays.">${icon("refresh", "spin")}Checking correction… <span class="muted">Cancel</span></button>`;
  }
  if (s.correction) return html`<button class="btn" disabled title="A correction is being applied">${icon("refresh", "spin")}Applying correction…</button>`;
  if (!s.liveAvailable) return html`<button class="btn primary" disabled title="This preview has no engine build; it shows the recorded result only">Generate</button>`;
  const label = { stale: "Regenerate", failed: "Retry", never: "Generate toolpaths", recorded: "Generate", current: "Up to date" }[s.freshness];
  const title = { stale: "Your edits aren't in the displayed toolpaths. Run the engine for the current project (G)", failed: "Run the engine again (G)",
    never: "Run the engine for the current project (G)", recorded: "Run the real engine in this browser; replaces the recorded result with one generated now (G)",
    current: "Toolpaths were generated for the current project revision" }[s.freshness];
  if (s.freshness === "current") {
    // Current revision, but a refused or partial result is never shown as a green success.
    const summary = resultSummary(ctx.result);
    if (summary && summary.kind !== "complete") {
      return html`<button class="btn state ${summary.tone}" disabled title="Generated for the current revision, but not complete: ${summary.text}. Change the project to address it, then generate.">${icon(summary.tone === "bad" ? "stop" : "alert")}${summary.kind === "refused" ? "Current · refused" : "Current · partial"}</button>`;
    }
    return html`<button class="btn state" disabled title="${title}">${icon("check")}${label}</button>`;
  }
  return html`<button class="btn ${s.freshness === "recorded" ? "" : "primary"}" data-act="generate" title="${title}">${icon("refresh")}${label}</button>`;
}

// ---------------------------------------------------------------- status bar

export function statusBar(ctx) {
  const { s, st } = ctx;
  const source = s.pending
    ? html`<span class="item"><span class="dot busy"></span>Generating${ctx.s.progress?.stage ? ` · ${String(ctx.s.progress.stage).replace(/_/g, " ")}` : "…"}</span>`
    : s.correctionChecking ? html`<span class="item"><span class="dot busy"></span>Checking a correction (ordered setup prefix, not export)</span>`
      : html`<span class="item"><span class="dot ${s.liveAvailable ? "ok" : ""}"></span>${s.liveAvailable ? "Engine ready" : "No engine in this preview"}</span>`;
  const summary = resultSummary(ctx.result);
  const incomplete = summary && summary.kind !== "complete" ? summary : null;
  const fresh = s.failure && s.freshness === "recorded" ? "Generation failed; recorded toolpaths shown" : {
    recorded: s.mode === "recorded" ? html`<span title="Real engine output recorded ${new Date(s.recording.recordedAt).toLocaleString()} for exactly this project content; not generated in this session">Toolpaths match this project${incomplete ? ` · ${incomplete.text}` : ""}</span>` : "",
    current: `Toolpaths: current for revision ${s.store.revision}${incomplete ? ` · ${incomplete.text}` : ""}`,
    stale: s.lastRetirement === "cancel" ? "Toolpaths: cancelled, generate again" : "Toolpaths: out of date",
    pending: "Toolpaths: generating",
    failed: "Toolpaths: generation failed",
    never: "Toolpaths: not generated",
  }[s.freshness];
  const n = ctx.problems.length;
  const bad = ctx.problems.some((p) => p.tone === "bad");
  const notes = ctx.setupNotes.length;
  return html`
    ${source}
    <span class="item"><span class="dot ${s.freshness === "stale" ? "warn" : s.freshness === "failed" ? "bad" : incomplete && ["current", "recorded"].includes(s.freshness) ? incomplete.tone : ""}"></span>${fresh}</span>
    <button class="btn" data-pop="issues" aria-haspopup="dialog">${n ? html`<span class="dot ${bad ? "bad" : "warn"}"></span>${n} ${n === 1 ? "issue" : "issues"}` : html`${icon("check", "xs")} No issues`}</button>
    ${notes ? html`<button class="btn note-chip" data-pop="issues" aria-haspopup="dialog" title="Engine advice to act on before running">${icon("info", "xs")} ${notes} setup ${notes === 1 ? "note" : "notes"}</button>` : ""}
    <span class="spacer"></span>
    <span class="item">Model mm · ${ctx.setup ? `setup ${val(ctx.setup, "name") ?? ""}` : ""}</span>
    <button class="btn" data-act="dev" aria-pressed="${st.dev}" title="Engine provenance, stamps and fingerprints">${icon("terminal", "xs")} Developer</button>`;
}

// ---------------------------------------------------------------- view overlay

export function viewOverlay(ctx) {
  const { st, s } = ctx;
  const parts = [];
  parts.push(html`<div class="vtools" role="toolbar" aria-label="View">
    <button class="icon-btn" data-view="iso" title="Isometric">${icon("iso")}</button>
    <button class="icon-btn" data-view="top" title="Top">T</button>
    <button class="icon-btn" data-view="front" title="Front">F</button>
    <button class="icon-btn" data-view="right" title="Right">R</button>
    <span class="sep"></span>
    <button class="icon-btn" data-view="fit" title="Fit (F)">${icon("fit")}</button>
  </div>`);
  if (st.workspace !== "features") parts.push(showCard(ctx));
  if (s.freshness === "stale" && st.workspace !== "features") {
    parts.push(html`<div class="view-notice">${icon("alert")}<span>${s.lastRetirement === "cancel" ? "Generation was cancelled. No toolpaths are current." : "Toolpaths are hidden until you generate for your edits."}</span>
      ${s.liveAvailable ? html`<button class="btn sm primary" data-act="generate">Regenerate</button>` : ""}</div>`);
  }
  if (st.diagnostic && st.workspace !== "features") {
    parts.push(html`<div class="view-notice diag">${icon("alert")}<span>Rejected trial motion, shown for diagnosis. It isn't in the program or the retained timeline;
      ${st.diagnostic.cursor ? "the stock shown is from before it." : "its stock state isn't reconstructible."}</span><button class="btn sm" data-act="close-diagnostic">Close</button></div>`);
    // Without a playable timeline there is no legend, so the stock status is shown here.
    if (!ctx.tl && st.diagnostic.cursor) parts.push(html`<div class="view-legend">${stockChip(ctx)}</div>`);
  }
  if (ctx.outcome?.error && !(ctx.showingResult && ctx.result && !(ctx.result.programs ?? []).length)) parts.push(html`<div class="view-notice">${icon("alert")}<span>Posted paths can't be drawn: ${ctx.outcome.error.message}</span></div>`);
  if (st.workspace !== "features" && ctx.tl) {
    const native = ctx.source?.kind === "native";
    parts.push(html`<div class="view-legend"><span><i style="border-color:${hex(ctx.hues.get(ctx.curOpId) ?? 0x3c6fd9)}"></i>Feed</span><span><i class="dash" style="border-color:#e0663f"></i>Rapid</span>
      ${native ? stockChip(ctx) : html`<span class="muted">Tool shown at the posted tip</span>`}</div>`);
  }
  parts.push(html`<div class="view-hint">Drag to orbit · right-drag to pan · scroll to zoom</div>`);
  if (ctx.tip) parts.push(html`<div class="view-tip" style="left:${ctx.tip.x}px;top:${ctx.tip.y}px">${ctx.tip.text}</div>`);
  return parts;
}

// The remaining-stock layer's state: the native snapshot's own cursor (it may lag the playhead).
// A ready snapshot is at exactly the playhead's native cursor, so it says so; the exact cursor is
// in its details. Only a real lag names a different position.
function stockChip(ctx) {
  const v = ctx.stock;
  if (!ctx.st.layers.remaining) return html`<span class="muted">Remaining stock hidden</span>`;
  if (!v || v.status === "pending") return html`<span class="muted">Remaining stock: loading…</span>`;
  if (v.status === "unavailable") return html`<span class="muted" title="${v.reason ?? ""}">Remaining stock unavailable</span>`;
  const at = v.cursor ? `motion ${fmtInt(v.cursor.completed - (ctx.source?.first ?? 0))}${v.cursor.fraction ? ` + ${fmt(v.cursor.fraction, 2)}` : ""}` : "";
  const exact = v.cursor ? `native cursor: completed ${v.cursor.completed}, fraction ${v.cursor.fraction}` : "";
  if (ctx.st.diagnostic) {
    return v.status === "lagging"
      ? html`<span class="stock-chip lag">Stock before the trial · updating</span>`
      : html`<span class="stock-chip" title="Native stock at the pre-event cursor (${exact}); the rejected trial removed nothing">Stock before the trial · after ${at}</span>`;
  }
  return v.status === "lagging"
    ? html`<span class="stock-chip lag" title="The engine is still computing the playhead's stock; this is the last stock it returned (${exact})">Stock shown at ${at} · updating</span>`
    : html`<span class="stock-chip" title="Matches the playhead exactly (${exact}). Conservative height field from the engine's retained simulation; overhangs and cavities aren't resolved.">Simulated stock · at the playhead</span>`;
}

// Why remaining stock can't be shown, from the displayed outcome itself.
function remainingReason(ctx) {
  const sim = ctx.outcome?.simulation;
  if (ctx.outcome?.origin === "recorded") return "The recorded result has no stock simulation. Generate to simulate stock with the engine.";
  if (sim?.stock === "unavailable") return `${sim.stockReason ?? "Remaining stock is unavailable."} Generate again to retain a new archive.`;
  if (ctx.source?.kind === "native" || (sim?.taskId && ctx.st.diagnostic)) return null;
  if (sim?.status === "loading") return "Loading the engine's simulation archive…";
  if (sim?.reason) return `${sim.reason} Generate again to retain a new archive.`;
  return "Generate toolpaths to simulate remaining stock.";
}

const LAYERS = [
  { id: "part", label: "Part", sw: "#c4ccd6" },
  { id: "original", label: "Original stock", sw: "rgba(216,195,157,.6)" },
  { id: "remaining", label: "Remaining stock", sw: "#c9b183" },
  { id: "fixtures", label: "Fixtures", sw: "#5f6873" },
  { id: "tool", label: "Tool", sw: "#c9d0d8" },
  { id: "holder", label: "Holder", sw: "#3a424c" },
  { id: "feed", label: "Feed moves", sw: "#3c6fd9" },
  { id: "rapid", label: "Rapid moves", sw: "repeating-linear-gradient(90deg,#e0663f 0 4px,transparent 4px 7px)" },
  { id: "upcoming", label: "Path ahead", sw: "rgba(60,111,217,.25)" },
];

function showCard(ctx) {
  const { st } = ctx;
  const why = remainingReason(ctx);
  const layers = LAYERS.map((l) => ({ ...l, unavailable: l.id === "remaining" ? why : null }));
  const native = ctx.source?.kind === "native";
  return html`<div class="show-card">
    <button class="show-head" data-act="toggle-show" aria-expanded="${st.showOpen}">${icon("layers", "sm")} Show <span class="muted grow">${st.showOpen ? "" : `${layers.filter((l) => !l.unavailable && st.layers[l.id]).length} layers`}</span>${icon(st.showOpen ? "chevronDown" : "chevronRight", "sm")}</button>
    ${st.showOpen ? html`<ul class="show-list">${layers.map((l) => html`<li><button class="show-item" data-layer="${l.id}" aria-pressed="${!l.unavailable && st.layers[l.id]}" ${l.unavailable ? html`disabled title="${l.unavailable}"` : ""}>
        <span class="eye">${icon(!l.unavailable && st.layers[l.id] ? "eye" : "eyeOff", "sm")}</span><span class="sw" style="background:${l.sw}"></span><span class="label">${l.label}</span>${l.unavailable ? html`<span class="why">Unavailable</span>` : ""}</button></li>`)}</ul>
      ${why ? html`<div class="show-foot">${why}</div>` : ""}
      <div class="show-foot">${native ? "Remaining stock is the engine's conservative height field: solid where material is certain, translucent where it may remain. Overhangs and cavities aren't resolved." : "Paths show where the tool goes, not what's left."} Display only: checks always use every fixture and the whole tool assembly.</div>` : ""}
  </div>`;
}

// ---------------------------------------------------------------- Features workspace

export function featuresSide(ctx) {
  const { doc, st } = ctx;
  const setup = ctx.setup;
  const stock = stockOf(setup);
  const groups = featureGroups(ctx);
  const counts = { all: groups.reduce((a, g) => a + g.items.length, 0), attention: 0, edited: 0 };
  for (const g of groups) for (const f of g.items) {
    if (ctx.featureProblem(f)) counts.attention++;
    if (featureStatus(f).tone === "accent") counts.edited++;
  }
  const filter = st.featureFilter;
  const visible = groups.map((g) => ({ ...g, items: g.items.filter((f) => filter === "all" || (filter === "attention" ? ctx.featureProblem(f) : featureStatus(f).tone === "accent")) })).filter((g) => g.items.length);
  const fixtureRows = (setup?.fixtures ?? []).map((fx) => html`<button class="row" ${sel("setup", fx.id)} aria-selected="${isSel(ctx, "setup", fx.id)}">
      <span class="row-icon">${icon("vise", "sm")}</span><span class="row-main"><div class="row-title">${fx.name}</div><div class="row-sub">${fx.shape.size.map((v) => fmt(v)).join(" × ")} mm box</div></span></button>`);
  return html`
    <div class="panel-head"><h2>Features</h2><span class="muted">${counts.all} recognized · ${doc.source.filename}</span></div>
    <div class="panel-body" data-keep-scroll="features">
      <div class="section">
        <div class="section-title">Setup</div>
        <button class="row" ${sel("setup", "stock")} aria-selected="${isSel(ctx, "setup", "stock")}"><span class="row-icon">${icon("stock", "sm")}</span>
          <span class="row-main"><div class="row-title">Stock</div><div class="row-sub">${stock ? `${[0, 1, 2].map((k) => fmt(stock.max[k] - stock.min[k])).join(" × ")} mm` : "Not declared"}</div></span></button>
        <button class="row" ${sel("setup", "origin")} aria-selected="${isSel(ctx, "setup", "origin")}"><span class="row-icon">${icon("origin", "sm")}</span>
          <span class="row-main"><div class="row-title">Work origin</div><div class="row-sub">Stock top, front-left corner</div></span></button>
        ${fixtureRows}
      </div>
      <div class="section">
        <div class="section-title"><span class="grow">Recognized</span></div>
        <div class="filters" role="group" aria-label="Filter features">
          ${[["all", "All", counts.all], ["attention", "Needs attention", counts.attention], ["edited", "Edited", counts.edited]].map(([id, label, n]) => html`<button class="chip" data-filter="${id}" aria-pressed="${filter === id}">${label} <span class="n">${n}</span></button>`)}
        </div>
        ${visible.length ? visible.map((g) => featureGroup(ctx, g)) : html`<div class="empty">${icon("check")}<h3>Nothing here</h3><div>No features match this filter.</div></div>`}
      </div>
      ${doc.regions.length ? html`<div class="section">
        <div class="section-title">Manual regions</div>
        ${doc.regions.map((r) => html`<button class="row" ${sel("region", r.id)} aria-selected="${isSel(ctx, "region", r.id)}"><span class="row-icon">${icon("rough", "sm")}</span>
          <span class="row-main"><div class="row-title">${regionTitle(doc, r)}</div><div class="row-sub">${regionSub(r)}</div></span></button>`)}
      </div>` : ""}
      <div class="section">
        <button class="row" ${sel("add", "missed")} aria-selected="${isSel(ctx, "add", "missed")}"><span class="row-icon">${icon("plus", "sm")}</span>
          <span class="row-main"><div class="row-title">Missed something?</div><div class="row-sub">Add a hole or a region recognition didn't find</div></span></button>
      </div>
    </div>`;
}

const regionSub = (region) => {
  const def = region.geometry?.definition;
  if (def?.kind !== "polygon") return "Entered by hand";
  const xs = def.outer.map((p) => p[0]), ys = def.outer.map((p) => p[1]);
  return `${def.outer.length} vertices · X${fmt(Math.min(...xs), 1)}–${fmt(Math.max(...xs), 1)} Y${fmt(Math.min(...ys), 1)}–${fmt(Math.max(...ys), 1)}`;
};

export function featureGroups(ctx) {
  const map = new Map();
  for (const f of ctx.doc.features) {
    if (isRelationFeature(f)) continue;
    const key = featureTitle(f);
    if (!map.has(key)) map.set(key, { key, title: key, kind: val(f, "kind"), items: [] });
    map.get(key).items.push(f);
  }
  const groups = [...map.values()];
  for (const g of groups) {
    const pattern = ctx.doc.features.find((p) => isRelationFeature(p) && g.items.length > 1 && g.items.every((f) => (val(p, "record")?.holes ?? []).some((h) => JSON.stringify(h.location) === JSON.stringify(val(f, "record")?.location))));
    g.pattern = pattern ? `${(pattern.geometry?.entityKeys?.[0] ?? "").includes(".grid") ? "Grid" : "Pattern"} of ${g.items.length}` : null;
  }
  return groups.sort((a, b) => b.items.length - a.items.length);
}

function featureRowSub(ctx, f) {
  const loc = featureLocation(f, ctx.setup);
  return loc ? `X${fmt(loc[0], 2)} Y${fmt(loc[1], 2)}` : "No location";
}
function featureEnd(ctx, f) {
  const p = ctx.featureProblem(f);
  if (p) return html`<span class="status-glyph ${p.tone}">${icon(p.tone === "bad" ? "stop" : "alert", "sm")}${p.short}</span>`;
  const ops = ctx.opsForFeature.get(f.id) ?? [];
  const op = ops[0] && ctx.opsById.get(ops[0]);
  if (!op) return "";
  const { tool } = opTool(ctx.doc, op, ctx.result);
  return html`<span class="op-swatch" style="background:${hex(ctx.hues.get(op.id))};width:8px;height:8px;border-radius:2px;align-self:center"></span><span>${tool ? toolShort(tool) : ""}</span>`;
}
function featureGroup(ctx, g) {
  const related = (f) => ctx.relatedFeatures.has(f.id);
  if (g.items.length === 1) {
    const f = g.items[0];
    return html`<button class="row ${related(f) ? "related" : ""} ${ctx.st.hover?.id === f.id ? "hover" : ""}" ${sel("feature", f.id)} aria-selected="${isSel(ctx, "feature", f.id)}">
      <span class="row-icon">${icon("hole", "sm")}</span><span class="row-main"><div class="row-title">${g.title}</div><div class="row-sub">${featureRowSub(ctx, f)}</div></span>
      <span class="row-end">${featureEnd(ctx, f)}</span></button>`;
  }
  const anySelected = g.items.some((f) => isSel(ctx, "feature", f.id));
  return html`<div class="row" style="cursor:default"><span class="row-icon">${icon(g.pattern ? "pattern" : "hole", "sm")}</span>
      <span class="row-main"><div class="row-title">${g.title} <span class="muted">× ${g.items.length}</span></div><div class="row-sub">${g.pattern ?? "Same size"}${anySelected ? "" : ""}</div></span>
      <span class="row-end">${featureEnd(ctx, g.items[0])}</span></div>
    ${g.items.map((f, i) => html`<button class="row child ${related(f) ? "related" : ""} ${ctx.st.hover?.id === f.id ? "hover" : ""}" ${sel("feature", f.id)} aria-selected="${isSel(ctx, "feature", f.id)}">
      <span class="row-main"><div class="row-title">Hole ${i + 1} <span class="muted">· ${featureRowSub(ctx, f)}</span></div></span></button>`)}`;
}

// The corrections component's slot (app.js binds it). Every correction field it offers is in setup
// (work) millimetres. Recognition records positions in MODEL millimetres, so its recognition
// summary shows sizes only; converted setup positions are the host's (Geometry above).
export function correctionsSection(ctx, lead = "") {
  return html`<div class="section"><div class="section-title">Corrections</div>
    ${lead ? html`<p class="para small">${lead}</p>` : ""}
    <p class="para small">Correction fields are in setup (work) millimetres. Recognition records positions in model millimetres, so its summary here shows sizes only. Corrections change machining intent, never the CAD model.</p>
    <div data-fc-slot></div></div>`;
}

export function featureInspector(ctx, f) {
  const loc = featureLocation(f, ctx.setup);
  const manual = f.geometry?.selection === "manual" ? f.geometry.definition ?? {} : null;
  const record = val(f, "record") ?? manual ?? {};
  const depth = val(f, "depth") ?? record.depth ?? (manual && Number.isFinite(manual.top_z - manual.bottom_z) ? manual.top_z - manual.bottom_z : undefined);
  const status = featureStatus(f);
  // A mesh-face pick only proposes a feature; it never authorizes a correction target.
  const picked = ctx.st.selection?.kind === "feature" && ctx.st.selection.id === f.id && ctx.st.selection.picked;
  const ops = (ctx.opsForFeature.get(f.id) ?? []).map((id) => ctx.opsById.get(id)).filter(Boolean);
  const coverage = (ctx.result && ctx.showingResult) ? (ctx.result.coverage ?? []).filter((c) => c.featureId === f.id) : [];
  const problem = ctx.featureProblem(f);
  return html`
    <div class="insp-head">
      <div class="insp-kicker">Feature · ${kindName(val(f, "kind")) === "Holes" ? "Hole" : kindName(val(f, "kind"))}</div>
      <h2 class="insp-title">${featureTitle(f)} ${status.text !== "Detected" ? html`<span class="tag ${status.tone}">${status.text}</span>` : html`<span class="tag">Detected</span>`}</h2>
      <div class="insp-sub">${loc ? `At X ${fmt(loc[0], 2)}, Y ${fmt(loc[1], 2)} in the setup` : ""}</div>
    </div>
    <div class="panel-body" data-keep-scroll="insp">
      ${problem ? html`<div class="notice ${problem.tone}">${icon(problem.tone === "bad" ? "stop" : "alert")}<div><b>${problem.title}</b><div>${problem.text}</div></div></div>` : ""}
      <div class="section"><div class="section-title">Geometry</div>
        <dl class="props">
          <dt>Diameter</dt><dd>${fmt(val(f, "diameter") ?? record.diameter)}<span class="u">mm</span></dd>
          <dt>Depth</dt><dd>${fmt(depth)}<span class="u">mm</span> ${(val(f, "bottom") ?? record.bottom ?? "") === "through" ? html`<span class="muted">· through</span>` : ""}</dd>
          ${loc ? html`<dt>Position</dt><dd>X ${fmt(loc[0], 3)} · Y ${fmt(loc[1], 3)}</dd><dt>Top</dt><dd>Z ${signed(loc[2])}<span class="u">mm</span></dd>` : ""}
          ${manual ? "" : html`<dt>Axis</dt><dd>${Array.isArray(record.axis) && record.axis[2] < 0 ? "Down into the part (−Z)" : JSON.stringify(record.axis ?? "–")}</dd>`}
          ${record.cbore || record.csink || record.spotface ? html`<dt>Counterbore</dt><dd>${record.cbore ? "Yes" : "No"}</dd>` : ""}
        </dl>
        <p class="para small">${manual ? "Entered by you in setup millimetres." : "Recognized values, shown in setup millimetres (recognition records them in model millimetres)."}</p>
      </div>
      <div class="section"><div class="section-title">Machined by</div>
        ${ops.length ? html`<ul class="mini-list">${ops.map((op) => {
          const { tool } = opTool(ctx.doc, op, ctx.result);
          const st = ctx.showingResult ? outcomeStatus(ctx.outcomeOf(op.id)) : null;
          return html`<li class="clickable" data-select="operation" data-id="${op.id}"><span class="op-swatch" style="background:${hex(ctx.hues.get(op.id))}"></span>
            <span class="grow"><div><b>${ctx.opNumber(op.id)}</b> · ${opTitle(ctx.doc, op, ctx.result)}</div><div class="muted">${tool ? toolLabel(tool) : "Engine chooses the tool"}</div></span>${st && st.tone !== "ok" ? statusTag(st) : ""}</li>`;
        })}</ul>` : html`<p class="para">No enabled operation targets this feature.</p>`}
      </div>
      ${coverage.length ? html`<div class="section"><div class="section-title">In the displayed result</div>
        ${coverage.map((c) => html`<p class="para">${outcomeStatus({ status: c.status })?.text ?? c.status}. ${COVERAGE_SCOPE[c.scope] ?? c.scope}.</p>`)}</div>` : ""}
      ${picked ? html`<div class="section"><div class="section-title">Corrections</div>
        <div class="notice">${icon("info")}<div><b>Picked in the view</b><div>A pick on the model's mesh only proposes this feature; it isn't a qualified feature identity. To correct it, select it in the Features list.</div></div></div>
      </div>` : correctionsSection(ctx)}
    </div>`;
}

export function regionInspector(ctx, region) {
  const def = region.geometry?.definition ?? {};
  const ops = ctx.doc.operations.filter((op) => op.regionIds?.includes(region.id));
  return html`
    <div class="insp-head">
      <div class="insp-kicker">Feature · Manual region</div>
      <h2 class="insp-title">${regionTitle(ctx.doc, region)} <span class="tag accent">Added by you</span></h2>
      <div class="insp-sub">${def.kind === "polygon" ? `${def.outer.length} vertices${def.holes?.length ? ` · ${def.holes.length} inner ${def.holes.length === 1 ? "boundary" : "boundaries"}` : ""} in the setup` : "Entered by hand"}</div>
    </div>
    <div class="panel-body" data-keep-scroll="insp">
      <div class="section"><div class="section-title">Machined by</div>
        ${ops.length ? html`<ul class="mini-list">${ops.map((op) => {
          const { tool } = opTool(ctx.doc, op, ctx.result);
          return html`<li class="clickable" data-select="operation" data-id="${op.id}"><span class="op-swatch" style="background:${hex(ctx.hues.get(op.id))}"></span>
            <span class="grow"><div><b>${ctx.opNumber(op.id)}</b> · ${opTitle(ctx.doc, op, ctx.result)}${op.enabled ? "" : html` <span class="muted">· excluded</span>`}</div>
            <div class="muted">${tool ? toolLabel(tool) : val(op, "toolId") ? `${val(op, "toolId")} (not in the library)` : "No saved tool"} · Z ${signed(val(op, "top_z"))} to ${signed(val(op, "floor_z"))}</div></span></li>`;
        })}</ul>` : html`<p class="para">No operation machines this region.</p>`}
      </div>
      ${correctionsSection(ctx)}
    </div>`;
}

// "Missed something?": add-only corrections (a hole or a pocket/contour region).
export function missedInspector(ctx) {
  return html`
    <div class="insp-head">
      <div class="insp-kicker">Features · Missed something?</div>
      <h2 class="insp-title">Add what recognition missed</h2>
      <div class="insp-sub">A hole, or a pocket or contour region, as machining intent</div>
    </div>
    <div class="panel-body" data-keep-scroll="insp">
      ${correctionsSection(ctx, "Each addition gets its own operation in this setup. It's saved as intent; the CAD model isn't changed and nothing is re-recognized.")}
    </div>`;
}

export function setupInspector(ctx, id) {
  const setup = ctx.setup;
  const stock = stockOf(setup);
  if (id === "stock") {
    return html`<div class="insp-head"><div class="insp-kicker">Setup · Stock</div><h2 class="insp-title">Stock</h2><div class="insp-sub">The original block before machining</div></div>
      <div class="panel-body"><div class="section"><dl class="props">
        <dt>Size</dt><dd>${stock ? [0, 1, 2].map((k) => fmt(stock.max[k] - stock.min[k])).join(" × ") : "–"}<span class="u">mm</span></dd>
        <dt>From</dt><dd>${stock ? `X ${fmt(stock.min[0])} Y ${fmt(stock.min[1])} Z ${signed(stock.min[2])}` : "–"}</dd>
        <dt>To</dt><dd>${stock ? `X ${fmt(stock.max[0])} Y ${fmt(stock.max[1])} Z ${signed(stock.max[2])}` : "–"}</dd>
      </dl><p class="para small">${ctx.source?.kind === "native" ? "Remaining stock is shown in Toolpaths from the engine's retained simulation." : "Remaining stock appears in Toolpaths when the engine retains a stock simulation for a generated result."}</p></div></div>`;
  }
  if (id === "origin") {
    return html`<div class="insp-head"><div class="insp-kicker">Setup · Work origin</div><h2 class="insp-title">Work origin</h2><div class="insp-sub">G54 zero for the program</div></div>
      <div class="panel-body"><div class="section"><dl class="props">
        <dt>Zero at</dt><dd>Stock top, front-left corner</dd>
        <dt>In the model</dt><dd>${setup.frame.origin.map((v) => signed(v, 2)).join(", ")}<span class="u">mm</span></dd>
        <dt>Axes</dt><dd>Aligned with the model</dd>
      </dl></div></div>`;
  }
  const fx = setup?.fixtures?.find((f) => f.id === id);
  if (!fx) return emptyInspector("Nothing selected");
  const top = fx.frame.origin[2] + fx.shape.size[2] / 2;
  return html`<div class="insp-head"><div class="insp-kicker">Setup · Fixture</div><h2 class="insp-title">${fx.name}</h2><div class="insp-sub">${fx.role === "jaw" ? "Vise jaw" : "Vise body"} · modeled as a box</div></div>
    <div class="panel-body"><div class="section"><dl class="props">
      <dt>Size</dt><dd>${fx.shape.size.map((v) => fmt(v)).join(" × ")}<span class="u">mm</span></dd>
      <dt>Centre</dt><dd>X ${fmt(fx.frame.origin[0])} Y ${fmt(fx.frame.origin[1])} Z ${signed(fx.frame.origin[2])}</dd>
      <dt>Top at</dt><dd>Z ${signed(top)}<span class="u">mm</span></dd>
    </dl>
    <p class="para small">The engine checks every posted motion of the whole tool assembly against this box. Screws, handle and clamping force aren't modeled.</p></div></div>`;
}

// ---------------------------------------------------------------- Toolpaths workspace

export function toolpathsSide(ctx) {
  const ops = ctx.doc.operations;
  const total = ctx.tl ? (ctx.basis === "time" ? fmtDuration(ctx.tl.total.time) : `${fmtInt(ctx.tl.total.motion)} motions`) : null;
  return html`
    <div class="panel-head"><h2>Operations</h2><span class="muted">${ops.length} in program order${total ? ` · ${total}${ctx.basis === "time" ? " nominal" : ""}` : ""}</span></div>
    <div class="panel-body" data-keep-scroll="ops">
      ${ctx.s.freshness === "stale" ? html`<div class="notice warn">${icon("alert")}<div>${ctx.s.lastRetirement === "cancel" ? html`<b>Generation was cancelled.</b> No toolpaths are current.` : html`<b>Toolpaths are out of date.</b> Your edits aren't in the displayed result.`}
        ${ctx.s.liveAvailable ? html`<div class="actions"><button class="btn sm primary" data-act="generate">Regenerate</button></div>` : ""}</div></div>` : ""}
      ${ctx.s.failure ? html`<div class="notice bad">${icon("stop")}<div><b>Generation failed.</b> ${ctx.s.failure.message ?? ""}${ctx.s.freshness === "recorded" ? " The recorded toolpaths are still shown; they match this project." : ""}</div></div>` : ""}
      <div class="section" style="padding-top:2px">${ops.map((op, i) => opRow(ctx, op, i))}</div>
    </div>`;
}

function opRow(ctx, op, i) {
  const { tool, origin, id: toolId } = opTool(ctx.doc, op, ctx.result);
  const outcome = ctx.showingResult ? ctx.outcomeOf(op.id) : null;
  const st = outcomeStatus(outcome);
  const timing = ctx.opTiming.get(op.id);
  const playing = ctx.curOpId === op.id && ctx.tl;
  const progress = playing ? ctx.opProgress : null;
  const related = ctx.relatedOps.has(op.id);
  return html`<div class="row op-row ${op.enabled ? "" : "off"} ${related ? "related" : ""} ${playing ? "current" : ""}" role="button" tabindex="0" ${sel("operation", op.id)} aria-selected="${isSel(ctx, "operation", op.id)}" ${playing ? raw(' aria-current="step"') : ""}>
    <span class="op-num">${i + 1}</span>
    <span class="op-swatch" style="background:${op.enabled ? hex(ctx.hues.get(op.id)) : "var(--line-2)"}"></span>
    <span class="row-main">
      <div class="row-title">${opTitle(ctx.doc, op, ctx.result)}</div>
      <div class="row-sub">${op.enabled ? opSubtitle(op) : "Excluded from the program"}</div>
      ${progress != null ? html`<div class="op-progress"><i style="width:${(progress * 100).toFixed(1)}%;background:${hex(ctx.hues.get(op.id))}"></i></div>` : ""}
    </span>
    <span class="row-end" style="flex-direction:column;align-items:flex-end;gap:4px">
      <span style="display:flex;gap:6px;align-items:center">${playing ? html`<span class="playing-glyph" title="Playhead is in this operation">${icon("play", "xs")}</span>` : ""}<span class="tool-chip ${origin === "user" ? "user" : ""}" title="${tool ? toolLabel(tool) : toolId ? `${toolId} (not in the library)` : "Engine chooses"}${origin === "user" ? " · your choice" : origin === "engine" ? " · engine choice" : ""}">${tool ? toolShort(tool) : toolId ?? "Auto"}</span></span>
      ${st && st.tone !== "ok" ? html`<span class="status-glyph ${st.tone}">${icon(st.tone === "bad" ? "stop" : "alert", "xs")}${st.text}</span>`
        : timing && op.enabled ? html`<span class="num">${ctx.basis === "time" ? fmtDuration(timing.seconds) : `${fmtInt(timing.motions)} mv`}</span>` : ""}
    </span>
    <button class="include" data-act="include" data-id="${op.id}" aria-pressed="${op.enabled}" title="${op.enabled ? "Exclude from the program" : "Include in the program"}" aria-label="${op.enabled ? "Exclude" : "Include"}">${icon(op.enabled ? "eye" : "eyeOff", "sm")}</button>
  </div>`;
}

export function operationInspector(ctx, op) {
  const kind = opKind(op);
  const { tool, origin, id: toolId } = opTool(ctx.doc, op, ctx.result);
  const own = val(op, "toolId");
  const autoTool = op.values.toolId?.auto ?? null;
  const tools = toolsForKind(ctx.doc, kind);
  const outcome = ctx.showingResult ? ctx.outcomeOf(op.id) : null;
  const st = outcomeStatus(outcome);
  const timing = ctx.opTiming.get(op.id);
  const cut = ctx.showingResult ? ctx.result?.cuttingData?.find((c) => c.operationId === op.id) : null;
  const notes = ctx.showingResult ? ctx.notes.byOp.get(op.id) ?? [] : [];
  const targets = op.featureIds.map((id) => ctx.doc.features.find((f) => f.id === id)).filter(Boolean);
  const regions = (op.regionIds ?? []).map((id) => ctx.doc.regions.find((r) => r.id === id)).filter(Boolean);
  const n = ctx.opNumber(op.id);
  return html`
    <div class="insp-head">
      <div class="insp-kicker"><span>Operation ${n} of ${ctx.doc.operations.length}</span><span>·</span><span>${kindName(kind)}</span></div>
      <h2 class="insp-title"><span class="op-swatch" style="width:10px;height:22px;background:${hex(ctx.hues.get(op.id))}"></span>${opTitle(ctx.doc, op, ctx.result)} ${st && st.tone !== "ok" ? statusTag(st) : ""}</h2>
      <div class="insp-sub">${op.enabled ? opSubtitle(op) : "Excluded from the program"}</div>
    </div>
    <div class="panel-body" data-keep-scroll="insp">
      ${outcome && ["refused", "blocked"].includes(outcome.status) ? html`<div class="notice bad">${icon("stop")}<div><b>${outcome.status === "refused" ? "The engine refused this operation" : "Not generated"}</b><div title="${outcome.reason ?? ""}">${sentence(roundForDisplay(outcome.reason ?? ""))}</div>
        ${ctx.witnessFor(op.id) ? html`<div class="actions"><button class="btn sm" data-act="show-witness" data-id="${op.id}">${icon("target", "sm")}Show the hole</button></div>` : ""}</div></div>` : ""}
      ${notes.length ? html`<div class="section notes ${ctx.st.noteFocus === op.id ? "focus" : ""}"><div class="section-title">Setup ${notes.length === 1 ? "note" : "notes"} <span class="grow muted">from the engine</span></div>
        ${notes.map((t) => html`<div class="notice warn" title="${t}">${icon("info")}<div>${sentence(roundForDisplay(t))}</div></div>`)}</div>` : ""}
      <div class="section"><div class="section-title">Tool</div>
        <div class="field">
          <div class="select-wrap"><select class="select ${origin === "user" ? "user" : ""}" data-act="tool" data-id="${op.id}" aria-label="Tool">
            ${!own ? html`<option value="" selected>${tool ? `${toolLabel(tool)} (engine choice)` : "Engine chooses"}</option>` : ""}
            ${own && !tools.some((t) => t.id === own) ? html`<option value="${own}" selected>${tool ? toolLabel(tool) : `${own} (not in the library)`}</option>` : ""}
            ${tools.map((t) => html`<option value="${t.id}" ${own === t.id ? "selected" : ""}>${toolLabel(t)}${t.id === autoTool ? " (detected)" : ""}</option>`)}
          </select>${icon("chevronDown", "sm")}</div>
          <div class="origin-line">${origin === "user" ? html`<span class="tag accent">Your choice</span><span class="grow"></span><button class="linkish" data-act="reset-tool" data-id="${op.id}">Reset to engine choice</button>`
            : origin === "engine" ? html`<span class="tag">Engine choice</span><span>from the displayed result</span>` : origin ? html`<span class="tag">${origin === "auto" ? "Detected" : "Library"}</span>` : html`<span class="muted">Generate to see the engine's choice</span>`}</div>
        </div>
        ${tool ? html`<dl class="props"><dt>Stickout</dt><dd>${fmt(tool.stickout)}<span class="u">mm</span></dd><dt>Holder</dt><dd>⌀${fmt(tool.holder_diameter)} × ${fmt(tool.holder_length)}<span class="u">mm</span></dd>
          ${tool.flute_length ? html`<dt>Flute length</dt><dd>${fmt(tool.flute_length)}<span class="u">mm</span></dd>` : ""}</dl>` : ""}
      </div>
      ${cut ? html`<div class="section"><div class="section-title"><span class="grow">Cutting data</span></div>
        <dl class="props"><dt>Spindle</dt><dd>${fmtInt(cut.spindle_rpm)}<span class="u">rpm</span></dd><dt>Feed</dt><dd>${fmtInt(cut.feed_mm_min)}<span class="u">mm/min</span></dd></dl>
        <p class="para small">Sample values from the tool library snapshot, not machine-aware recommendations.</p></div>` : ""}
      ${timing ? html`<div class="section"><div class="section-title">Path</div>
        <dl class="props">
          <dt>Posted motions</dt><dd>${fmtInt(timing.motions)} <span class="muted">(${fmtInt(timing.start + 1)}–${fmtInt(timing.end)})</span></dd>
          ${ctx.tl?.timeKnown ? html`<dt>Nominal time</dt><dd>${fmtDuration(timing.seconds)} <span class="muted">feed + declared rapid</span></dd>` : ""}
          <dt>Feed length</dt><dd>${fmtInt(timing.feedLength)}<span class="u">mm</span></dd>
          <dt>Rapid length</dt><dd>${fmtInt(timing.rapidLength)}<span class="u">mm</span></dd>
        </dl>
        <div class="insp-actions"><button class="btn sm" data-act="jump-op" data-id="${op.id}">${icon("skipBack", "sm")}Jump to start</button>
          <button class="btn sm" data-act="isolate" aria-pressed="${ctx.st.isolate}">${icon("eye", "sm")}${ctx.st.isolate ? "Show all operations" : "Show only this"}</button></div></div>` : ""}
      ${outcome?.coverageScope ? html`<div class="section"><div class="section-title">Coverage</div><p class="para">${COVERAGE_SCOPE[outcome.coverageScope] ?? outcome.coverageScope}.</p></div>` : ""}
      ${targets.length || regions.length ? html`<div class="section"><div class="section-title">Targets</div><ul class="mini-list">${targets.map((f) => {
        const loc = featureLocation(f, ctx.setup);
        return html`<li class="clickable" data-select="feature" data-id="${f.id}">${icon("hole", "sm")}<span class="grow">${featureTitle(f)}</span><span class="muted">${loc ? `X${fmt(loc[0], 1)} Y${fmt(loc[1], 1)}` : ""}</span></li>`;
      })}${regions.map((r) => html`<li class="clickable" data-select="region" data-id="${r.id}">${icon("rough", "sm")}<span class="grow">${regionTitle(ctx.doc, r)}</span></li>`)}</ul></div>` : ""}
      <div class="section"><div class="section-title">Program</div>
        <div class="insp-actions"><button class="btn sm" data-act="include" data-id="${op.id}">${icon(op.enabled ? "eyeOff" : "eye", "sm")}${op.enabled ? "Exclude from program" : "Include in program"}</button></div>
      </div>
      ${correctionsSection(ctx)}
    </div>`;
}

// ---------------------------------------------------------------- Program workspace

export function programSide(ctx) {
  const rows = readiness({ document: ctx.doc, result: ctx.showingResult ? ctx.result : null, freshness: ctx.s.freshness });
  const program = ctx.showingResult ? ctx.result?.programs?.[0] : null;
  const exportable = ctx.s.freshness === "current" && ctx.result?.export?.eligible;
  const lines = program ? program.nc.split("\n").length - (program.nc.endsWith("\n") ? 1 : 0) : 0;
  const bytes = program ? new TextEncoder().encode(program.nc).length : 0;
  const why = !program ? (ctx.showingResult && ctx.result ? "The engine posted no program for this result, so there's nothing to export." : "Generate toolpaths first.")
    : ctx.s.freshness === "recorded" ? "Downloads come only from a result generated in this session. Generate to run the engine here."
      : !ctx.result.export?.eligible ? "The engine blocked export for this result." : "";
  return html`
    <div class="panel-head"><h2>Program</h2><span class="muted">LinuxCNC · mm</span></div>
    <div class="panel-body" data-keep-scroll="program">
      <div class="section">
        <div class="row" style="cursor:default"><span class="row-icon">${icon("program", "sm")}</span><span class="row-main">
          <div class="row-title">${program ? "setup-1.ngc" : "No program yet"}</div>
          <div class="row-sub">${program ? `${fmtInt(lines)} lines · ${fmtInt(bytes)} bytes · ${fmtInt(program.motions)} motions` : "Nothing to post"}</div></span></div>
        <div style="padding:6px 16px 4px">
          <button class="btn primary block" data-act="download" ${exportable ? "" : "disabled"}>${icon("download")}Download checked run (.zip)</button>
          ${why ? html`<p class="para small" style="padding:8px 0 0">${why}</p>` : html`<p class="para small" style="padding:8px 0 0">One ZIP with the exact NC and its report. The browser starts the download.</p>`}
        </div>
      </div>
      ${ctx.setupNotes.length ? html`<div class="section"><div class="section-title">Before you run <span class="grow muted">engine setup notes</span></div>
        ${noteList(ctx)}</div>` : ""}
      <div class="section"><div class="section-title">What was checked</div>
        <ul class="checks">${[...rows, ...simulationRows(ctx)].map((r) => html`<li class="check ${r.tone}"><span class="ci">${icon(r.tone === "ok" ? "check" : r.tone === "bad" ? "x" : r.tone === "warn" ? "alert" : "minus")}</span>
          <span class="grow"><div class="check-title">${r.title}</div><div class="check-text">${r.text}</div></span><span class="check-val">${r.value}</span></li>`)}</ul>
      </div>
      ${ctx.showingResult && ctx.result?.export?.limitations?.length ? html`<div class="section"><div class="section-title">Limits of these checks</div>
        <ul class="mini-list">${ctx.result.export.limitations.map((t) => html`<li><span class="muted">•</span><span class="grow ink2" style="font-size:12px">${t}</span></li>`)}</ul></div>` : ""}
    </div>`;
}

export function ncPanel(ctx) {
  const program = ctx.showingResult ? ctx.result?.programs?.find((p) => typeof p?.nc === "string") : null;
  if (!program) {
    const refused = ctx.showingResult && ctx.result;
    return html`<div class="panel-head"><h2>NC program</h2></div><div class="empty">${icon("program")}<h3>${refused ? "No posted program" : "No program"}</h3>
      <div>${refused ? "The engine posted no NC for this result. See What was checked and Issues for why." : "Generate toolpaths to see the posted LinuxCNC program."}</div></div>`;
  }
  return html`<div class="panel-head"><h2>NC program</h2><span class="muted">setup-1.ngc · click a line to move the playhead</span></div>
    <div class="nc" data-nc tabindex="0" aria-label="NC program listing"><div class="nc-inner" data-nc-inner></div></div>`;
}

// ---------------------------------------------------------------- shared

export function emptyInspector(title = "Nothing selected", text = "Select a feature, operation or fixture in the list or the view.") {
  return html`<div class="empty" style="margin-top:40px">${icon("target")}<h3>${title}</h3><div>${text}</div></div>`;
}

// The retained simulation archive, stated as what it is (stock replay, not a check). An empty
// event list is reported as clear only for a complete, untruncated capture.
function simulationRows(ctx) {
  if (!ctx.showingResult || ctx.outcome?.origin !== "live") return [];
  const sim = ctx.outcome.simulation;
  const m = sim?.metadata;
  if (!m) {
    return [{ id: "sim", title: "Stock simulation", tone: "unk", value: "Unavailable",
      text: sim?.reason ?? "No retained archive for this result. Generate again to retain one." }];
  }
  const range = m.availableInterval;
  const complete = !m.truncated && m.finalStatus === "complete";
  const events = m.events ?? [];
  const playback = sim.status === "ready" ? (sim.stock === "unavailable" ? `Scrubbing works; remaining stock is unavailable (${sim.stockReason}).` : "")
    : sim.status === "loading" ? "Loading its timeline." : `${sim.reason ?? "Its timeline is unavailable."}`;
  return [
    { id: "sim", title: "Stock simulation", tone: "unk", value: complete ? "Retained" : m.finalStatus === "refused" ? "Refused run" : "Partial",
      text: `${fmtInt(range.lastCompleted - range.firstCompleted)} committed motion${range.lastCompleted - range.firstCompleted === 1 ? "" : "s"} retained${m.observedMotions != null ? ` of ${fmtInt(m.observedMotions)} observed` : ""}, replayed from the engine's checked planned motion, not from rounded NC. ${playback}`.trim() },
    { id: "sim-events", title: "Simulation diagnostics", tone: events.length ? "warn" : complete && !m.eventsTruncated ? "ok" : "unk",
      value: events.length ? `${fmtInt(events.length)}${m.eventsTruncated ? "+" : ""}` : complete && !m.eventsTruncated ? "None" : "Unknown",
      text: events.length ? "Trial checks the engine recorded while planning. Open Issues to jump to them." : complete && !m.eventsTruncated ? "The complete archive recorded no trial violations or uncertain checks." : "The capture is incomplete, so missing events don't mean clear." },
  ];
}

// Engine setup notes with the operation they belong to and a Show action (jump + select).
function noteList(ctx) {
  return html`<ul class="mini-list note-list">${ctx.setupNotes.map((note) => {
    const op = ctx.opsById.get(note.opId);
    return html`<li><span class="note-glyph">${icon("info", "sm")}</span><span class="grow"><div class="ink2" title="${note.raw}">${note.text}</div>
      <div class="muted" style="font-size:12px">${op ? `${ctx.opNumber(op.id)} · ${opTitle(ctx.doc, op, ctx.result)}` : ""}</div></span>
      <button class="btn sm" data-note-op="${note.opId}">Show</button></li>`;
  })}</ul>`;
}

export function issuesPopover(ctx) {
  const issues = ctx.problems.length
    ? ctx.problems.map((p) => html`<div class="issue ${p.tone}"><span class="ic">${icon(p.tone === "bad" ? "stop" : "alert")}</span><div class="grow">
      <div class="issue-title">${p.title}</div><div class="issue-text" title="${p.raw ?? ""}">${p.text}</div>
      <div class="actions">${p.target ? html`<button class="btn sm" data-goto="${p.workspace}" data-select="${p.target.kind}" data-id="${p.target.id}">Show</button>` : p.workspace ? html`<button class="btn sm" data-goto="${p.workspace}">Open ${p.workspace}</button>` : ""}
      ${p.action === "generate" && ctx.s.liveAvailable ? html`<button class="btn sm primary" data-act="generate">Regenerate</button>` : ""}</div></div></div>`)
    : html`<div class="issue info"><span class="ic">${icon("check")}</span><div><div class="issue-title">No issues found</div><div class="issue-text">No problems in what was checked. Program lists what was and wasn't checked.</div></div></div>`;
  const events = simulationEvents(ctx.events);
  const truncated = ctx.eventsTruncated;
  return html`<h4>Issues</h4>${issues}
    ${events.length ? html`<div class="menu-sep"></div><h4>Simulation diagnostics · ${events.length}${truncated ? "+" : ""}</h4>
      <div class="issue-text" style="padding:0 8px 6px">Trial checks recorded by the engine while planning; not necessarily a posted motion.${truncated ? " More were not retained." : ""}</div>
      ${events.map((e) => html`<div class="issue ${e.tone}"><span class="ic">${icon(e.tone === "bad" ? "stop" : "alert")}</span><div class="grow">
        <div class="issue-title">${e.status === "violation" ? "Violation" : "Uncertain"} · ${e.scope}</div>
        <div class="issue-text">${e.kind ?? "motion"}${e.toolId ? ` · ${toolTag(ctx.doc, ctx.result, e.toolId)}` : ""}${e.reconstructible ? "" : ". Stock before it isn't reconstructible."}</div>
        <div class="actions"><button class="btn sm" data-event="${e.id}" ${e.reconstructible && e.beforeCompleted != null ? raw(` data-completed="${e.beforeCompleted}"`) : ""}>Show</button></div></div></div>`)}` : ""}
    ${ctx.setupNotes.length ? html`<div class="menu-sep"></div><h4>Setup notes · ${ctx.setupNotes.length}</h4>
      <div class="issue-text" style="padding:0 8px 6px">Engine advice to act on before running. These are not check failures.</div>${noteList(ctx)}` : ""}`;
}

export function projectMenu(ctx) {
  const { s } = ctx;
  const recorded = s.mode === "recorded";
  return html`${recorded ? html`<h4>Recorded samples</h4>
    ${s.recording.scenarios.map((sc) => html`<button class="menu-item" data-scenario="${sc.id}" role="menuitemradio" aria-checked="${s.scenario.id === sc.id}"><span class="grow"><div>${sc.label}</div><div class="sub">${sc.description}</div></span></button>`)}`
    : html`<h4>Project</h4><a class="menu-item" href="?recorded"><span class="grow"><div>Open the recorded samples</div><div class="sub">Real engine output recorded earlier, including a refused setup</div></span></a>`}
    <div class="menu-sep"></div>
    <button class="menu-item" data-act="save">${icon("save")}<span class="grow">Save in this browser</span></button>
    <button class="menu-item" data-act="reopen" ${s.hasSaved ? "" : "disabled"}>${icon("refresh")}<span class="grow">Reopen saved project</span></button>
    <button class="menu-item" data-act="revert">${icon("undo")}<span class="grow"><div>${recorded ? "Revert to the recorded sample" : "Revert to the detected project"}</div><div class="sub">Discards edits and history</div></span></button>
    <div class="menu-sep"></div>
    <div style="padding:6px 8px 4px;font-size:12px;color:var(--ink-3);max-width:340px">${s.sample.description}</div>`;
}

export function developerPanel(ctx) {
  const { s } = ctx;
  const generated = s.store.generated;
  const g = ctx.outcome?.geometry;
  const rows = [
    ["Mode", s.mode],
    ["Displayed result", ctx.outcome ? ctx.outcome.origin : "none"],
    ...(s.mode === "recorded" ? [
      ["Recording", `${s.recording.recordedAt} · ${s.scenario.id}`],
      ["Recorded kernel", s.recording.engine.kernel_source_sha256],
      ["Recorded WASM", s.recording.engine.wasm_sha256],
      ["Recorded stamp fingerprint", s.scenario.result?.stamp?.projectFingerprint ?? "–"],
    ] : [["Source", s.source ? `${s.document.source.filename} · sha256 ${s.source.sha256}` : "–"]]),
    ["This build kernel", s.buildInfo?.kernel_source_sha256 ?? "no build-info"],
    ["This build WASM", s.buildInfo?.wasm_sha256 ?? "–"],
    ["Build features", (s.buildInfo?.features ?? []).join(", ") || "none"],
    ["Compute artifacts", String(s.buildInfo?.compute_artifacts ?? false)],
    ["Project", `${s.store.document.id} · revision ${s.store.revision}`],
    ["Fingerprint", s.store.fingerprint],
    ["Simulation", (() => { const sim = ctx.outcome?.simulation; if (!sim) return "–"; const m = sim.metadata;
      const state = `timeline ${sim.status}${sim.reason ? ` (${sim.reason})` : ""} · stock ${sim.stock ?? "–"}${sim.stockReason ? ` (${sim.stockReason})` : ""}`;
      return m ? `${state} · ${sim.taskId} · ${m.binding?.handle ?? ""} · ${fmtInt(m.payloadBytes)} of ${fmtInt(m.maxPayloadBytes)} bytes · interval ${m.availableInterval.firstCompleted}–${m.availableInterval.lastCompleted} · authoritative ${m.authoritativeCompleted} · trial history ${m.trialHistory} · final ${m.finalStatus} · events ${m.events?.length ?? 0}${m.eventsTruncated ? "+" : ""} · truncated ${m.truncated} · ${m.timeBasis}` : state; })()],
    ["Archive limitations", ctx.outcome?.simulation?.metadata?.limitations?.join(" ") ?? "–"],
    ["Stock view", ctx.stock ? JSON.stringify({ status: ctx.stock.status, cursor: ctx.stock.cursor, volume: ctx.stock.volume }) : "–"],
    ["Accepted stamp", generated ? `${generated.stamp.requestId} · ${generated.stamp.generationId} · r${generated.stamp.projectRevision}` : "none in this session"],
    ["Result", ctx.result ? `${ctx.result.status} · export ${ctx.result.export?.eligible} · ${ctx.result.resultFingerprint ?? ""}` : "–"],
    ["Paths", g ? `${fmtInt(g.moveCodes.length)} segments · ${fmtInt(g.motions.length)} motions · ${g.omissions.length} omissions · ${g.programs.map((p) => p.operationAttribution).join(", ")}` : "–"],
    ["Chord / rounding", g ? `${g.maxSampleChordErrorMm.toExponential(2)} mm · ${g.maxEndpointRoundingMm.toExponential(2)} mm` : "–"],
    ["Timeline", ctx.tl ? `${ctx.source.kind} · ${ctx.basis}${ctx.tl.timeKnown ? "" : " (time unknown)"}${ctx.source.kind === "native" ? ` · posted link ${ctx.source.linked ? "proven" : "not proven"}` : ` · rapid ${ctx.tl.rapidMmMin} mm/min`}` : "–"],
  ];
  return html`<header><span>Developer</span><button data-act="dev" aria-label="Close">${icon("x", "sm")}</button></header>
    <dl>${rows.map(([k, v]) => html`<dt>${k}</dt><dd>${v}</dd>`)}</dl>
    <h5>Log</h5><dl>${s.log.length ? s.log.map((e) => html`<dt>${new Date(e.at).toLocaleTimeString()} r${e.revision}</dt><dd>${e.status}: ${e.note}</dd>`) : html`<dt>–</dt><dd>No generation requests in this session</dd>`}</dl>`;
}

export { toolName, toolById };
