// Panels for the real-engine project (src/real/session.js), rendered as HTML strings like
// panels.js. Everything shown about generation, verification and export is read from the
// store's current accepted outcome (ws.real.current) or the export gate (exportState); an older
// result is only ever shown labelled stale. There is no umbrella "verified" state: each check
// the engine reports is shown with its own scope and value.
import { P, setupName, shortId, stockInSetupOf, val } from "../core/model.js";
import { fmt } from "../core/checks.js";
import { esc } from "./panels.js";
import { sampleDiagnostics, sceneBinding } from "../real/scene.js";

const json = (o) => esc(JSON.stringify(o));
const doAttr = (action) => `data-do="${json(action)}"`;
const sel = (kind, id) => `data-select="${esc(kind)}" data-id="${esc(id)}"`;
const isSel = (ws, kind, id) => ws.selection?.kind === kind && ws.selection.id === id;
const v3 = (a) => `(${a.map((x) => fmt(x, 3)).join(", ")})`;
const KIND_LABEL = { facing: "Facing", roughing: "Roughing", holes: "Holes" };
const TOOL_TYPES = { facing: ["face_mill", "end_mill"], roughing: ["end_mill"], holes: ["drill", "end_mill"] };
// Values the inspector shows elsewhere or that are bulky derived geometry.
const HIDDEN_VALUES = new Set(["kind", "toolId", "name", "positions", "indices", "surface_error_mm", "record"]);

export const opKind = (op) => P.effectiveValue(op, "kind")?.value ?? "operation";
export function realOpLabel(ws, op) {
  const kind = opKind(op);
  const base = KIND_LABEL[kind] || kind;
  if (kind !== "holes") return base;
  const d = P.effectiveValue(op, "diameter")?.value;
  const n = P.effectiveValue(op, "centers")?.value?.length ?? op.featureIds.length;
  return `${base} · ${n}× ⌀${fmt(d)}`;
}
const toolLabel = (t) => t ? `T${t.number} ${t.id} · ⌀${fmt(t.diameter)} ${String(t.type).replace(/_/g, " ")}` : "";
const toolById = (ws, id) => ws.doc.snapshots.tools.find((t) => t.id === id) || null;
const featureLabel = (ws, entity) => {
  const f = ws.ctx.feature(entity.id);
  if (f && !f.missing) return f.label;
  const key = entity.geometry?.resolution?.entityKeys?.[0] ?? entity.geometry?.entityKeys?.[0];
  return `${val(entity, "kind") || "feature"}${key ? ` · ${key}` : ""}`;
};

const outcomeOf = (ws, opId) => ws.real.current?.result?.operationOutcomes?.find((o) => o.id === opId) || null;
// An engine check status in words, with the raw code beside it as a diagnostic.
const STATUS_TEXT = { not_configured: "not configured", not_checked: "not checked", unavailable_python_decoder: "not available in the browser build", passed: "passed", failed: "failed" };
const say = (code) => (code == null ? "<b>not reported</b>" : `<b>${esc(STATUS_TEXT[code] || String(code).replace(/_/g, " "))}</b> <span class="raw">${esc(code)}</span>`);

// The engine's per-operation status in words; the raw status stays in the tooltip. Only
// "generated" is shown as a success, and it says nothing about clearance or finish.
const OUTCOME = { generated: ["Generated", "accepted"], skipped: ["Skipped", "warn"], uncertain: ["Uncertain", "warn"], unavailable: ["Unavailable", "warn"],
  refused: ["Refused", "failed"], blocked: ["Blocked", "failed"], failed: ["Failed", "failed"] };
function outcomeBadge(o) {
  const [text, tone] = OUTCOME[o.status] || [String(o.status).replace(/_/g, " "), "warn"];
  return `<span class="outcome ${tone}" title="${esc(`${o.status}${o.reason ? `: ${o.reason}` : ""} (current result)`)}">${esc(text)}</span>`;
}
// The engine's fixture verification of one posted program, read against the one document setup
// the program names (program.setup is the setup id the plan was resolved from). Clear only when
// that setup is found exactly once, the program has posted motions, every one was checked clear,
// none is uncertain, and the engine checked exactly that setup's solids.
export function programFixtureState(ws, p) {
  const matches = ws.doc.setups.filter((s) => s.id === p.setup);
  if (matches.length !== 1) return { tone: "warn", checked: false, text: `program for setup ${shortId(p.setup)} ${matches.length ? "matches several project setups" : "has no matching project setup"}: unchecked here`, short: "unchecked" };
  const setup = matches[0];
  const expected = (setup.fixtures || []).length;
  const v = p.verification || {};
  const motions = p.motions ?? 0, clear = v.clearMotions ?? 0, uncertain = v.uncertainMotions ?? null;
  if (!expected) return { tone: "warn", checked: false, setup, text: `setup ${setupName(setup)} has no vise solids to check against`, short: "no solids" };
  if (motions > 0 && clear === motions && uncertain === 0 && v.fixtureBodies === expected) {
    return { tone: "ok", checked: true, setup, text: `no contact with the ${expected} modeled vise solids of ${setupName(setup)} (${clear}/${motions} posted motions)`, short: `no contact · ${expected} solids` };
  }
  return { tone: "warn", checked: false, setup, text: `not established for ${setupName(setup)}: ${clear}/${motions} motions clear, ${uncertain ?? "unknown"} uncertain, ${v.fixtureBodies ?? "?"} of ${expected} solids checked`, short: "not established" };
}

