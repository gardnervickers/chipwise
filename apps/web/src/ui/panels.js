// The panels around the viewport, rendered from the workspace as HTML strings. Controls carry
// data-* attributes; main.js handles them by delegation.
import { KINDS, KIND_PARAMS, PARAMS } from "../core/tools.js";
import { opKind, operationLabel, param, projectName, regionDef, regionMode, regionName, setupName, shortId, val } from "../core/model.js";
import { fmt } from "../core/checks.js";

export const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
const json = (o) => esc(JSON.stringify(o));
const doAttr = (action) => `data-do="${json(action)}"`;
const sel = (kind, id) => `data-select="${esc(kind)}" data-id="${esc(id)}"`;
const isSel = (ws, kind, id) => ws.selection?.kind === kind && ws.selection.id === id;
const SEV = { error: "Error", warning: "Warning", info: "Note" };

// ---- top bar --------------------------------------------------------------------------------

export function renderTopbar(ws) {
  return {
    name: projectName(ws.doc),
    saveState: ws.dirty ? (ws.savedAt ? "● Unsaved changes" : "● Not saved yet") : `Saved ${new Date(ws.savedAt).toLocaleTimeString()}`,
    chips: `
      <span class="chip demo" title="${esc(ws.compute.info.note)}">Sample data · demo adapter · illustrative, not computed</span>
      <span class="chip off" title="This is the illustrative demo shell (?demo). Open the page without ?demo for the real engine.">Real engine: not used here</span>
      <span class="chip warn" title="The vise boxes are drawn from the sample's transforms; no planner fixture check has run">Vise clearance: not checked</span>
      <span class="chip off" title="Only LinuxCNC is targeted. No program is generated or posted in this build.">LinuxCNC · no export</span>`,
  };
}

// ---- program tree ----------------------------------------------------------------------------

export function renderTree(ws) {
  const ctx = ws.ctx;
  const out = [];
  const part = ws.part;
  out.push(`<button type="button" class="row part ${isSel(ws, "part", "part") ? "selected" : ""}" ${sel("part", "part")}>
    <span class="ico">▣</span><span class="grow"><b>${esc(part.filename)}</b><small>${esc(part.partName)} · frozen sample analysis</small></span></button>`);
  for (const setup of ws.doc.setups) {
    const ops = ctx.opsOf(setup.id);
    out.push(`<div class="setup">
      <button type="button" class="row setup-row ${isSel(ws, "setup", setup.id) ? "selected" : ""}" ${sel("setup", setup.id)}>
        <span class="ico">⌖</span><span class="grow"><b>${esc(setupName(setup))}</b><small>${ops.length} operations · ${esc(shortId(setup.id))}</small></span></button>
      <div class="group-head">Operations <button type="button" class="mini" data-menu="add-op" data-setup="${esc(setup.id)}" title="Add an operation to this setup">+ Add</button></div>`);
    if (!ops.length) out.push(`<p class="empty">No operations. Add one, or apply a suggestion from the issues.</p>`);
    ops.forEach((op, n) => {
      const issues = ws.issuesFor("operation", op.id);
      const worst = issues.find((i) => i.severity === "error") ? "error" : issues.find((i) => i.severity === "warning") ? "warning" : issues.length ? "info" : "";
      const overrides = ["tool", "strategy", ...(KIND_PARAMS[opKind(op)] || [])].filter((k) => param(ctx, op, k).overridden).length;
      const tool = ctx.tool(param(ctx, op, "tool").value);
      const pv = ws.previews.get(op.id);
      out.push(`<button type="button" class="row op ${isSel(ws, "operation", op.id) ? "selected" : ""} ${op.enabled ? "" : "excluded"}" ${sel("operation", op.id)}>
        <span class="num">${n + 1}</span>
        <span class="grow"><b>${esc(operationLabel(ctx, op))}</b><small>${tool ? `T${tool.number} ${esc(tool.label)}` : "no tool"}${op.enabled ? "" : " · excluded"}</small></span>
        ${overrides ? `<span class="tag user" title="${overrides} value${overrides > 1 ? "s" : ""} set by you">✎${overrides}</span>` : ""}
        ${pv?.status === "running" ? `<span class="tag pv" title="Sketching">…</span>` : ""}
        ${worst ? `<span class="dot ${worst}" title="${issues.length} issue${issues.length > 1 ? "s" : ""}${ws.check.status === "current" ? "" : " (older check)"}"></span>` : ""}
      </button>`);
    });
    const regions = ctx.regionsOf(setup.id);
    out.push(`<div class="group-head">Regions <button type="button" class="mini" data-mode="draw" data-setup="${esc(setup.id)}" title="Draw a region on this setup's Z0 plane (R)">+ Draw</button></div>`);
    if (!regions.length) out.push(`<p class="empty">No regions. Draw one to machine or protect an area by hand.</p>`);
    for (const r of regions) {
      const used = ws.doc.operations.filter((o) => o.regionIds.includes(r.id)).length;
      const visible = ws.regionVisible(r.id);
      out.push(`<div class="row-wrap"><button type="button" class="row region ${isSel(ws, "region", r.id) ? "selected" : ""}" ${sel("region", r.id)}>
        <span class="swatch ${regionMode(r)}"></span><span class="grow"><b>${esc(regionName(r))}</b><small>${regionMode(r) === "avoid" ? "Avoid" : "Machine"} · yours · ${used ? `used by ${used}` : "unused"}</small></span></button>
        <button type="button" class="eye ${visible ? "" : "off"}" data-toggle-region="${esc(r.id)}" title="${visible ? "Hide" : "Show"} in the view (view only, not saved in the project)">${visible ? "◉" : "○"}</button></div>`);
    }
    out.push(`<div class="group-head">Fixtures <span class="muted">sample · not checked</span></div>`);
    for (const fx of setup.fixtures || []) {
      out.push(`<button type="button" class="row fixture ${isSel(ws, "fixture", fx.id) ? "selected" : ""}" data-select="fixture" data-id="${esc(fx.id)}" data-setup="${esc(setup.id)}">
        <span class="swatch fixture"></span><span class="grow"><b>${esc(fx.name)}</b><small>${esc(fx.role)} · box ${fx.shape.size.join(" × ")} mm</small></span></button>`);
    }
    out.push(`</div>`);
  }
  out.push(renderFeatureList(ws));
  return out.join("");
}

