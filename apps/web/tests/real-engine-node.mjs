// Runs the visible real-engine flow headlessly against the ACTUAL engine: the real compute
// client (compute/client.js) with the real worker runtime (compute/runtime.js) and the built
// specify/step2cam WASM, executed in-process instead of in a browser Worker. It drives the same
// Workspace + RealSession the page uses. Browser behaviour (Worker, rendering, download) is not
// exercised here.
//   node apps/web/tests/real-engine-node.mjs <site assembled with an engine build>
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const site = process.argv[2];
if (!site) throw new Error("usage: real-engine-node.mjs <site dir with compute/, project/, step2cam/, specify/>");
const load = (path) => import(pathToFileURL(join(site, path)).href);
const { createWorkerRuntime } = await load("compute/runtime.js");
const { createComputeClient } = await load("compute/client.js");
const { errorRecord, PROTOCOL_VERSION, transferables } = await load("compute/protocol.js");
const { openRealSession } = await load("src/real/session.js");
const { Workspace } = await load("src/core/workspace.js");
const { buildPlatePart } = await load("src/core/sample-part.js");
const P = await load("project/index.js");

const wasm = (dir, js, bin) => load(`${dir}/${js}`).then(async (m) => { await m.default({ module_or_path: readFileSync(join(site, dir, bin)) }); return m; });
let specify, cam;
const dispatch = createWorkerRuntime({
  loadSpecify: () => specify ??= wasm("specify", "specify_core_wasm.js", "specify_core_wasm_bg.wasm"),
  loadCam: () => cam ??= wasm("step2cam", "step2cam.js", "step2cam_bg.wasm"),
  loadTools: async () => JSON.parse(readFileSync(join(site, "tools.json"), "utf8")),
});
// worker.js's message handling, in-process.
const workerFactory = () => {
  const target = new EventTarget();
  let dead = false;
  const post = (data) => { if (!dead) setImmediate(() => !dead && target.dispatchEvent(Object.assign(new Event("message"), { data }))); };
  return Object.assign(target, {
    terminate() { dead = true; },
    postMessage(data) {
      if (data?.protocolVersion !== PROTOCOL_VERSION || data.type !== "task") return;
      const { payload, action, ...envelope } = data;
      setImmediate(async () => {
        try {
          let execution;
          const result = await dispatch(action, structuredClone(payload), (t) => { if (t.phase !== "wasm-start") execution = t; });
          transferables(result);
          post({ ...envelope, type: "result", payload: result, execution });
        } catch (error) { post({ ...envelope, type: "error", error: errorRecord(error) }); }
      });
    },
  });
};
const fetchImpl = async (url) => {
  try { return new Response(readFileSync(join(site, new URL(url).pathname))); } catch { return new Response("missing", { status: 404 }); }
};
const read = (p) => JSON.parse(readFileSync(join(site, p), "utf8"));
const sha = (text) => createHash("sha256").update(text, "utf8").digest("hex");
const t0 = Date.now();
const stamp = (label) => console.error(`[${((Date.now() - t0) / 1000).toFixed(1)}s] ${label}`);
class MemoryStorage { constructor() { this.m = new Map(); } getItem(k) { return this.m.get(k) ?? null; } setItem(k, v) { this.m.set(k, String(v)); } }

const session = await openRealSession({ base: new URL("http://site.test/"), fetchImpl, workerBudget: 1, onProgress: stamp,
  createClient: (o) => createComputeClient({ ...o, workerFactory }) });
const store = session.store;
// As main.js: the drawn part is the engine's own detection of the served bytes.
const part = buildPlatePart(session.sample, session.detected.analysis, session.detected.mesh);
const frozen = read("plate.mesh.json");
assert.deepEqual(part.bbox, frozen.bbox, "the engine's mesh has the frozen mesh's model-coordinate box");
const ws = new Workspace({ part, real: session, storage: new MemoryStorage() });
const kind = (op) => P.effectiveValue(op, "kind")?.value;
const facing = store.document.operations.find((op) => kind(op) === "facing");
const ids = store.document.operations.map((op) => op.id);
stamp(`detected: ${store.document.operations.map(kind).join(", ")}; fixtures match sample: ${session.fixturesMatchSample}`);
assert.ok(session.fixturesMatchSample);

