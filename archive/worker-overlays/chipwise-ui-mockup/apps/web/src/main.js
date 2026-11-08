// Wires the workspace to the page: panels re-render from workspace state, controls dispatch by
// data attribute, the viewport draws the part.
//
// By default the page opens the canonical plate/vise with the real engine (src/real/session.js).
// If that cannot start, start() fails and boot.js says why; the illustrative demo shell opens
// only when asked for explicitly (?demo).
import { buildPlatePart, loadPlateSample } from "./core/sample-part.js";
import { createDemoCompute } from "./core/compute-demo.js";
import { Workspace } from "./core/workspace.js";
import { projectName } from "./core/model.js";
import { openRealSession } from "./real/session.js";
import { renderAddMenu, renderBanner, renderDrawer, renderInspector, renderLegend, renderToolbar, renderTopbar, renderTree } from "./ui/panels.js";
import { renderRealDrawer, renderRealInspector, renderRealLegend, renderRealToolbar, renderRealTopbar, renderRealTree } from "./ui/real-panels.js";

const $ = (id) => document.getElementById(id);

const DEMO_VIEW = { topbar: renderTopbar, tree: renderTree, inspector: renderInspector, drawer: renderDrawer, toolbar: renderToolbar, banner: renderBanner, legend: renderLegend };
const REAL_VIEW = { topbar: renderRealTopbar, tree: renderRealTree, inspector: renderRealInspector, drawer: renderRealDrawer, toolbar: renderRealToolbar, banner: () => "",
  legend: (ws, viewport) => renderRealLegend(ws, viewport?.toolpaths.describe() ?? null) };