// Coverage is assignment only: no state here means machined, cut or clear.
const COV_TEXT = { assigned: "Assigned", "at-risk": "Assigned, with issues", partial: "Partly assigned", unassigned: "Not assigned" };

function renderFeatureList(ws) {
  const cov = ws.check.last?.coverage?.features || {};
  const rows = [...ws.ctx.features.values()].map((f) => {
    const c = cov[f.id];
    const ops = ws.doc.operations.filter((o) => o.featureIds.includes(f.id)).length;
    return `<button type="button" class="row feature ${isSel(ws, "feature", f.id) ? "selected" : ""}" ${sel("feature", f.id)}>
      <span class="cov ${c?.status || "unknown"}" title="${esc(c ? `${COV_TEXT[c.status] || c.status} (demo rules; toolpaths not checked)` : "Not checked yet")}"></span>
      <span class="grow"><b>${esc(f.label)}</b><small>${ops ? `${ops} operation${ops > 1 ? "s" : ""}` : "no operation"}</small></span></button>`;
  });
  return `<div class="setup"><div class="group-head">Features <span class="muted">${ws.check.last ? `coverage from check r${ws.check.last.revision}` : "not checked"}</span></div>${rows.join("")}</div>`;
}

// ---- inspector -------------------------------------------------------------------------------

export function renderInspector(ws) {
  const s = ws.selection;
  const ctx = ws.ctx;
  if (s?.kind === "operation" && ctx.operations.has(s.id)) return inspectOperation(ws, ctx.operations.get(s.id));
  if (s?.kind === "feature" && ctx.features.has(s.id)) return inspectFeature(ws, ctx.feature(s.id));
  if (s?.kind === "region" && ctx.regions.has(s.id)) return inspectRegion(ws, ctx.regions.get(s.id));
  if (s?.kind === "setup" && ctx.setups.has(s.id)) return inspectSetup(ws, ctx.setups.get(s.id));
  if (s?.kind === "fixture") return inspectFixture(ws, s);
  if (s?.kind === "part") return inspectPart(ws);
  return inspectNothing(ws);
}

function issueCallout(ws, kind, id) {
  const focus = ws.focusedIssue && ws.issue(ws.focusedIssue);
  const list = ws.issuesFor(kind, id);
  if (!list.length) return "";
  const stale = ws.check.status !== "current";
  return `<div class="callouts">${list.map((i) => renderIssue(ws, i, { compact: true, focused: focus?.key === i.key, stale })).join("")}</div>`;
}