// The fixture-clearance reading of the current result, separate from every other check. No
// job-wide "clear" for an incomplete result: its programs are only the emitted prefix.
export function fixtureState(ws) {
  const cur = ws.real.current;
  const status = ws.real.status;
  if (!cur) {
    const text = status === "stale" ? "stale: the project changed" : status === "pending" ? "being checked" : "not checked for this revision";
    return { tone: status === "pending" ? "pending" : status === "stale" ? "warn" : "off", text, short: status === "stale" ? "stale" : status === "pending" ? "running" : "not checked" };
  }
  const programs = cur.result.programs || [];
  if (!programs.length) return { tone: "warn", text: "no posted program, so nothing was checked against the vise", short: "nothing checked" };
  const states = programs.map((p) => programFixtureState(ws, p));
  const all = states.every((s) => s.checked);
  if (all && cur.result.status === "complete") return { tone: "ok", text: states.map((s) => s.text).join("; "), short: states.length === 1 ? states[0].short : `no contact · ${states.length} programs` };
  if (all) return { tone: "warn", text: `the emitted prefix only: ${states.map((s) => s.text).join("; ")}. The job is ${cur.result.status}, so the rest was not generated or checked`, short: "prefix only" };
  return { tone: "warn", text: states.map((s) => s.text).join("; "), short: states.some((s) => s.checked) ? "partly established" : states[0].short };
}

// The tree's fixture header for one setup: what the current result checked for it, if anything.
function setupFixtureNote(ws, setup) {
  const cur = ws.real.current;
  if (!cur) return ws.real.status === "pending" ? "being generated" : "not checked for this revision";
  const programs = (cur.result.programs || []).filter((p) => p.setup === setup.id);
  if (!programs.length) return "no posted program for this setup: not checked";
  const states = programs.map((p) => programFixtureState(ws, p));
  if (!states.every((s) => s.checked)) return `engine check ${states.map((s) => s.short).join(", ")}`;
  return cur.result.status === "complete" ? "engine check: no contact" : "engine check: emitted prefix only";
}

// ---- top bar --------------------------------------------------------------------------------

export function renderRealTopbar(ws) {
  const r = ws.real;
  const st = r.status;
  const ex = r.exportState();
  const fx = fixtureState(ws);
  const lastRev = r.last?.stamp.projectRevision;
  const gen = {
    never: ["off", "Not generated yet"], pending: ["pending", `Generating r${r.pending?.stamp.projectRevision}…`],
    current: ["ok", `Generated · current r${ws.revision}`], stale: ["warn", `Stale · result r${lastRev}, project r${ws.revision}`],
    failed: ["bad", `Generation failed at r${ws.revision}`],
  }[st];
  const wasm = r.buildInfo?.wasm_sha256 ? ` · wasm ${r.buildInfo.wasm_sha256.slice(0, 8)}` : "";
  return {
    name: r.sample.name,
    saveState: ws.dirty ? (ws.savedAt ? "● Unsaved changes" : "● Not saved yet") : `Saved ${new Date(ws.savedAt).toLocaleTimeString()}`,
    chips: `
      <span class="chip real" title="./compute/client.js worker running the step2cam WASM build${esc(wasm)}">Real engine${esc(wasm)}</span>
      <span class="chip ${gen[0]}" title="Generation state for the current project revision">${esc(gen[1])}</span>
      <span class="chip ${fx.tone}" title="The engine's fixture check against the project's vise solids, for the current revision only: ${esc(fx.text)}. Not a remaining-material, controller or physical check.">Vise check: ${esc(fx.short)}</span>
      <span class="chip ${ex.ok ? "ok" : "off"}" title="${esc(ex.ok ? "The exact current LinuxCNC program can be downloaded" : ex.message)}">LinuxCNC export: ${ex.ok ? "ready" : ex.code === "EXPORT_INELIGIBLE" ? "not eligible" : "generate first"}</span>`,
  };
}

// ---- program tree ----------------------------------------------------------------------------

