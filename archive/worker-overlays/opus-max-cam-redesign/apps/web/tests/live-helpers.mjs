// Live 267 test helpers: ONE real detection per process (real STEP bytes through the engine), then
// sessions built from it with the canonical createDetectedProject. Each fake worker owns its own
// WASM instances (see site.mjs), so keep the number of sessions per process small.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { inProcessClientFactory, load, readJson, site } from "./site.mjs";

const { openLiveSession, Session } = await load("src/session.js");
const { createDetectedProject } = await load("project/detector-adapter.js");

export const fetchImpl = async (url) => {
  try { return new Response(readFileSync(join(site, new URL(url).pathname))); } catch { return new Response("missing", { status: 404 }); }
};

let detected = null;
export async function liveSession({ library: libraryChanges = null, edit = null } = {}) {
  const createClient = await inProcessClientFactory();
  if (!detected) {
    const first = await openLiveSession({ base: new URL("http://site.test/"), fetchImpl, storage: null, createClient });
    detected = { detection: first.detection, sample: first.sample, library: first.library, buildInfo: first.buildInfo, source: first.document.source };
    if (!libraryChanges && !edit) return first;
    first.dispose();
  }
  const library = { ...structuredClone(detected.library), ...(libraryChanges ?? {}) };
  const { store, bindings } = createDetectedProject({ source: detected.source, analysis: detected.detection.analysis, plan: detected.detection.plan, library, sample: detected.sample });
  if (edit) store.transact("Test setup edit", edit);
  return new Session({ mode: "live", store, bindings, detection: detected.detection, sample: detected.sample, library, buildInfo: detected.buildInfo, storage: null, createClient });
}

export const isSimulationBuild = () => readJson("build-info.json").features?.includes("provisional-streaming");
export { load };