export function renderIssue(ws, i, { compact = false, focused = false, stale = false, index = null } = {}) {
  const applied = ws.applied.get(i.key);
  // A fix is an edit computed against the checked revision; after any later edit it waits for a
  // recheck (workspace.applySuggestion refuses it too). View-only fixes stay usable.
  const off = (sg) => (!sg.ui && !ws.checkIsCurrent ? ` disabled title="Computed for r${ws.check.last?.revision ?? "?"}; recheck first"` : "");
  return `<article class="issue ${i.severity} ${focused ? "focused" : ""} ${stale ? "stale" : ""}" data-issue-row="${esc(i.key)}">
    <header>${index != null ? `<span class="pin-no ${i.severity}">${index}</span>` : ""}<span class="sev">${SEV[i.severity]}</span>
      <button type="button" class="link title" data-focus-issue="${esc(i.key)}" title="Show it in the view">${esc(i.title)}</button></header>
    ${i.detail && !compact ? `<p>${esc(i.detail)}</p>` : ""}
    ${compact && i.detail ? `<p class="small">${esc(i.detail)}</p>` : ""}
    ${applied ? `<p class="applied">✓ Applied “${esc(applied.label)}” at r${applied.revision}. ${ws.check.status === "running" ? "Rechecking…" : "Recheck to confirm."}</p>`
      : i.suggestions.length ? `<div class="fixes">${i.suggestions.map((sg) => `<button type="button" class="fix" data-suggest="${esc(i.key)}" data-sid="${esc(sg.id)}"${off(sg)}>${esc(sg.label)}</button>`).join("")}</div>` : ""}
  </article>`;
}

function previewStatus(ws, op) {
  const e = ws.previews.get(op.id);
  const text = {
    idle: "No sketch yet.", running: "Sketching…", stale: "Inputs changed: the old sketch is grey until re-sketched.",
    current: e?.result?.ok ? `Sketch shown: ${e.result.stats.segments} segments${e.fromCache ? " (from cache)" : ""}.` : "", failed: e?.result?.error || "Sketch unavailable.",
  }[e?.status || "idle"];
  return `<div class="pv-status ${e?.status || "idle"}"><span class="badge preview">Illustrative</span> ${esc(text)}
    <small>A sketch from the demo adapter, not a computed toolpath. Nothing is posted.</small>
    ${e?.status !== "running" ? `<button type="button" class="mini" data-preview="${esc(op.id)}">Sketch now</button>` : ""}</div>`;
}

function originBadge(p) {
  if (p.overridden) return `<span class="badge user" title="Set by you; stored in the project">Yours</span>`;
  if (p.autoOrigin === "auto") return `<span class="badge auto" title="Suggested by the (fixture) detection">Auto</span>`;
  return `<span class="badge auto" title="Derived from the tool's library data by the demo feeds rule">Auto · tool</span>`;
}