export function renderRealTree(ws) {
  const ctx = ws.ctx;
  const r = ws.real;
  const cur = r.current;
  const out = [];
  out.push(`<button type="button" class="row part ${isSel(ws, "part", "part") ? "selected" : ""}" ${sel("part", "part")}>
    <span class="ico">▣</span><span class="grow"><b>${esc(ws.doc.source.filename)}</b><small>part ${esc(ws.doc.source.selectedPart)} · detected by the engine</small></span></button>`);
  for (const setup of ws.doc.setups) {
    const ops = ctx.opsOf(setup.id);
    out.push(`<div class="setup">
      <button type="button" class="row setup-row ${isSel(ws, "setup", setup.id) ? "selected" : ""}" ${sel("setup", setup.id)}>
        <span class="ico">⌖</span><span class="grow"><b>Setup ${esc(setupName(setup))}</b><small>${ops.length} operations · ${esc(shortId(setup.id))}</small></span></button>
      <div class="group-head">Operations <span class="muted">detected · program order</span></div>`);
    ops.forEach((op, n) => {
      const tool = P.effectiveValue(op, "toolId");
      const used = cur ? r.cuttingDataOf(op.id)?.toolId : null;
      const outcome = outcomeOf(ws, op.id);
      const toolText = tool ? `${esc(tool.value)} · ${tool.origin === "user" ? "yours" : esc(tool.origin)}` : used ? `${esc(used)} · engine choice` : "engine chooses the tool";
      out.push(`<button type="button" class="row op ${isSel(ws, "operation", op.id) ? "selected" : ""} ${op.enabled ? "" : "excluded"}" ${sel("operation", op.id)}>
        <span class="num">${n + 1}</span>
        <span class="grow"><b>${esc(realOpLabel(ws, op))}</b><small>${toolText}${op.enabled ? "" : " · excluded"}</small></span>
        ${tool?.origin === "user" ? `<span class="tag user" title="Tool set by you; stored in the project">✎</span>` : ""}
        ${outcome ? outcomeBadge(outcome) : ""}
      </button>`);
    });
    out.push(`<div class="group-head">Fixtures <span class="muted">project setup · ${esc(setupFixtureNote(ws, setup))}</span></div>`);
    for (const fx of setup.fixtures || []) {
      out.push(`<button type="button" class="row fixture ${isSel(ws, "fixture", fx.id) ? "selected" : ""}" data-select="fixture" data-id="${esc(fx.id)}" data-setup="${esc(setup.id)}">
        <span class="swatch fixture"></span><span class="grow"><b>${esc(fx.name)}</b><small>${esc(fx.role)} · box ${fx.shape.size.join(" × ")} mm</small></span></button>`);
    }
    out.push(`</div>`);
  }
  const rows = ws.doc.features.map((f) => {
    const ops = ws.doc.operations.filter((o) => o.featureIds.includes(f.id)).length;
    return `<button type="button" class="row feature ${isSel(ws, "feature", f.id) ? "selected" : ""}" ${sel("feature", f.id)}>
      <span class="grow"><b>${esc(featureLabel(ws, f))}</b><small>${ops ? `assigned to ${ops} operation${ops > 1 ? "s" : ""}` : "not assigned to an operation"}</small></span></button>`;
  });
  out.push(`<div class="setup"><div class="group-head">Features <span class="muted">assignment only</span></div>${rows.join("")}</div>`);
  return out.join("");
}

// ---- inspector -------------------------------------------------------------------------------

export function renderRealInspector(ws) {
  const s = ws.selection;
  const ctx = ws.ctx;
  if (s?.kind === "operation" && ctx.operations.has(s.id)) return inspectOperation(ws, ctx.operations.get(s.id));
  if (s?.kind === "feature" && ctx.features.has(s.id)) return inspectFeature(ws, ws.doc.features.find((f) => f.id === s.id));
  if (s?.kind === "setup" && ctx.setups.has(s.id)) return inspectSetup(ws, ctx.setups.get(s.id));
  if (s?.kind === "fixture") return inspectFixture(ws, s);
  if (s?.kind === "part") return inspectPart(ws);
  return inspectNothing(ws);
}

function originBadge(layer) {
  if (!layer) return `<span class="badge auto" title="The project sets no tool; the engine picks one when it generates">Engine choice</span>`;
  if (layer.origin === "user") return `<span class="badge user" title="Set by you; stored in the project">Yours</span>`;
  if (layer.origin === "tool") return `<span class="badge auto" title="Set from the tool library">Tool</span>`;
  return `<span class="badge auto" title="From detection">Auto</span>`;
}

function inspectOperation(ws, op) {
  const r = ws.real;
  const kind = opKind(op);
  const setup = ws.ctx.setups.get(op.setupId);
  const layer = P.effectiveValue(op, "toolId");
  const autoTool = op.values.toolId?.auto ?? null;
  const allowed = TOOL_TYPES[kind];
  const tools = ws.doc.snapshots.tools.filter((t) => !allowed || allowed.includes(t.type));
  const cut = r.current ? r.cuttingDataOf(op.id) : null;
  const used = cut?.toolId ?? null;
  const outcome = outcomeOf(ws, op.id);
  const values = Object.keys(op.values).filter((k) => !HIDDEN_VALUES.has(k)).map((k) => {
    const e = P.effectiveValue(op, k);
    if (!e) return "";
    const text = typeof e.value === "number" ? `${fmt(e.value, 3)}` : esc(JSON.stringify(e.value));
    return `<dt>${esc(k)}</dt><dd>${text} <small>${esc(e.origin)}</small></dd>`;
  }).join("");
  const features = op.featureIds.map((id) => ws.doc.features.find((f) => f.id === id)).filter(Boolean);
  return `<div class="insp">
    <div class="insp-head"><span class="kind">${esc(KIND_LABEL[kind] || kind)}</span><span class="badge auto">Detected</span></div>
    <h2>${esc(realOpLabel(ws, op))}</h2>
    <p class="muted small mono" title="Durable operation id">${esc(op.id)}</p>
    <p class="muted small">Setup ${esc(setupName(setup))} · ${op.enabled ? "included" : "excluded"}</p>

    <section><h3>Tool</h3>
      <div class="field ${layer?.origin === "user" ? "overridden" : ""}">
        <select data-real-tool="${esc(op.id)}" data-fk="real-tool" aria-label="Tool">
          <option value="" ${layer ? "" : "selected"} disabled>${esc(layer ? "" : "Engine chooses (no tool set)")}</option>
          ${tools.map((t) => `<option value="${esc(t.id)}" ${t.id === layer?.value ? "selected" : ""}>${esc(toolLabel(t))}${t.id === autoTool ? " (auto)" : ""}</option>`).join("")}
          ${layer && !tools.some((t) => t.id === layer.value) ? `<option selected value="${esc(layer.value)}">${esc(layer.value)} (not a ${esc(kind)} tool type)</option>` : ""}
        </select>
        <div class="meta">${originBadge(layer)}
          ${layer?.origin === "user" ? `<span class="was">${autoTool ? `auto ${esc(autoTool)}` : "auto: engine choice"}</span><button type="button" class="reset" ${doAttr({ type: "resetTool", opId: op.id })} title="Remove your tool choice">↺ Auto</button>` : ""}</div>
      </div>
      <p class="small muted">${r.current ? (used ? `The current result cut this with <b>${esc(used)}</b>${cut.spindle_rpm ? ` at ${fmt(cut.spindle_rpm, 0)} rpm` : ""}${cut.feed_mm_min ? `, ${fmt(cut.feed_mm_min, 0)} mm/min` : ""} (engine cutting data; shown only, never written into the project).` : "The current result reports no tool for this operation.") : r.status === "stale" ? "The last result is stale; generate to see the tool it uses now." : "Generate to see the tool the engine uses."}</p>
    </section>

    <section><h3>Current outcome</h3>
      ${outcome ? `<p>${outcomeBadge(outcome)} ${esc(outcome.reason || "")}</p>` : `<p class="muted">${r.status === "pending" ? "Generating…" : "No current result for this revision."}</p>`}
      ${renderOpPath(ws, op)}
    </section>

    <section><h3>Detected values <small class="muted">read only here</small></h3>
      <dl class="dims">${values || "<dt>—</dt><dd></dd>"}</dl>
      ${features.length ? `<div class="chips-list">${features.map((f) => `<span class="gchip"><button type="button" class="link" ${sel("feature", f.id)}>${esc(featureLabel(ws, f))}</button></span>`).join("")}</div>` : ""}
    </section>
  </div>`;
}

