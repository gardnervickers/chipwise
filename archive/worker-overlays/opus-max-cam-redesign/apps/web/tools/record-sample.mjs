// Records real engine output for the redesign's first screen. No browser is involved:
// the actual compute client (compute/client.js) drives the actual worker runtime
// (compute/runtime.js) and the built specify/step2cam WASM in-process.
//
//   nix develop -c node apps/web/tools/record-sample.mjs <built site> apps/web/fixtures/recorded-plate.json
//
// The recording holds the engine's own detection (analysis + raw plan), and for each scenario
// the saved project JSON and the accepted result. The app reopens that exact JSON, so the
// recorded result's fingerprint can be compared with the reopened document. Everything is
// labelled as recorded; nothing here is presented as a live generation.
import { createHash } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const [siteArg, outArg] = process.argv.slice(2);
if (!siteArg || !outArg) throw new Error("usage: record-sample.mjs <built site> <output json>");
const site = resolve(siteArg);
const load = (path) => import(pathToFileURL(join(site, path)).href);
const read = (path) => JSON.parse(readFileSync(join(site, path), "utf8"));
const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");
const t0 = Date.now();
const log = (text) => console.error(`[${((Date.now() - t0) / 1000).toFixed(1)}s] ${text}`);

const { createWorkerRuntime } = await load("compute/runtime.js");
const { createComputeClient } = await load("compute/client.js");
const { errorRecord, PROTOCOL_VERSION, transferables } = await load("compute/protocol.js");
const { createDetectedProject, resolveDetectedPlan, libraryFromProject } = await load("project/detector-adapter.js");
const P = await load("project/index.js");

const wasm = (dir, js, bin) => load(`${dir}/${js}`).then(async (m) => {
  await m.default({ module_or_path: readFileSync(join(site, dir, bin)) });
  return m;
});
let specify, cam;
const dispatch = createWorkerRuntime({
  loadSpecify: () => specify ??= wasm("specify", "specify_core_wasm.js", "specify_core_wasm_bg.wasm"),
  loadCam: () => cam ??= wasm("step2cam", "step2cam.js", "step2cam_bg.wasm"),
  loadTools: async () => read("tools.json"),
});
// worker.js's message loop, in-process.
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

const buildInfo = read("build-info.json");
if (buildInfo.compute_artifacts !== true) throw new Error("The site has no compute artifacts");
const sample = read("samples/vise-plate.json");
const library = read("tools.json");
library.fixture_clearance_mm = sample.fixture_clearance_mm;
const bytes = readFileSync(join(site, "plate.step"));
const sourceSha = sha256(bytes);
if (sourceSha !== sample.source.sha256) throw new Error("plate.step differs from the sample's sha256");

log("detecting with the real engine");
const detector = createComputeClient({ workerBudget: 1, workerFactory });
const detected = (await detector.compute({ name: sample.source.name, bytes: new Uint8Array(bytes).buffer, library,
  projectRevision: 0, projectFingerprint: sourceSha, sourceHash: sourceSha })).result;
detector.dispose();
const source = { filename: sample.source.name, contentHash: `sha256:${sourceSha}`, selectedPart: String(detected.analysis.binding.part) };

async function generate(store, bindings, label) {
  const client = createComputeClient({ workerBudget: 1, workerFactory });
  try {
    const stamp = store.beginGeneration();
    const plan = resolveDetectedPlan(store.document, bindings, stamp);
    const started = Date.now();
    const response = await client.compute({ stamp, project: store.document, plan, library: libraryFromProject(store.document),
      analysis: detected.analysis, mesh: detected.mesh });
    if (!store.acceptGeneration(response, { status: "success", result: response.result })) throw new Error(`${label}: the store rejected the result`);
    log(`${label}: ${response.result.status}, ${(response.result.programs || []).map((p) => `${p.motions} motions`).join(", ")} in ${((Date.now() - started) / 1000).toFixed(1)}s`);
    return { result: response.result, seconds: (Date.now() - started) / 1000 };
  } finally { client.dispose(); }
}

// Typed arrays become plain arrays so the recording is ordinary JSON.
const plain = (value) => JSON.parse(JSON.stringify(value, (key, v) => (ArrayBuffer.isView(v) ? Array.from(v) : v)));
const kind = (op) => P.effectiveValue(op, "kind")?.value;

const scenarios = [];
{
  const { store, bindings } = createDetectedProject({ source, analysis: detected.analysis, plan: detected.plan, library, sample });
  const run = await generate(store, bindings, "sample");
  scenarios.push({ id: "sample", label: "Plate in a vise", edits: [],
    description: "The canonical sample with the engine's automatic tool choices.",
    project: store.save(), fingerprint: store.fingerprint, seconds: run.seconds, result: plain(run.result) });
}
{
  const { store, bindings } = createDetectedProject({ source, analysis: detected.analysis, plan: detected.plan, library, sample });
  // A deliberate unsafe edit: no parallels. The vise body is raised 9 mm so its top meets the
  // stock bottom (Z-11), where the engine's own log says through-drills exit below the stock.
  store.transact("Seat the stock on the vise body (no parallels)", (draft) => {
    for (const fixture of draft.setups[0].fixtures) if (fixture.role === "body") fixture.frame.origin[2] += 9;
  });
  const run = await generate(store, bindings, "no-parallels");
  scenarios.push({ id: "no-parallels", label: "Stock on the vise floor", edits: ["Raise the vise body 9 mm so the stock sits on it (no parallels)"],
    description: "A deliberately unsafe edit of the sample, recorded to show how the engine reports a fixture problem.",
    project: store.save(), fingerprint: store.fingerprint, seconds: run.seconds, result: plain(run.result) });
}

const recording = {
  format: "chipwise-recorded-sample", version: 1,
  note: "Real engine output recorded headlessly for the UI's first screen. Not generated in the viewer's session.",
  recordedAt: new Date().toISOString(),
  engine: { kernel_source_sha256: buildInfo.kernel_source_sha256, wasm_sha256: buildInfo.wasm_sha256, engine_build_id: buildInfo.engine_build_id ?? null },
  source: { name: sample.source.name, sha256: sourceSha, selectedPart: source.selectedPart },
  detection: plain({ analysis: detected.analysis, plan: detected.plan, mesh: detected.mesh }),
  operations: scenarios.map((s) => ({ id: s.id, kinds: JSON.parse(s.project).operations.map(kind) })),
  scenarios,
};
const text = JSON.stringify(recording);
writeFileSync(outArg, text);
log(`wrote ${outArg}: ${(text.length / 1024).toFixed(0)} KiB`);
for (const s of scenarios) {
  const r = s.result;
  log(`${s.id}: status ${r.status}; export ${r.export?.eligible}; outcomes ${r.operationOutcomes.map((o) => `${o.status}${o.reason ? ` (${String(o.reason).slice(0, 120)})` : ""}`).join(" | ")}`);
}