function inspectOperation(ws, op) {
  const ctx = ws.ctx;
  const kind = opKind(op);
  const spec = KINDS[kind];
  const setup = ctx.setups.get(op.setupId);
  const tool = param(ctx, op, "tool"), strategy = param(ctx, op, "strategy");
  const tools = ctx.tools.filter((t) => spec?.tools.includes(t.type));
  const autoTool = ctx.tool(tool.auto);
  const reset = (key) => `<button type="button" class="reset" ${doAttr({ type: "resetParam", opId: op.id, key })} title="Reset to auto">↺ Auto</button>`;
  const focusField = ws.focusedIssue && ws.issue(ws.focusedIssue)?.field;
  const rows = (KIND_PARAMS[kind] || []).map((key) => {
    const p = param(ctx, op, key), meta = PARAMS[key];
    if (p.value == null && p.auto == null) return "";
    return `<div class="field ${p.overridden ? "overridden" : ""} ${focusField === key ? "focus" : ""}">
      <label for="p-${key}">${meta.label}</label>
      <div class="input-unit"><input id="p-${key}" type="number" step="${meta.step}" min="${meta.min}" value="${p.value ?? ""}" data-param="${esc(key)}" data-op="${esc(op.id)}" data-fk="p-${key}"><span>${meta.unit}</span></div>
      <div class="meta">${originBadge(p)}${p.overridden ? `<span class="was">auto ${fmt(p.auto, meta.digits)} ${meta.unit}</span>${reset(key)}` : ""}</div>
    </div>`;
  }).join("");
  const anyOverride = ["tool", "strategy", ...(KIND_PARAMS[kind] || [])].some((k) => param(ctx, op, k).overridden);
  const features = op.featureIds.map((id) => ctx.feature(id)).filter(Boolean);
  const regions = op.regionIds.map((id) => ctx.regions.get(id)).filter(Boolean);
  const picking = ws.mode.type === "pick" && ws.mode.opId === op.id;
  const siblings = ctx.opsOf(op.setupId);
  const idx = siblings.indexOf(op);
  return `<div class="insp">
    <div class="insp-head"><span class="kind">${esc(spec?.label || kind)}</span><span class="id" title="${esc(op.id)}">${esc(shortId(op.id))}</span>
      <span class="badge ${op.origin === "detected" ? "auto" : "user"}">${op.origin === "detected" ? "Suggested" : "Added by you"}</span></div>
    <input class="title-input" value="${esc(val(op, "name") || "")}" placeholder="${esc(operationLabel(ctx, { ...op, values: { ...op.values, name: undefined } }))}" data-op-name="${esc(op.id)}" data-fk="op-name" aria-label="Operation name">
    <p class="muted small">${esc(setupName(setup))} · step ${idx + 1} of ${siblings.length}</p>
    ${issueCallout(ws, "operation", op.id)}
    <label class="toggle"><input type="checkbox" ${op.enabled ? "checked" : ""} data-enabled="${esc(op.id)}"> Include in the program</label>

    <section><h3>Tool</h3>
      <div class="field ${tool.overridden ? "overridden" : ""} ${focusField === "tool" ? "focus" : ""}">
        <select data-tool="${esc(op.id)}" data-fk="tool" aria-label="Tool">
          ${tools.map((t) => `<option value="${esc(t.id)}" ${t.id === tool.value ? "selected" : ""}>T${t.number} · ${esc(t.label)}${t.id === tool.auto ? " (auto)" : ""}</option>`).join("")}
          ${tools.some((t) => t.id === tool.value) ? "" : `<option selected value="">${esc(tool.value || "none")}</option>`}
        </select>
        <div class="meta">${originBadge(tool)}${tool.overridden ? `<span class="was">auto ${esc(autoTool ? `T${autoTool.number} ${autoTool.label}` : "none")}</span>${reset("tool")}` : ""}</div>
      </div>
      <div class="field ${strategy.overridden ? "overridden" : ""} ${focusField === "strategy" ? "focus" : ""}">
        <label>Strategy</label>
        <select data-strategy="${esc(op.id)}" data-fk="strategy" aria-label="Strategy">
          ${Object.entries(spec?.strategies || {}).map(([k, label]) => `<option value="${esc(k)}" ${k === strategy.value ? "selected" : ""}>${esc(label)}${k === strategy.auto ? " (auto)" : ""}</option>`).join("")}
        </select>
        <div class="meta">${originBadge(strategy)}${strategy.overridden ? `<span class="was">auto ${esc(spec?.strategies[strategy.auto] || strategy.auto)}</span>${reset("strategy")}` : ""}</div>
      </div>
    </section>

    <section><h3>Feeds and speeds ${anyOverride ? `<button type="button" class="mini" ${doAttr({ type: "resetParam", opId: op.id })}>↺ Reset all to auto</button>` : ""}</h3>
      ${rows}
      <p class="small muted">Auto values come from the demo tool library through a placeholder rule, not a feeds model. Your values are kept until you reset them.</p>
    </section>

    <section><h3>Geometry <button type="button" class="mini ${picking ? "on" : ""}" data-mode="${picking ? "select" : "pick"}" data-op="${esc(op.id)}">${picking ? "Done picking" : "Pick in view"}</button></h3>
      ${features.length || regions.length ? "" : `<p class="empty">Nothing assigned. Pick features in the view.</p>`}
      <div class="chips-list">
        ${features.map((f) => `<span class="gchip"><button type="button" class="link" ${sel("feature", f.id)}>${esc(f.label)}</button><button type="button" class="x" ${doAttr({ type: "unassignFeature", opId: op.id, featureId: f.id })} title="Remove from this operation">×</button></span>`).join("")}
        ${regions.map((r) => `<span class="gchip region ${regionMode(r)}"><button type="button" class="link" ${sel("region", r.id)}>${esc(regionName(r))}</button><button type="button" class="x" ${doAttr({ type: "dissociateRegion", opId: op.id, regionId: r.id })} title="Stop using this region">×</button></span>`).join("")}
      </div>
    </section>

    <section><h3>Preview</h3>${previewStatus(ws, op)}</section>

    <div class="actions">
      <button type="button" ${doAttr({ type: "moveOperation", opId: op.id, by: -1 })} ${idx === 0 ? "disabled" : ""}>↑ Earlier</button>
      <button type="button" ${doAttr({ type: "moveOperation", opId: op.id, by: 1 })} ${idx === siblings.length - 1 ? "disabled" : ""}>↓ Later</button>
      <button type="button" ${doAttr({ type: "duplicateOperation", opId: op.id })}>Duplicate</button>
      <button type="button" class="danger" ${doAttr({ type: "deleteOperation", opId: op.id })} title="Delete (undo restores it)">Delete</button>
    </div>
  </div>`;
}