// What the drawn posted paths show for this operation: highlighted only where attribution is
// explicit and its posted range is contiguous; otherwise say why it is not.
function renderOpPath(ws, op) {
  const p = pathState(ws);
  if (!p.drawn) return `<p class="small muted">${esc(p.text)}.</p>`;
  const info = ws.real.pathOf(op.id);
  if (!info?.attributed) return `<p class="small muted">Posted paths are drawn, but the program does not attribute posted moves to operations, so this operation's path cannot be picked out.</p>`;
  if (!info.segments) return `<p class="small muted">No posted motion is attributed to this operation in the current result.</p>`;
  return `<p class="small">${info.highlightable ? `Highlighted in the view: <b>${info.motions}</b> posted motions, ${info.segments} segments (posted G0/G1/G2/G3; cut and link intent not available).`
    : `${info.motions} posted motions are attributed to it, but not in one contiguous range, so it is not highlighted.`}</p>`;
}

function inspectFeature(ws, entity) {
  const ops = ws.doc.operations.filter((o) => o.featureIds.includes(entity.id));
  const v = P.resolvedValues(entity);
  const dims = ["diameter", "depth"].filter((k) => v[k] != null).map((k) => `<dt>${k}</dt><dd>${fmt(v[k], 3)} mm</dd>`).join("");
  return `<div class="insp">
    <div class="insp-head"><span class="kind">Feature · ${esc(v.kind || "")}</span><span class="badge auto">Detected</span></div>
    <h2>${esc(featureLabel(ws, entity))}</h2>
    <p class="muted small mono">${esc(entity.id)}</p>
    <dl class="dims">${dims}<dt>Status</dt><dd>${esc(entity.detectionStatus || "")}</dd></dl>
    <section><h3>Assigned to</h3>
      ${ops.length ? ops.map((op) => `<p><button type="button" class="link" ${sel("operation", op.id)}>${esc(realOpLabel(ws, op))}</button></p>`).join("") : `<p class="empty">No operation.</p>`}
      <p class="small muted">Assignment only: it is not evidence that the feature was generated, is clear of the vise, or would be finished.</p>
    </section>
  </div>`;
}

function inspectSetup(ws, s) {
  const f = s.frame;
  const stock = stockInSetupOf(ws.doc, s);
  return `<div class="insp">
    <div class="insp-head"><span class="kind">Setup</span><span class="badge auto">Detected</span></div>
    <h2>${esc(setupName(s))}</h2>
    <p class="muted small mono">${esc(s.id)}</p>
    <dl class="dims"><dt>Origin (model)</dt><dd>${v3(f.origin)} mm</dd><dt>X axis</dt><dd>${v3(f.xAxis)}</dd><dt>Y axis</dt><dd>${v3(f.yAxis)}</dd><dt>Z axis</dt><dd>${v3(f.zAxis)}</dd>
      <dt>Stock (setup)</dt><dd>${stock ? `${v3(stock.min)} – ${v3(stock.max)} mm` : "none"}</dd>
      <dt>Fixtures</dt><dd>${(s.fixtures || []).length} boxes${ws.real.setupMatchesSample(s) ? ", exactly samples/vise-plate.json" : ", edited: not the sample's boxes"}</dd>
      <dt>Target</dt><dd>LinuxCNC (example machine profile in tools.json)</dd></dl>
    <p class="small muted">Stock and vise are drawn from this project document, the same values the resolved plan sends to the engine.</p>
  </div>`;
}