assert.equal(ws.do({ type: "setTool", opId: facing.id, toolId: session.targetToolId }).changed, true);
assert.deepEqual(P.effectiveValue(store.document.operations.find((o) => o.id === facing.id), "toolId"), { value: "em6", origin: "user" });
const generate = async (label) => {
  const res = await session.generate();
  stamp(`${label}: ${res.status}${res.error ? ` ${res.error.message}` : ""}`);
  return res;
};
const first = await generate("generate after em6 correction");
assert.equal(first.status, "accepted");
const r = first.response.result;
const ex1 = session.exportState();
assert.ok(ex1.ok, ex1.message);
const nc = ex1.programs[0].nc;
assert.equal(nc, r.programs[0].nc);
const toolsUsed = Object.fromEntries(store.document.operations.map((op) => [`${kind(op)} ${op.id}`, session.cuttingDataOf(op.id)?.toolId ?? null]));
assert.equal(toolsUsed[`facing ${facing.id}`], "em6", "the engine used the user's facing tool");
assert.equal(toolsUsed[`roughing ${store.document.operations.find((op) => kind(op) === "roughing").id}`], "em12", "roughing stays em12");

// The panels render the actual result: explicit scopes, the exact NC, no umbrella badge.
const R = await load("src/ui/real-panels.js");

// Scene identity: the setup frame is the sample's (origin_model [-52,-32,6], identity rotation),
// applied once; mesh, stock, the 3 vise solids and the generated program agree in it.
const setupFrame = store.document.setups[0].frame;
assert.deepEqual(setupFrame, { origin: [-52, -32, 6], xAxis: [1, 0, 0], yAxis: [0, 1, 0], zAxis: [0, 0, 1] });
assert.equal(store.document.setups[0].fixtures.length, 3);
if (process.env.CHIPWISE_NC_OUT) writeFileSync(process.env.CHIPWISE_NC_OUT, nc);
const scene = R.sceneOf(ws);
for (const c of scene.checks) stamp(`scene ${c.ok ? "ok " : "BAD"} ${c.id}: ${c.text}`);
assert.ok(scene.ok, "scene binding");
assert.ok(scene.checks.some((c) => c.id.startsWith("path-frame|") && c.ok), "the posted paths' captured frame is the drawn setup frame");
assert.ok(!scene.checks.some((c) => /approach|plunge/i.test(c.text)), "no approximate NC heuristic in the identity checks");
assert.deepEqual(scene.part.min.map((v) => Math.round(v * 1e6) / 1e6), [2, 2, -11]);
assert.deepEqual(scene.part.max.map((v) => Math.round(v * 1e6) / 1e6), [102, 62, -1]);

// Posted paths: decoded once from this accepted result by the shared decoder, model mm.
const paths = session.currentPaths;
assert.ok(paths?.geometry, paths?.error?.message);
const g = paths.geometry;
stamp(`paths: ${g.moveCodes.length} segments, ${g.motions.length} posted motions, ${g.omissions.length} omissions, attribution ${g.programs.map((p) => p.operationAttribution)}, frame ${JSON.stringify(g.frames[0].originModel)}`);
assert.equal(g.moveCodes.length, 5044);
assert.equal(g.motions.length, 5001);
assert.equal(g.omissions.length, 5);
assert.equal(g.diagnosticOnly, false);
assert.deepEqual(g.frames.map((f) => f.originModel), [[-52, -32, 6]]);
for (const op of store.document.operations) assert.ok(session.pathOf(op.id).highlightable, `operation ${kind(op)} has a highlightable posted range`);
const frozenPaths = "/private/tmp/chipwise-accepted-toolpath-geometry.json";
if (existsSync(frozenPaths)) {
  const fixture = JSON.parse(readFileSync(frozenPaths, "utf8"));
  if (fixture.provenance.ncSha256 === sha(nc)) {
    const fp = fixture.geometry.positions, pos = Array.isArray(fp) ? fp : Object.values(fp);
    assert.equal(pos.length, g.positions.length);
    assert.ok(pos.every((v, i) => Math.fround(v) === g.positions[i]), "the same NC decodes to the paired fixture's positions exactly");
    stamp("paths: identical to the paired actual fixture (same NC sha)");
  }
}