function inspectFeature(ws, f) {
  const ctx = ws.ctx;
  const cov = ws.check.last?.coverage?.features?.[f.id];
  const setup = ws.doc.setups.find((s) => (s.frame.zAxis[2] > 0 ? "top" : "back") === f.side);
  const ops = setup ? ctx.opsOf(setup.id) : [];
  const dims = Object.entries(f.dims || {}).map(([k, v]) => `<dt>${esc(k)}</dt><dd>${typeof v === "number" ? `${fmt(v)} mm` : esc(v)}</dd>`).join("");
  return `<div class="insp">
    <div class="insp-head"><span class="kind">Feature · ${esc(f.family)}</span><span class="id" title="${esc(f.id)}">${esc(shortId(f.id))}</span><span class="badge auto">Detected</span></div>
    <h2>${esc(f.label)}</h2>
    ${f.missing ? `<p class="warnbox">Geometry unresolved (${esc(f.status)}). The reference is kept.</p>` : `<dl class="dims">${dims}</dl>`}
    ${issueCallout(ws, "feature", f.id)}
    <section><h3>Coverage</h3>${cov ? `<p><span class="cov ${cov.status}"></span> ${esc(COV_TEXT[cov.status] || cov.status)}${ws.check.status === "current" ? "" : " (older check)"}</p>
      <ul class="evidence">${cov.evidence.map((e) => `<li>${esc(e.note)}</li>`).join("") || "<li>No operation or region covers it.</li>"}</ul>
      <p class="small muted">Demo rules: assignment and region containment, not material-removal simulation.</p>` : `<p class="muted">Not checked yet.</p>`}</section>
    <section><h3>Machined by</h3>
      ${ops.length ? ops.map((op) => `<label class="toggle"><input type="checkbox" ${op.featureIds.includes(f.id) ? "checked" : ""} data-assign="${esc(op.id)}" data-feature="${esc(f.id)}"> ${esc(operationLabel(ctx, op))}</label>`).join("") : `<p class="empty">No operations in this setup.</p>`}
    </section>
    ${setup && !f.missing && f.family !== "face" ? `<div class="actions"><button type="button" ${doAttr({ type: "regionFromFeature", setupId: setup.id, featureId: f.id, mode: "machine" })}>Region from outline</button></div>` : ""}
  </div>`;
}

function inspectRegion(ws, r) {
  const ctx = ws.ctx;
  const def = regionDef(r);
  const setup = ctx.regionSetup(r);
  const ops = setup ? ctx.opsOf(setup.id) : [];
  const pts = def.points;
  return `<div class="insp">
    <div class="insp-head"><span class="kind">Region</span><span class="id" title="${esc(r.id)}">${esc(shortId(r.id))}</span><span class="badge user">Yours</span></div>
    <input class="title-input" value="${esc(regionName(r))}" data-region-name="${esc(r.id)}" data-fk="region-name" aria-label="Region name">
    <p class="muted small">${esc(setup ? setupName(setup) : "no setup")} · drawn by you, kept whatever detection or previews do</p>
    ${issueCallout(ws, "region", r.id)}
    <section><h3>Purpose</h3>
      <div class="seg">${["machine", "avoid"].map((m) => `<button type="button" class="${regionMode(r) === m ? "on" : ""}" ${doAttr({ type: "setRegion", regionId: r.id, patch: { mode: m } })}>${m === "machine" ? "Machine this area" : "Keep tools out"}</button>`).join("")}</div>
      <label class="toggle"><input type="checkbox" ${ws.regionVisible(r.id) ? "checked" : ""} data-toggle-region="${esc(r.id)}"> Show in the view <small class="muted">(view only)</small></label>
    </section>
    <section><h3>Depth <small class="muted">setup Z, mm</small></h3>
      <div class="pair">
        <div class="field"><label>Top Z</label><div class="input-unit"><input type="number" step="0.1" value="${def.top}" data-region-field="top" data-region="${esc(r.id)}" data-fk="r-top"><span>mm</span></div></div>
        <div class="field"><label>Floor Z</label><div class="input-unit"><input type="number" step="0.1" value="${def.floor}" data-region-field="floor" data-region="${esc(r.id)}" data-fk="r-floor"><span>mm</span></div></div>
      </div>
    </section>
    <section><h3>Boundary <small class="muted">${pts.length} vertices · drag handles in the view</small></h3>
      <table class="verts"><thead><tr><th>#</th><th>X mm</th><th>Y mm</th><th></th></tr></thead><tbody>
      ${pts.map((p, i) => `<tr><td>${i + 1}</td>
        <td><input type="number" step="0.5" value="${p[0]}" data-vertex="${i}" data-axis="0" data-region="${esc(r.id)}" data-fk="v-${i}-0"></td>
        <td><input type="number" step="0.5" value="${p[1]}" data-vertex="${i}" data-axis="1" data-region="${esc(r.id)}" data-fk="v-${i}-1"></td>
        <td><button type="button" class="x" ${doAttr({ type: "deleteVertex", regionId: r.id, index: i })} ${pts.length <= 3 ? "disabled" : ""} title="Remove vertex">×</button></td></tr>`).join("")}
      </tbody></table>
    </section>
    <section><h3>Used by</h3>
      ${ops.map((op) => `<label class="toggle"><input type="checkbox" ${op.regionIds.includes(r.id) ? "checked" : ""} data-use-region="${esc(r.id)}" data-op="${esc(op.id)}"> ${esc(operationLabel(ctx, op))}</label>`).join("") || `<p class="empty">No operations.</p>`}
      ${regionMode(r) === "machine" && setup ? `<button type="button" class="mini" ${doAttr({ type: "addOperation", setupId: setup.id, kind: "pocket", regionIds: [r.id] })}>+ Pocket operation for this region</button>` : ""}
    </section>
    <div class="actions"><button type="button" class="danger" ${doAttr({ type: "deleteRegion", regionId: r.id })}>Delete region</button></div>
  </div>`;
}