function inspectFixture(ws, s) {
  const setup = ws.ctx.setups.get(s.setupId) || ws.doc.setups.find((x) => (x.fixtures || []).some((f) => f.id === s.id));
  const fx = (setup?.fixtures || []).find((f) => f.id === s.id);
  if (!fx) return inspectNothing(ws);
  const program = (ws.real.current?.result.programs || []).find((p) => p.setup === setup.id);
  const state = program ? programFixtureState(ws, program) : { tone: "off", text: ws.real.current ? "no posted program for this setup, so it was not checked" : fixtureState(ws).text };
  const prefix = program && ws.real.current.result.status !== "complete" ? " (emitted prefix only; the job is incomplete)" : "";
  return `<div class="insp">
    <div class="insp-head"><span class="kind">Fixture · ${esc(fx.role)}</span><span class="id">${esc(fx.id)}</span></div>
    <h2>${esc(fx.name)}</h2>
    <dl class="dims"><dt>Box size</dt><dd>${fx.shape.size.join(" × ")} mm (full X × Y × Z)</dd><dt>Centre (setup)</dt><dd>${v3(fx.frame.origin)} mm</dd>
      <dt>Axes</dt><dd>X ${v3(fx.frame.xAxis)} Y ${v3(fx.frame.yAxis)}</dd><dt>Setup</dt><dd>${esc(setupName(setup))}</dd></dl>
    <p class="${state.tone === "ok" && !prefix ? "okbox" : "warnbox"}">Engine vise check for this setup's program (its solids together): ${esc(state.text)}${prefix}.</p>
    <p class="small muted">A nominal rectangular solid from the project (adopted once from samples/vise-plate.json). The real vise, its screw and handle, clamping and machine travel are not modeled.</p>
    <section><h3>Display</h3><div class="seg">${["solid", "ghost", "hidden"].map((m) => `<button type="button" class="${(ws.view.display.fixtures || "solid") === m ? "on" : ""}" data-display="fixtures" data-value="${m}">${m[0].toUpperCase() + m.slice(1)}</button>`).join("")}</div></section>
  </div>`;
}

function inspectPart(ws) {
  const r = ws.real;
  const src = ws.doc.source;
  return `<div class="insp">
    <div class="insp-head"><span class="kind">Source part</span></div>
    <h2>${esc(src.filename)}</h2>
    <dl class="dims"><dt>Content hash</dt><dd class="mono" title="${esc(src.contentHash)}">${esc(src.contentHash.slice(0, 22))}…</dd><dt>Bytes</dt><dd>${r.sourceBytes ?? "—"}</dd>
      <dt>Selected part</dt><dd>${esc(src.selectedPart)}</dd><dt>Features</dt><dd>${ws.doc.features.length} detected</dd></dl>
    <p class="small">${esc(r.sample.description)}</p>
    <p class="small muted">The served STEP bytes matched the sample's sha256 and the engine's detection is bound to them. The 3D view draws the mesh from that detection.</p>
    <section><h3>Scene coordinates</h3>${renderScene(ws)}</section>
  </div>`;
}

// Whether the drawn part, stock, vise and current posted paths share the one setup frame.
export function sceneOf(ws) {
  const pathFrames = ws.real.currentPaths?.geometry?.frames || [];
  return sceneBinding({ doc: ws.doc, sample: ws.real.sample, bbox: ws.part.bbox, pathFrames });
}

function renderScene(ws) {
  const scene = sceneOf(ws);
  const programs = ws.real.current ? (ws.real.current.result.programs || []).filter((p) => typeof p.nc === "string") : [];
  const holes = [...ws.part.features.values()].filter((f) => f.family === "hole" && f.center);
  const diag = sampleDiagnostics({ doc: ws.doc, holes, programs });
  return `<ul class="evidence scene">${scene.checks.map((c) => `<li class="${c.ok ? "" : "bad"}">${c.ok ? "✓" : "✗"} ${esc(c.text)}</li>`).join("")}</ul>
    <p class="small muted">Exact identity of what is drawn (one setup frame, applied once). Not a clearance or machining check; the engine's fixture verification is the clearance authority.${ws.real.currentPaths ? "" : " The path frame appears once the current revision has posted paths."}</p>
    ${diag.length ? `<details class="diag"><summary>Sample diagnostics (heuristic)</summary><ul class="evidence">${diag.map((d) => `<li>${esc(d.text)}</li>`).join("")}</ul>
      <p class="small muted">Read from the NC text. Not a gate and not proof of alignment: bored, excluded or partly generated holes may have no plunge, and roughing may feed through air outside the stock.</p></details>` : ""}`;
}

function inspectNothing(ws) {
  const r = ws.real;
  const facing = ws.doc.operations.find((op) => op.id === r.facingId);
  return `<div class="insp empty-state">
    <h2>${esc(r.sample.name)}</h2>
    <p>${esc(r.sample.description)}</p>
    <ol class="steps">
      <li>Review the operations, e.g. ${facing ? `<button type="button" class="link" ${sel("operation", facing.id)}>Facing</button>` : "the facing operation"}. Keep the engine's tool or choose another; your choice shows in orange with ↺ Auto to undo it.</li>
      <li>Press <b>Generate</b> below. The real engine runs in a worker; edits cancel it.</li>
      <li>Read what the engine reports for each operation and check (each states its own scope), and adjust from those results.</li>
      <li>Save, then Reopen: ids, tools and the vise come back; the result does not.</li>
      <li>Generate again: the posted paths appear in the view. Then download the checked run (.zip: exact NC + report).</li>
    </ol>
    <p class="small muted">Keys: Ctrl+Z / Ctrl+Shift+Z undo/redo · Ctrl+S save · F fit · 1–4 views · Esc deselect.</p>
  </div>`;
}

