// Test helpers: load modules from a BUILT site (what the preview serves) and, for engine tests,
// an in-process worker running the real WASM (compute/runtime.js), as compute/worker.js does.
import { existsSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const repo = resolve(fileURLToPath(new URL("../../..", import.meta.url)));
export const site = resolve(process.env.CHIPWISE_SITE ?? join(repo, ".cache/browser-builds/redesign-preview"));
if (!existsSync(join(site, "index.html"))) throw new Error(`No built site at ${site}; build it first (see apps/web/REDESIGN.md)`);

export const load = (path) => import(pathToFileURL(join(site, path)).href);
export const readJson = (path) => JSON.parse(readFileSync(join(site, path), "utf8"));

export async function openSession({ scenarioId = null, live = false } = {}) {
  const { Session } = await load("src/session.js");
  const options = { recording: readJson("fixtures/recorded-plate.json"), sample: readJson("samples/vise-plate.json"),
    library: readJson("tools.json"), buildInfo: readJson("build-info.json"), scenarioId };
  options.library.fixture_clearance_mm = options.sample.fixture_clearance_mm;
  if (live) options.createClient = await inProcessClientFactory();
  return new Session(options);
}

let instances = 0; // module-wide: every fake worker in this process gets distinct WASM instances

export async function inProcessClientFactory() {
  const { createWorkerRuntime } = await load("compute/runtime.js");
  const { createComputeClient } = await load("compute/client.js");
  const { errorRecord, PROTOCOL_VERSION, transferables } = await load("compute/protocol.js");
  // Like a browser Worker, each fake worker owns its own WASM instances (a distinct module URL), so
  // its native archive handles die with it instead of filling a shared registry.
  const wasm = (dir, js, bin, tag) => import(`${pathToFileURL(join(site, dir, js)).href}?worker=${tag}`)
    .then(async (m) => { await m.default({ module_or_path: readFileSync(join(site, dir, bin)) }); return m; });
  const runtimeFor = () => {
    const tag = ++instances;
    let specify, cam;
    return createWorkerRuntime({
      loadSpecify: () => specify ??= wasm("specify", "specify_core_wasm.js", "specify_core_wasm_bg.wasm", tag),
      loadCam: () => cam ??= wasm("step2cam", "step2cam.js", "step2cam_bg.wasm", tag),
      loadTools: async () => readJson("tools.json"),
    });
  };
  // compute/worker.js's message loop, in-process (same dispatch arguments and envelopes).
  const workerFactory = () => {
    const dispatch = runtimeFor();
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
            let execution, auxiliary;
            const result = await dispatch(action, structuredClone(payload), (t) => { if (t.phase !== "wasm-start") execution = t; }, {
              attemptId: envelope.taskId,
              onPreview: (metadataJSON, sourcePositions, sourceFlags) => post({ ...envelope, type: "partial",
                payload: { metadataJSON, positions: new Float32Array(sourcePositions), flags: new Uint8Array(sourceFlags) } }),
              onAuxiliary: (value) => { auxiliary = value; },
            });
            transferables(result);
            post({ ...envelope, type: "result", payload: result, execution, auxiliary });
          } catch (error) { post({ ...envelope, type: "error", error: errorRecord(error) }); }
        });
      },
    });
  };
  return (options) => createComputeClient({ ...options, workerFactory });
}

export const BAD_TEXT = /undefined|NaN|\[object Object\]|Infinity/;
export const flat = (fragment) => {
  const sym = Object.getOwnPropertySymbols(fragment ?? {})[0];
  return sym ? fragment[sym] : String(fragment ?? "");
};