function inspectSetup(ws, s) {
  const f = s.frame;
  const v = (a) => `(${a.map((x) => fmt(x, 3)).join(", ")})`;
  return `<div class="insp">
    <div class="insp-head"><span class="kind">Setup</span><span class="id" title="${esc(s.id)}">${esc(shortId(s.id))}</span><span class="badge auto">Sample</span></div>
    <h2>${esc(setupName(s))}</h2>
    <p class="small">${esc(val(s, "note") || "")}</p>
    <dl class="dims"><dt>Origin (model)</dt><dd>${v(f.origin)} mm</dd><dt>X axis</dt><dd>${v(f.xAxis)}</dd><dt>Y axis</dt><dd>${v(f.yAxis)}</dd><dt>Z axis</dt><dd>${v(f.zAxis)}</dd>
      <dt>Target</dt><dd>LinuxCNC (fictional demo profile)</dd><dt>Fixtures</dt><dd>${(s.fixtures || []).length} boxes from the sample</dd></dl>
    <p class="warnbox">Vise boxes are drawn from the sample's transforms. Clearance to the vise is not checked by the demo adapter; the real engine's check is in real mode.</p>
    <div class="actions"><button type="button" data-mode="draw" data-setup="${esc(s.id)}">Draw region</button></div>
  </div>`;
}

function inspectFixture(ws, s) {
  const setup = ws.ctx.setups.get(s.setupId) || ws.doc.setups.find((x) => (x.fixtures || []).some((f) => f.id === s.id));
  const fx = (setup?.fixtures || []).find((f) => f.id === s.id);
  if (!fx) return inspectNothing(ws);
  const v = (a) => `(${a.map((x) => fmt(x, 3)).join(", ")})`;
  return `<div class="insp">
    <div class="insp-head"><span class="kind">Fixture · ${esc(fx.role)}</span><span class="id">${esc(fx.id)}</span><span class="badge auto">Sample</span></div>
    <h2>${esc(fx.name)}</h2>
    <dl class="dims"><dt>Box size</dt><dd>${fx.shape.size.join(" × ")} mm (full X × Y × Z)</dd><dt>Centre (setup)</dt><dd>${v(fx.frame.origin)} mm</dd>
      <dt>Axes</dt><dd>X ${v(fx.frame.xAxis)} Y ${v(fx.frame.yAxis)}</dd><dt>Setup</dt><dd>${esc(setupName(setup))}</dd></dl>
    <p class="warnbox">A nominal box from samples/vise-plate.json. Clearance against it is not checked yet: that needs the planner's fixture checks, not this demo adapter.</p>
    <section><h3>Display</h3><div class="seg">${["solid", "ghost", "hidden"].map((m) => `<button type="button" class="${(ws.view.display.fixtures || "solid") === m ? "on" : ""}" data-display="fixtures" data-value="${m}">${m[0].toUpperCase() + m.slice(1)}</button>`).join("")}</div></section>
  </div>`;
}