// ---- drawer: generate & verify, program, requests --------------------------------------------

export function renderRealDrawer(ws, tab) {
  const r = ws.real;
  const st = r.status;
  const p = r.progress;
  const stateText = {
    never: "Not generated yet.", pending: `Generating r${r.pending?.stamp.projectRevision}: ${p?.stage || "queued"}${p?.progress?.total > 1 ? ` ${p.progress.completed}/${p.progress.total}` : ""}…`,
    current: `Current: generated for r${ws.revision}.`, stale: `Stale: the last result was for r${r.last?.stamp.projectRevision}; the project is at r${ws.revision}. Generate again.`,
    failed: `Failed for r${ws.revision}.`,
  }[st];
  const tabs = [["verify", "Generate & verify"], ["program", "LinuxCNC program"], ["requests", "Requests"]];
  const head = `<div class="drawer-head">
    <div class="tabs" role="tablist">${tabs.map(([k, label]) => `<button type="button" role="tab" class="${tab === k ? "on" : ""}" data-tab="${k}">${label}</button>`).join("")}</div>
    <span class="gen-state ${st}">${esc(stateText)}</span>
    <span class="spacer"></span>
    ${st === "pending" ? `<button type="button" data-cancel-generate>Cancel</button>` : ""}
    <button type="button" class="primary-action" data-generate ${st === "pending" ? "disabled" : ""}>${st === "current" ? "Regenerate" : "Generate"}</button>
  </div>`;
  if (tab === "program") return `${head}<div class="drawer-body program">${renderProgram(ws)}</div>`;
  if (tab === "requests") return `${head}<div class="drawer-body jobs">${renderRequests(ws)}</div>`;
  return `${head}<div class="drawer-body verify">${renderVerify(ws)}</div>`;
}