export async function start({ base, onProgress = () => {}, demo = false }) {
  let real = null;
  let part;
  if (!demo) {
    try {
      real = await openRealSession({ base, onProgress });
      // Real mode draws the mesh the engine detected from the served STEP bytes (model
      // coordinates); stock, vise and paths come from the project's setup frame.
      part = buildPlatePart(real.sample, real.detected.analysis, real.detected.mesh);
    } catch (error) {
      real?.dispose();
      const failure = new Error(`The real engine could not open the canonical plate/vise project: ${error.message}`);
      failure.realEngine = true;
      failure.cause = error;
      throw failure;
    }
  } else {
    onProgress("Loading the plate sample and its vise…");
    part = await loadPlateSample(base);
  }
  onProgress("Loading the 3D view…");
  const { Viewport } = await import("./ui/viewport.js");
  let storage = null;
  try { storage = window.localStorage; } catch { /* private mode: saving reports it */ }
  const ws = real ? new Workspace({ part, real, storage }) : new Workspace({ part, compute: createDemoCompute({ part }), storage });
  const V = real ? REAL_VIEW : DEMO_VIEW;
  if (ws.savedInfo()) ws.notify("info", "A project is saved in this browser. Reopen restores it.");
  const viewport = new Viewport($("viewport"), ws);
  const ui = { tab: real ? "verify" : "issues", menu: null };
  document.body.classList.toggle("real-mode", Boolean(real));
  document.body.classList.toggle("demo-mode", !real);
  if (real) {
    $("project-name").readOnly = true;
    $("fresh").textContent = "Revert";
    $("fresh").title = "Discard edits and return to the project as detected";
  }

  // ---- rendering -----------------------------------------------------------------------

  const keep = (host, html) => {
    if (host._html === html) return;
    const active = document.activeElement;
    const fk = host.contains(active) ? active.dataset.fk : null;
    const scroll = host.scrollTop;
    // Inner scrollers (drawer bodies, the NC listing) keep their position across re-renders.
    const inner = [...host.querySelectorAll(".drawer-body, pre.nc")].map((el) => [el.className, el.scrollTop, el.scrollLeft]);
    host.innerHTML = html;
    host._html = html;
    host.scrollTop = scroll;
    for (const el of host.querySelectorAll(".drawer-body, pre.nc")) {
      const saved = inner.find(([cls]) => cls === el.className);
      if (saved) { el.scrollTop = saved[1]; el.scrollLeft = saved[2]; }
    }
    if (fk) host.querySelector(`[data-fk="${CSS.escape(fk)}"]`)?.focus();
  };

  const render = () => {
    const top = V.topbar(ws);
    if (document.activeElement !== $("project-name")) $("project-name").value = top.name;
    $("save-state").textContent = top.saveState;
    $("save-state").classList.toggle("dirty", ws.dirty);
    keep($("status-chips"), top.chips);
    $("undo").disabled = !ws.canUndo;
    $("undo").title = ws.canUndo ? `Undo: ${ws.undoLabel} (Ctrl+Z)` : "Nothing to undo";
    $("redo").disabled = !ws.canRedo;
    $("redo").title = ws.canRedo ? `Redo: ${ws.redoLabel} (Ctrl+Shift+Z)` : "Nothing to redo";
    $("reopen").disabled = !ws.savedInfo();
    keep($("tree"), V.tree(ws));
    keep($("inspector"), V.inspector(ws));
    keep($("drawer"), V.drawer(ws, ui.tab));
    keep($("vp-toolbar"), V.toolbar(ws));
    const banner = V.banner(ws);
    $("vp-banner").hidden = !banner;
    keep($("vp-banner"), banner);
    keep($("vp-legend"), V.legend(ws, viewport));
    document.title = `${ws.dirty ? "● " : ""}${real ? top.name : projectName(ws.doc)} · Chipwise${real ? "" : " (demo)"}`;
    if (ui.menu) showMenu(ui.menu);
  };

  let queued = false;
  const schedule = () => {
    if (queued) return;
    queued = true;
    requestAnimationFrame(() => { queued = false; render(); });
  };
  ws.subscribe((e) => {
    if (e.type === "change") schedule();
    if (e.type === "notice") renderNotices();
  });

  const renderNotices = () => {
    $("notices").innerHTML = ws.notices.map((n) => `<div class="notice ${n.tone}" data-notice="${n.id}"><span>${escapeHtml(n.text)}</span><button type="button" data-dismiss="${n.id}" aria-label="Dismiss">×</button></div>`).join("");
    for (const n of ws.notices) {
      if (n.timer) continue;
      n.timer = setTimeout(() => ws.dismiss(n.id), n.tone === "error" ? 9000 : 4500);
    }
  };

  const showMenu = (menu) => {
    document.querySelector(".menu")?.remove();
    const anchor = document.querySelector(`[data-menu="add-op"][data-setup="${CSS.escape(menu.setupId)}"]`);
    if (!anchor) return;
    anchor.insertAdjacentHTML("afterend", renderAddMenu(menu.setupId));
  };

  // ---- controls ----------------------------------------------------------------------------

  const run = (action) => {
    const res = ws.do(action);
    const created = res.createdOperation || res.created;
    if (created) {
      const kind = ws.ctx.operations.has(created) ? "operation" : ws.ctx.regions.has(created) ? "region" : null;
      if (kind) ws.select({ kind, id: created });
    }
    return res;
  };

  document.addEventListener("click", (e) => {
    const t = e.target.closest("button, [data-select]");
    if (!t || t.disabled) {
      if (ui.menu && !e.target.closest(".menu")) { ui.menu = null; document.querySelector(".menu")?.remove(); }
      return;
    }
    const d = t.dataset;
    if (d.menu === "add-op") { ui.menu = ui.menu ? null : { setupId: d.setup }; if (ui.menu) showMenu(ui.menu); else document.querySelector(".menu")?.remove(); e.stopPropagation(); return; }
    if (ui.menu) { ui.menu = null; document.querySelector(".menu")?.remove(); }
    if (d.do) { run(JSON.parse(d.do)); return; }
    if ("generate" in d && real) { generate(); return; }
    if ("cancelGenerate" in d && real) { real.cancel(); return; }
    if ("downloadRun" in d && real) { download(); return; }
    if (d.select) {
      if (ws.mode.type === "pick" && d.select === "feature") { ws.togglePick(d.id); return; }
      ws.select({ kind: d.select, id: d.id, setupId: d.setup }, { frame: d.select !== "part" });
      return;
    }
    if (d.suggest) { ws.applySuggestion(d.suggest, d.sid); return; }
    if (d.focusIssue) { ws.focusIssue(d.focusIssue); return; }
    if (d.toggleRegion && t.tagName === "BUTTON") { ws.toggleRegionVisible(d.toggleRegion); return; }
    if (d.mode === "draw") { ws.startDraw(d.setup || null); return; }
    if (d.mode === "pick") { ws.startPick(d.op); return; }
    if (d.mode === "select") { ws.cancelMode(); return; }
    if (d.drawMode && ws.mode.type === "draw") { ws.mode.regionMode = d.drawMode; schedule(); return; }
    if ("finishDraw" in d) { ws.finishDraw(); return; }
    if (d.display) {
      const v = d.value === "true" ? true : d.value === "false" ? false : d.value;
      ws.setDisplay({ [d.display]: v });
      if (d.display === "fixtures") viewport.update("change");
      return;
    }
    if (d.view) { if (d.view === "fit") viewport.view("iso"); else viewport.view(d.view); return; }
    if (d.tab) { ui.tab = d.tab; render(); return; }
    if ("recheck" in d) { ws.runCheck("manual"); return; }
    if (d.simulate) { ws.compute.simulateFailure(d.simulate); ws.notify("warning", "The next check will fail (demo control). Recheck to see it."); return; }
    if (d.preview) { ws.requestPreview(d.preview); return; }
    if (d.dismiss) { ws.dismiss(d.dismiss); return; }
  });

  document.addEventListener("change", (e) => {
    const t = e.target, d = t.dataset;
    const num = () => {
      const v = Number(t.value);
      if (t.value === "" || !Number.isFinite(v)) { ws.notify("warning", "Enter a number."); render(); return null; }
      return v;
    };
    if (d.realTool) { if (t.value) run({ type: "setTool", opId: d.realTool, toolId: t.value }); return; }
    if (d.param) {
      const v = num();
      if (v == null) return;
      if (v < Number(t.min || 0)) { ws.notify("warning", `Must be at least ${t.min}.`); t.value = ""; render(); return; }
      run({ type: "setParam", opId: d.op, key: d.param, value: v });
    } else if (d.tool) run({ type: "setParam", opId: d.tool, key: "tool", value: t.value });
    else if (d.strategy) run({ type: "setParam", opId: d.strategy, key: "strategy", value: t.value });
    else if (d.opName) run({ type: "renameOperation", opId: d.opName, name: t.value });
    else if (d.regionName) run({ type: "setRegion", regionId: d.regionName, patch: { name: t.value } });
    else if (d.regionField) { const v = num(); if (v != null) run({ type: "setRegion", regionId: d.region, patch: { [d.regionField]: v } }); }
    else if (d.vertex) {
      const v = num();
      if (v == null) return;
      const r = ws.ctx.regions.get(d.region);
      const p = [...r.geometry.definition.points[Number(d.vertex)]];
      p[Number(d.axis)] = v;
      run({ type: "moveVertex", regionId: d.region, index: Number(d.vertex), point: p });
    } else if (d.enabled) run({ type: "setEnabled", opId: d.enabled, enabled: t.checked });
    else if (d.assign) run({ type: t.checked ? "assignFeature" : "unassignFeature", opId: d.assign, featureId: d.feature });
    else if (d.useRegion) run({ type: t.checked ? "associateRegion" : "dissociateRegion", opId: d.op, regionId: d.useRegion });
    else if (d.toggleRegion) ws.toggleRegionVisible(d.toggleRegion);
    else if (d.auto) ws.setAuto({ [d.auto]: t.checked });
  });

  // ---- real engine: generate and download ------------------------------------------------------

  const generate = async () => {
    ui.tab = "verify";
    render();
    const res = await real.generate();
    if (res.status === "accepted") {
      const r = res.response.result;
      ws.notify(r.export?.eligible ? "success" : "warning", `Generated r${res.response.projectRevision}: ${r.status}, ${r.export?.eligible ? "LinuxCNC export ready" : "not eligible for export"}.`);
    } else if (res.status === "failed") ws.notify("error", `Generation failed: ${res.error.message}`);
    else if (res.status === "rejected") ws.notify("warning", "A result arrived for an older revision and was rejected.");
    else ws.notify("info", "Generation was cancelled.");
  };

  // One download: the shared checked-run ZIP (exact setup-N.ngc + report.json of one accepted
  // generation), its bytes passed to a single Blob as returned; refused if the project changed.
  const download = async () => {
    const ex = await real.exportBundle();
    if (!ex.ok) { ws.notify("error", `Not exported: ${ex.message}`); render(); return; }
    const { filename, mimeType, bytes, sha256, stamp, entries } = ex.bundle;
    const a = document.createElement("a");
    a.href = URL.createObjectURL(new Blob([bytes], { type: mimeType }));
    a.download = filename;
    document.body.append(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(a.href), 1000);
    ws.notify("info", `Download started: ${filename} for r${stamp.projectRevision}, ${bytes.length} bytes (${entries.map((e) => `${e.name} ${e.bytes} B`).join(", ")}), sha256 ${sha256.slice(0, 12)}…. Check your browser's downloads to confirm it was saved.`);
  };

  $("project-name").addEventListener("change", (e) => { if (!real) run({ type: "renameProject", name: e.target.value }); });
  $("project-name").addEventListener("keydown", (e) => { if (e.key === "Enter") e.target.blur(); });
  $("undo").addEventListener("click", () => ws.undo());
  $("redo").addEventListener("click", () => ws.redo());
  $("save").addEventListener("click", () => ws.save());
  $("reopen").addEventListener("click", () => {
    if (ws.dirty && !confirm("Discard unsaved changes and reopen the saved project?")) return;
    ws.reopenSaved();
  });
  $("fresh").addEventListener("click", () => {
    if (ws.dirty && !confirm(real ? "Discard unsaved changes and return to the project as detected?" : "Discard unsaved changes and start the sample project again?")) return;
    ws.newDemo();
  });

  document.addEventListener("keydown", (e) => {
    const typing = e.target.closest("input, select, textarea");
    const mod = e.metaKey || e.ctrlKey;
    if (mod && e.key.toLowerCase() === "z") { if (typing) return; e.preventDefault(); if (e.shiftKey) ws.redo(); else ws.undo(); return; }
    if (mod && e.key.toLowerCase() === "y") { if (typing) return; e.preventDefault(); ws.redo(); return; }
    if (mod && e.key.toLowerCase() === "s") { e.preventDefault(); ws.save(); return; }
    if (typing) return;
    if (e.key === "Escape") { if (!ws.cancelMode()) ws.select(null); return; }
    if (e.key === "Enter" && ws.mode.type === "draw") { ws.finishDraw(); return; }
    if (e.key === "Backspace" && ws.mode.type === "draw") { e.preventDefault(); ws.drawUndoPoint(); return; }
    if (e.key === "f" || e.key === "F") { viewport.view("iso"); return; }
    if ((e.key === "r" || e.key === "R") && !real) { ws.startDraw(); return; }
    const views = { 1: "iso", 2: "top", 3: "front", 4: "right" };
    if (views[e.key]) viewport.view(views[e.key]);
  });

  window.addEventListener("beforeunload", (e) => { if (ws.dirty && ws.canUndo) { e.preventDefault(); e.returnValue = ""; } });

  render();
  renderNotices();
  return ws;
}

const escapeHtml = (s) => String(s).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]);
