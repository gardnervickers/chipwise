// Runs the one real live flow headlessly (real 267 WASM, in-process worker) and prints the actual
// archive metadata, timeline ranges and stock/pose snapshots, to bind the UI to real fields.
//   CHIPWISE_SITE=.cache/browser-builds/redesign-live-preview nix develop -c node apps/web/tools/inspect-live.mjs
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { inProcessClientFactory, load, readJson, site } from "../tests/site.mjs";

const { createDetectedProject, resolveDetectedPlan, libraryFromProject } = await load("project/detector-adapter.js");
const { loadOperationTimeline } = await load("compute/operation-timeline.js");
const createClient = await inProcessClientFactory();
const sample = readJson("samples/vise-plate.json");
const library = readJson("tools.json");
library.fixture_clearance_mm = sample.fixture_clearance_mm;
const bytes = readFileSync(join(site, "plate.step"));
const sha = createHash("sha256").update(bytes).digest("hex");
const keys = (o) => (o && typeof o === "object" ? Object.keys(o).join(",") : typeof o);

const detector = createClient({ workerBudget: 1 });
const detected = (await detector.compute({ name: "plate.step", bytes: new Uint8Array(bytes).buffer, library, projectRevision: 0, projectFingerprint: sha, sourceHash: sha })).result;
detector.dispose();
const source = { filename: "plate.step", contentHash: `sha256:${sha}`, selectedPart: String(detected.analysis.binding.part) };
const { store, bindings } = createDetectedProject({ source, analysis: detected.analysis, plan: detected.plan, library, sample });
const events = [];
const client = createClient({ workerBudget: 1, onSimulation: (e) => events.push(e.type) });
const stamp = store.beginGeneration();
const plan = resolveDetectedPlan(store.document, bindings, stamp);
const t0 = Date.now();
const response = await client.compute({ stamp, project: store.document, plan, analysis: detected.analysis, mesh: detected.mesh,
  library: libraryFromProject(store.document), options: { preview: false, simulation: { maxBytes: 32 * 1024 * 1024 } } });
console.log("generate ms", Date.now() - t0, "status", response.result.status, "accepted", store.acceptGeneration(response, { status: "success", result: response.result }));
console.log("simulation keys", keys(response.simulation), "available", response.simulation.available, "reason", response.simulation.reason);
const task = response.simulation.tasks.find((t) => t.available);
console.log("task keys", keys(task));
console.log("metadata keys", keys(task.metadata));
const { binding, ...meta } = task.metadata;
console.log("metadata", JSON.stringify(meta).slice(0, 1500));
console.log("binding keys", keys(binding));
console.log("setupTransform", JSON.stringify(task.setupTransform));
console.log("assemblies", JSON.stringify(task.toolAssemblies.map((a) => ({ id: a.id, keys: Object.keys(a).join(",") }))).slice(0, 900));
for (const assembly of task.toolAssemblies) console.log("assembly", JSON.stringify(assembly).slice(0, 700));
const t1 = Date.now();
const timeline = await loadOperationTimeline(client, task.taskId);
console.log("timeline ms", Date.now() - t1, "frames", timeline.frames.length, "interval", JSON.stringify(timeline.availableInterval), "nominal", timeline.nominalDurationSeconds);
console.log("ranges", JSON.stringify(timeline.operationRanges.map((r) => ({ ...r, operationId: r.operationId.slice(0, 18) }))));
console.log("frame[0]", JSON.stringify(timeline.frames[0]).slice(0, 600));
console.log("frame kinds", [...new Set(timeline.frames.map((f) => f.kind))].join(","));
const page = await client.simulationTimeline(task.taskId, 0, 2);
console.log("page keys", keys(page));
for (const cursor of [{ completed: 0, fraction: 0 }, { completed: 40, fraction: 0 }, { completed: 41, fraction: 0.5 }, { completed: timeline.availableInterval.lastCompleted, fraction: 0 }]) {
  const s = timeline.sample(cursor);
  const t2 = Date.now();
  const snap = await client.seekSimulation(task.taskId, cursor);
  const st = snap.stock;
  const lo = Math.min(...st.lowerHeights), hi = Math.max(...st.heights);
  console.log(`cursor ${JSON.stringify(cursor)} sample op ${s.operationId.slice(0, 14)} incoming ${String(s.incomingOperationId).slice(0, 14)} tool ${s.toolId} tip ${JSON.stringify(s.tipMm)} t ${s.nominalTimeSeconds}`);
  console.log(`   seek ms ${Date.now() - t2} keys ${keys(snap)} dims ${st.dimensions} native ${st.nativeGrid} min ${JSON.stringify(st.min)} max ${JSON.stringify(st.max)} heights ${lo}..${hi} edgesX ${st.cellEdgesX.length} model ${st.model} cav ${JSON.stringify(st.overhangsAndCavities)} pose ${JSON.stringify(snap.pose.tipMm)} srcMotion ${JSON.stringify(snap.pose.sourceMotion)?.slice(0, 200)} prov ${snap.provisional} auth ${snap.authoritativeCompleted}`);
}
console.log("events", events.join(","));
console.log("result keys", keys(response.result), "programs", response.result.programs.map((p) => p.motions));
client.dispose();