// Export: the shared NC + report pair, exactly the accepted program; no synthesized identity.
const art = await session.exportArtifacts();
assert.ok(art.ok, art.message);
assert.equal(art.programs[0].nc, nc);
assert.equal(art.report.programs[0].ncSha256, sha(nc));
stamp(`export report: provenance ${art.report.artifactProvenance.status}`);
// The one download: the shared checked-run ZIP, its exact stored NC and same-stamp report.
const run = await session.exportBundle();
assert.ok(run.ok, run.message);
assert.deepEqual(run.bundle.entries.map((e) => [e.name, e.name.endsWith(".ngc") ? e.bytes : "report"]), [["setup-1.ngc", 181597], ["report.json", "report"]]);
assert.ok(Buffer.from(run.bundle.bytes).includes(Buffer.from(nc, "utf8")));
assert.deepEqual(run.bundle.stamp, store.generated.stamp);
stamp(`checked run: ${run.bundle.filename} ${run.bundle.bytes.length} bytes sha256 ${run.bundle.sha256}`);
ws.select({ kind: "operation", id: store.document.operations.find((op) => kind(op) === "roughing").id });
const html = [R.renderRealTopbar(ws).chips, R.renderRealTree(ws), R.renderRealInspector(ws), R.renderRealDrawer(ws, "verify"), R.renderRealDrawer(ws, "program"), R.renderRealLegend(ws)].join("\n");
assert.ok(!/undefined|NaN|\[object Object\]/.test(html), html.match(/.{80}(undefined|NaN|\[object Object\]).{40}/)?.[0]);
assert.ok(!/>\s*Verified\s*</i.test(html));
for (const text of ["181597 bytes", "7391 lines", "cut this with <b>em12</b>", "not_configured", "not_checked", "unavailable_python_decoder", "Vise check: no contact · 3 solids", "export: false",
  "Download checked run (.zip)", "From the posted LinuxCNC NC of the current accepted result", "5044 (", "Highlighted in the view"]) assert.ok(html.includes(text), text);
assert.ok(!/nearest cutter approach/i.test(html), "no approximate clearance claim");
ws.select(null);

ws.save();
assert.ok(ws.reopenSaved());
assert.equal(session.currentPaths, null, "reopen retires the posted paths");
assert.equal((await session.exportBundle()).ok, false, "and the download");
assert.equal(session.exportState().code, "EXPORT_STALE");
assert.deepEqual(store.document.operations.map((op) => op.id), ids);
assert.deepEqual(store.document.setups.flatMap((s) => s.fixtures), read("samples/vise-plate.json").setup.fixtures);
assert.equal((await generate("regenerate after save/reopen")).status, "accepted");
assert.equal(session.exportState().programs[0].nc, nc, "same exact NC after reopen");

ws.do({ type: "setTool", opId: facing.id, toolId: "em8" });
assert.equal(session.exportState().code, "EXPORT_STALE");
ws.undo();
assert.equal(session.exportState().code, "EXPORT_STALE");
const pending = session.generate();
await new Promise((res) => setTimeout(res, 50));
ws.do({ type: "setTool", opId: facing.id, toolId: "em8" });
assert.equal((await pending).status, "cancelled", "an edit cancels the running request");
ws.undo();
assert.equal((await generate("regenerate after edit/undo/cancel")).status, "accepted");
assert.equal(session.exportState().programs[0].nc, nc, "same exact NC after edit, undo and a cancelled request");

console.log(JSON.stringify({
  engine: "real step2cam/specify WASM via compute/client.js + compute/runtime.js (in-process worker, Node)",
  buildInfo: read("build-info.json").wasm_sha256, projectId: store.document.id, revision: store.revision,
  facing: { id: facing.id, toolId: P.effectiveValue(store.document.operations.find((o) => o.id === facing.id), "toolId") },
  toolsUsedPerResultCuttingData: toolsUsed,
  result: { status: r.status, post_error: r.post_error, export: r.export, operationOutcomes: r.operationOutcomes },
  program: { setup: ex1.programs[0].setup, bytes: ex1.programs[0].bytes, lines: nc.split("\n").length - 1, sha256: sha(nc) },
  checks: r.programs[0].checks, verification: { ...r.programs[0].verification, uncertainReports: undefined },
  scene: { frame: setupFrame, part: scene.part, stock: scene.stock, checks: scene.checks },
  exportReport: { format: art.report.format, artifactProvenance: art.report.artifactProvenance, programs: art.report.programs.map((p) => ({ setup: p.setup, ncSha256: p.ncSha256, ncUtf8Bytes: p.ncUtf8Bytes })) },
  savedProjectHasNoGenerated: !/"nc"|"programs"/.test(store.save()),
  log: session.log.map((e) => `${e.status} r${e.revision}: ${e.note}`),
  seconds: (Date.now() - t0) / 1000,
}, null, 2));
session.dispose();