function inspectPart(ws) {
  const p = ws.part, src = ws.doc.source;
  return `<div class="insp">
    <div class="insp-head"><span class="kind">Source part</span></div>
    <h2>${esc(p.filename)}</h2>
    <dl class="dims"><dt>Content hash</dt><dd class="mono">${esc(src.contentHash.slice(0, 22))}…</dd><dt>Selected part</dt><dd>${esc(src.selectedPart)}</dd>
      <dt>Size</dt><dd>${p.bbox[1].map((v, k) => fmt(v - p.bbox[0][k])).join(" × ")} mm</dd><dt>Features</dt><dd>${ws.ctx.features.size}</dd></dl>
    <p class="small">${esc(p.sample.description)}</p>
    <p class="warnbox">Shown from the frozen sample analysis and mesh. Importing another STEP file needs the real compute module, which is not connected here.</p>
  </div>`;
}

function inspectNothing(ws) {
  const n = ws.issues.length;
  return `<div class="insp empty-state">
    <h2>${esc(projectName(ws.doc))}</h2>
    <p>${esc(ws.part.sample.description)}</p>
    <ol class="steps">
      <li>Pick an operation on the left, or click the part.</li>
      <li>Change its tool, strategy or feeds. Your values show in orange with ↺ Auto to reset.</li>
      <li>Work through the issues below${n ? ` (${n} now)` : ""}: each suggestion is one undoable edit, then the demo check reruns.</li>
      <li>Draw a region (R) to machine or protect an area by hand.</li>
    </ol>
    <p class="small muted">Keys: Ctrl+Z / Ctrl+Shift+Z undo/redo · Ctrl+S save · F fit · 1–4 views · Esc cancel.</p>
  </div>`;
}

// ---- drawer: issues and jobs -----------------------------------------------------------------

export function renderDrawer(ws, tab) {
  const c = ws.check;
  const state = {
    never: "Not checked yet", running: "Checking…", current: `Current for r${c.last?.revision}`,
    stale: `Stale: edits since r${c.last?.revision}`, failed: `Last check failed at r${c.failure?.revision}; showing r${c.last?.revision ?? "–"}`,
  }[c.status];
  const issues = ws.issues;
  const diff = c.diff && c.status === "current" && (c.diff.resolved.length || c.diff.added.length)
    ? `<span class="diff">${c.diff.resolved.length ? `✓ ${c.diff.resolved.length} resolved` : ""}${c.diff.added.length ? ` · ${c.diff.added.length} new` : ""} since r${c.diff.fromRevision}</span>` : "";
  const head = `<div class="drawer-head">
    <div class="tabs" role="tablist">
      <button type="button" role="tab" class="${tab === "issues" ? "on" : ""}" data-tab="issues">Issues <span class="count">${issues.length}</span></button>
      <button type="button" role="tab" class="${tab === "jobs" ? "on" : ""}" data-tab="jobs">Jobs</button>
    </div>
    <span class="check-state ${c.status}"><span class="badge demo">Demo rules</span> ${esc(state)}</span>${diff}
    <span class="spacer"></span>
    <label class="toggle small"><input type="checkbox" ${ws.view.autoCheck ? "checked" : ""} data-auto="autoCheck"> Recheck after edits</label>
    <button type="button" data-recheck ${c.status === "running" ? "disabled" : ""}>Recheck</button>
  </div>`;
  if (tab === "jobs") {
    return `${head}<div class="drawer-body jobs">
      <p class="small muted">Each job is bound to the revision or inputs it was computed from; results for anything older are rejected, never applied. ${esc(ws.compute.info.note)}</p>
      <table><thead><tr><th>Job</th><th>What</th><th>Rev</th><th>Outcome</th><th>Note</th></tr></thead><tbody>
      ${ws.jobs.map((j) => `<tr class="${j.status}"><td class="mono">${esc(j.id)}</td><td>${esc(j.label)}</td><td>r${j.revision}</td><td><span class="outcome ${j.status}">${esc(j.status)}</span></td><td>${esc(j.note)}</td></tr>`).join("") || `<tr><td colspan="5" class="empty">No jobs yet.</td></tr>`}
      </tbody></table>
      <button type="button" class="mini" data-simulate="check">Make the next check fail (demo)</button>
    </div>`;
  }
  const stale = c.status !== "current";
  const body = c.status === "never" && !issues.length ? `<p class="empty">${c.status === "running" ? "Checking…" : "The demo check runs shortly after the project opens."}</p>`
    : issues.length ? issues.map((i, n) => renderIssue(ws, i, { focused: ws.focusedIssue === i.key, stale, index: n + 1 })).join("")
      : `<p class="empty">The demo rules raised no issue${stale ? " at the last check" : ""}. That is not “checked clear”: they only look at assignment, tool fit and region outlines for resolved features of enabled operations${unevaluated(ws)}. Toolpaths, fixture clearance and the machine were not computed.</p>`;
  return `${head}<div class="drawer-body issues">${body}</div>`;
}