function renderVerify(ws) {
  const r = ws.real;
  const st = r.status;
  if (st === "failed") {
    const f = r.currentFailure;
    return `<div class="errorbox"><b>The engine did not generate this revision.</b> <span class="mono">${esc(f?.error?.code || "")}</span> ${esc(f?.error?.message || "")}
      <p class="small">Nothing is exportable. There is no fallback to the demo adapter.</p></div>`;
  }
  const cur = r.current;
  const shown = cur || (st === "stale" || st === "pending" ? (r.last ? { result: r.last.result, stamp: r.last.stamp } : null) : null);
  if (!shown) return `<p class="empty">${st === "pending" ? "Generating with the real engine…" : "Nothing generated for this revision. Press Generate."}</p>`;
  const res = shown.result;
  const stale = !cur;
  const outcomes = res.operationOutcomes || [];
  const opName = (id) => { const op = ws.doc.operations.find((o) => o.id === id); return op ? realOpLabel(ws, op) : shortId(id); };
  return `${stale ? `<p class="stalebox">Showing the result for r${shown.stamp.projectRevision}, which is <b>stale</b>: the project has changed since. It cannot be exported.</p>` : ""}
    <div class="verify-grid ${stale ? "stale" : ""}">
      <section><h3>Result</h3>
        <dl class="dims"><dt>Status</dt><dd>${esc(res.status)}</dd><dt>Post error</dt><dd>${esc(res.post_error ?? "none")}</dd>
          <dt>Export</dt><dd>${res.export?.eligible ? "eligible" : "not eligible"} · ${esc(res.export?.dialect)} · ${esc(res.export?.units)}</dd>
          <dt>Request</dt><dd class="mono">${esc(shown.stamp.requestId)}</dd></dl>
        <table class="outcomes"><tbody>${outcomes.map((o) => `<tr><td>${esc(opName(o.id))}</td><td>${outcomeBadge(o)}</td><td class="small">${esc(o.reason || "")}</td></tr>`).join("")}</tbody></table>
      </section>
      ${(res.programs || []).map((p) => renderChecks(ws, p, cur ? programFixtureState(ws, p) : null, stale, res.status)).join("")}
      ${renderPaths(ws)}
      ${cur ? `<section><h3>Scene coordinates</h3>${renderScene(ws)}</section>` : ""}
      <section><h3>Not established here</h3>
        <ul class="evidence">
          <li>Whole-part remaining material: ${say((res.programs || [])[0]?.verification?.remainingMaterial)} — the finished shape is not checked against the model.</li>
          <li>Whole-program intent: ${say((res.programs || [])[0]?.checks?.general_whole_program_intent)}.</li>
          <li>Controller execution: ${say((res.programs || [])[0]?.checks?.controller_execution)}. Machine, post-processor and physical setup acceptance are not established by this build.</li>
        </ul>
        ${(res.export?.limitations || []).length ? `<p class="small"><b>Engine's export limitations:</b></p><ul class="evidence">${res.export.limitations.map((l) => `<li>${esc(l)}</li>`).join("")}</ul>` : ""}
        ${renderProbes(ws)}
      </section>
    </div>`;
}

function renderChecks(ws, p, fx, stale, jobStatus) {
  const v = p.verification || {};
  const c = p.checks || {};
  const row = (k, value) => `<dt>${esc(k)}</dt><dd>${esc(value ?? "—")}</dd>`;
  const prefix = jobStatus !== "complete" ? ` Only this emitted prefix was checked; the job is ${esc(jobStatus)}.` : "";
  return `<section><h3>Engine checks · setup ${esc(shortId(p.setup))}</h3>
    <p class="${!stale && fx?.tone === "ok" && !prefix ? "okbox" : "warnbox"}"><b>Vise (fixture) clearance:</b> ${stale ? "stale" : esc(fx?.text)}.${stale ? "" : prefix}</p>
    <dl class="dims">
      ${row("Fixture bodies", v.fixtureBodies)}${row("Motions", p.motions)}${row("Clear motions", v.clearMotions)}${row("Uncertain motions", v.uncertainMotions)}
      ${row("Uncertain material reports", v.uncertainMaterialReports)}${row("Motion readback", c.motion_readback)}
      ${row("Restricted LinuxCNC modal readback", c.restricted_linuxcnc_modal_readback)}${row("Lines checked", c.lines_checked)}
    </dl>
    <p class="small"><b>Scope (engine's words):</b> ${esc(v.scope || "not reported")}</p>
  </section>`;
}

// The sample's fixture-check probes are diagnostics of the checker, not machining.
function renderProbes(ws) {
  const cases = ws.real.sample.verificationCases || [];
  if (!cases.length) return "";
  return `<p class="small muted">Diagnostic probes in the sample (${cases.map((c) => esc(c.id)).join(", ")}) test the fixture checker itself. They are not run here and are never exported (export: false).</p>`;
}

function renderProgram(ws) {
  const r = ws.real;
  const ex = r.exportState();
  if (!ex.ok) {
    const why = ex.code === "EXPORT_INELIGIBLE" ? "The current result is not eligible for LinuxCNC export (see Generate & verify)."
      : r.status === "pending" ? "Generating: export is disabled until the result for this revision is accepted."
        : r.status === "stale" ? `The last program was generated for r${r.last?.stamp.projectRevision}; the project is at r${ws.revision}. Generate again to export.`
          : "Generate the current project to export.";
    return `<div class="export-off"><b>Export disabled.</b> ${esc(why)} <span class="mono small">${esc(ex.code)}: ${esc(ex.message)}</span></div>`;
  }
  const stamp = r.current.stamp;
  const report = r.reportOf(stamp);
  const prov = report?.artifactProvenance;
  const total = ex.programs.reduce((n, p) => n + p.bytes, 0);
  const head = `<div class="program-head run">
      <b>Checked run · r${stamp.projectRevision}</b>
      <span class="small">${ex.programs.length} program${ex.programs.length === 1 ? "" : "s"} (setup-N.ngc, exact bytes) + report.json, one ZIP from this accepted generation</span>
      <span class="spacer"></span>
      <button type="button" class="primary-action" data-download-run title="One .zip: the exact ${total} NC bytes and the engine's export report for the same generation, rechecked against the current project when packed">Download checked run (.zip)</button>
    </div>`;
  return head + ex.programs.map((p) => {
    const digest = r.digestOf(stamp, p.setup);
    const lines = p.nc.split("\n").length - (p.nc.endsWith("\n") ? 1 : 0);
    return `<div class="program-head">
        <b>LinuxCNC · mm · setup ${esc(shortId(p.setup))}</b>
        <span class="mono small">${p.bytes} bytes · ${lines} lines</span>
      </div>
      <p class="small muted">The exact engine output for r${stamp.projectRevision}, shown in full and packed byte for byte. Not run on a controller or machine.</p>
      <details class="diag"><summary>Diagnostics</summary>
        <dl class="dims">
          <dt>NC sha256</dt><dd class="mono">${esc(digest || "…")}</dd>
          <dt>Request</dt><dd class="mono">${esc(stamp.requestId)} · ${esc(stamp.generationId)}</dd>
          <dt>Engine build</dt><dd>${!report ? "…" : prov?.status === "recorded_in_accepted_result"
            ? `<span class="mono">wasm ${esc(prov.wasmSha256)} · bindings ${esc(prov.bindingsSha256)}</span>`
            : `not recorded in this result <span class="raw">${esc(prov?.status ?? "unavailable")}</span>`}</dd>
        </dl>
      </details>
      <pre class="nc">${esc(p.nc)}</pre>`;
  }).join("");
}

function renderRequests(ws) {
  const r = ws.real;
  return `<p class="small muted">Each request is stamped with the project revision, fingerprint and a fresh generation nonce; the project accepts a result only for the exact document it was started for.</p>
    <table><thead><tr><th>Request</th><th>Rev</th><th>Outcome</th><th>Note</th></tr></thead><tbody>
    ${r.log.map((j) => `<tr><td class="mono">${esc(j.requestId)}</td><td>r${j.revision}</td><td><span class="outcome ${esc(j.status)}">${esc(j.status)}</span></td><td>${esc(j.note)}</td></tr>`).join("") || `<tr><td colspan="4" class="empty">No requests yet.</td></tr>`}
    </tbody></table>`;
}

// ---- viewport toolbar and legend -------------------------------------------------------------

export function renderRealToolbar(ws) {
  const d = ws.view.display;
  const seg = (key, options) => `<div class="seg">${options.map(([v, label]) => `<button type="button" class="${d[key] === v || (d[key] == null && v === "solid") ? "on" : ""}" data-display="${key}" data-value="${v}">${label}</button>`).join("")}</div>`;
  return `
    <div class="seg">${["iso", "top", "front", "right"].map((v, i) => `<button type="button" data-view="${v}" title="${v} view (${i + 1})">${v[0].toUpperCase() + v.slice(1)}</button>`).join("")}<button type="button" data-view="fit" title="Fit (F)">Fit</button></div>
    <span class="tb-label">Vise</span>${seg("fixtures", [["solid", "Solid"], ["ghost", "Ghost"], ["hidden", "Hide"]])}
    <button type="button" class="${d.stock ? "on" : ""}" data-display="stock" data-value="${!d.stock}">Stock</button>
    ${renderPathToggles(ws)}`;
}

// Path display filters. They change visibility only; disabled until current paths exist.
function renderPathToggles(ws) {
  const d = ws.view.display;
  const off = ws.real.currentPaths?.geometry ? "" : " disabled";
  const toggle = (key, label, title) => `<button type="button" class="${d[key] !== false ? "on" : ""}" data-display="${key}" data-value="${d[key] === false}" title="${esc(title)}"${off}>${label}</button>`;
  return `<span class="tb-label">Posted NC</span>
    ${toggle("paths", "Paths", "Show the posted paths of the current accepted result")}
    ${toggle("pathRapids", "Rapid (G0)", "Posted G0 rapid moves")}
    ${toggle("pathFeeds", "Feed (G1/G2/G3)", "Posted feed moves. They do not show whether a move cut, linked or plunged.")}`;
}

// paths: the viewport layer's describe() for what it is drawing now, or null.
export function renderRealLegend(ws, paths = null) {
  const fixtures = ws.view.display.fixtures || "solid";
  const fx = fixtureState(ws);
  const p = pathState(ws);
  return `${fixtures !== "hidden" ? `<span class="lg fixture">Vise: project solids · engine check ${esc(fx.text)}</span>` : ""}
    ${paths ? `<span class="lg paths" title="${esc(paths.lines.join("\n"))}"><b>${esc(paths.title)}</b> · <i class="sw rapid"></i>Rapid (G0) <i class="sw feed"></i>Feed (G1/G2/G3) · ${esc(paths.status)}</span>`
      : `<span class="lg">${esc(p.text)}</span>`}`;
}

// Why posted paths are or are not drawn for the current revision, in words.
export function pathState(ws) {
  const r = ws.real;
  const st = r.status;
  if (st === "pending") return { drawn: false, text: "No paths drawn: generating; the previous paths were cleared" };
  if (st === "stale") return { drawn: false, text: "No paths drawn: the project changed after the last result; generate again" };
  if (st === "failed") return { drawn: false, text: "No paths drawn: generation failed for this revision" };
  if (st === "never") return { drawn: false, text: "No paths drawn: not generated yet" };
  const c = r.currentPaths;
  if (!c) return { drawn: false, text: "No paths drawn: the current result was not decoded" };
  if (c.error) return { drawn: false, text: `No paths drawn: ${c.error.message}`, error: c.error };
  return { drawn: true, text: c.geometry.diagnosticOnly ? "Posted paths: diagnostic only" : "Posted paths of the current accepted result", geometry: c.geometry };
}

function renderPaths(ws) {
  const p = pathState(ws);
  if (!p.drawn) return `<section><h3>Posted paths</h3><p class="${p.error ? "warnbox" : "muted"}">${esc(p.text)}${p.error ? ` <span class="raw">${esc(p.error.code)}</span>` : ""}</p>
    ${p.error ? `<p class="small muted">A posted program the display decoder does not support is not drawn at all; nothing is approximated or invented.</p>` : ""}</section>`;
  const g = p.geometry;
  const rapid = g.moveCodes.reduce((n, c) => n + (c === 0 ? 1 : 0), 0);
  return `<section><h3>Posted paths</h3>
    <p>${g.diagnosticOnly ? `<b>Diagnostic only</b>: generation status ${esc(g.generationStatus ?? "unknown")}, export ${g.exportEligible ? "eligible" : "not eligible"}. Shows the posted prefix the engine emitted; it is not a complete job and is not exportable.`
      : `From the posted LinuxCNC NC of the current accepted result (status ${esc(g.generationStatus)}).`}</p>
    <dl class="dims"><dt>Segments</dt><dd>${g.moveCodes.length} (${rapid} rapid G0, ${g.moveCodes.length - rapid} feed G1/G2/G3)</dd>
      <dt>Posted motions</dt><dd>${g.motions.length}</dd>
      <dt>Placed with</dt><dd>${g.frames.map((f) => `accepted frame origin ${v3(f.originModel)} (setup ${esc(shortId(f.setupId))})`).join("; ")}, once</dd>
      <dt>Operations</dt><dd>${g.programs.map((pr) => pr.operationAttribution === "explicit-source-ranges-one-block-per-motion" ? "attributed per posted motion" : `not attributed <span class="raw">${esc(pr.operationAttribution)}</span>`).join("; ")}</dd>
      <dt>Cut / link / plunge</dt><dd>not available from posted NC <span class="raw">not_configured</span></dd></dl>
    ${g.omissions.length ? `<p class="small"><b>${g.omissions.length} start pose${g.omissions.length === 1 ? "" : "s"} not in the NC</b> (initial and tool-change): no connecting segment drawn.</p>
      <details class="diag"><summary>Omissions</summary><ul class="evidence">${g.omissions.map((o) => `<li>NC line ${o.ncLine}: ${esc(o.reason)}</li>`).join("")}</ul></details>` : ""}
    <ul class="evidence">${g.limitations.map((l) => `<li>${esc(l)}</li>`).join("")}</ul>
  </section>`;
}