// What the demo rules skipped: they are silent about these, which is not the same as clear.
function unevaluated(ws) {
  const missing = [...ws.ctx.features.values()].filter((f) => f.missing).length;
  const excluded = ws.doc.operations.filter((o) => !o.enabled).length;
  const parts = [missing && `${missing} unresolved feature${missing > 1 ? "s" : ""}`, excluded && `${excluded} excluded operation${excluded > 1 ? "s" : ""}`].filter(Boolean);
  return parts.length ? `; not evaluated: ${parts.join(", ")}` : "";
}

// ---- viewport toolbar and legend -------------------------------------------------------------

export function renderToolbar(ws) {
  const d = ws.view.display;
  const seg = (key, options) => `<div class="seg">${options.map(([v, label, title]) => `<button type="button" class="${d[key] === v || (d[key] == null && v === "solid") ? "on" : ""}" data-display="${key}" data-value="${v}" title="${esc(title || "")}">${label}</button>`).join("")}</div>`;
  const mode = ws.mode.type;
  return `
    <div class="seg">${["iso", "top", "front", "right"].map((v, i) => `<button type="button" data-view="${v}" title="${v} view (${i + 1})">${v[0].toUpperCase() + v.slice(1)}</button>`).join("")}<button type="button" data-view="fit" title="Fit (F)">Fit</button></div>
    <span class="tb-label">Vise</span>${seg("fixtures", [["solid", "Solid"], ["ghost", "Ghost"], ["hidden", "Hide"]])}
    <span class="tb-label">Sketches</span>${seg("previews", [["selected", "Selected", "Sketch the selected operation"], ["all", "All"], ["none", "Off"]])}
    <span class="tb-label">Colour</span>${seg("colorBy", [["coverage", "Assignment", "Tint features by whether an operation is assigned to them (demo rules; not a toolpath check)"], ["plain", "Plain"]])}
    <button type="button" class="${d.stock ? "on" : ""}" data-display="stock" data-value="${!d.stock}">Stock</button>
    <span class="spacer"></span>
    <button type="button" class="primary ${mode === "draw" ? "on" : ""}" data-mode="${mode === "draw" ? "select" : "draw"}" title="Draw a region (R)">${mode === "draw" ? "Cancel drawing" : "✎ Draw region"}</button>`;
}

export function renderBanner(ws) {
  const m = ws.mode;
  if (m.type === "draw") {
    const setup = ws.ctx.setups.get(m.setupId);
    return `<b>Drawing a region on ${esc(setupName(setup))} (Z0 plane).</b> Click to add points (${m.points.length} so far) · double-click or Enter to finish · Backspace removes the last point · Esc cancels.
      <span class="seg inline">${["machine", "avoid"].map((v) => `<button type="button" class="${m.regionMode === v ? "on" : ""}" data-draw-mode="${v}">${v === "machine" ? "Machine" : "Avoid"}</button>`).join("")}</span>
      ${m.points.length >= 3 ? `<button type="button" class="mini" data-finish-draw>Finish</button>` : ""}`;
  }
  if (m.type === "pick") {
    const op = ws.ctx.operations.get(m.opId);
    return `<b>Picking geometry for ${esc(operationLabel(ws.ctx, op))}.</b> Click features to add or remove them · Esc or <button type="button" class="mini" data-mode="select">Done</button>`;
  }
  return "";
}

export function renderLegend(ws) {
  const shown = ws.wantedPreviewOps().some((id) => ws.previews.get(id)?.result?.ok);
  const fixtures = ws.view.display.fixtures || "solid";
  return `${shown ? `<span class="lg preview">ILLUSTRATIVE SKETCH · demo adapter · not a computed toolpath</span>` : ""}
    ${fixtures !== "hidden" ? `<span class="lg fixture">Vise: sample boxes · clearance not checked</span>` : ""}
    ${ws.view.display.colorBy === "coverage" && ws.check.last ? `<span class="lg lg-cov"><i class="cov assigned"></i>assigned <i class="cov at-risk"></i>assigned, with issues <i class="cov partial"></i>partly assigned <i class="cov unassigned"></i>unassigned · demo rules, toolpaths not checked${ws.check.status === "current" ? "" : " · older check"}</span>` : ""}`;
}

export function renderAddMenu(setupId) {
  return `<div class="menu" role="menu">${Object.entries(KINDS).map(([k, s]) => `<button type="button" role="menuitem" ${doAttr({ type: "addOperation", setupId, kind: k })}>${esc(s.label)}</button>`).join("")}</div>`;
}
