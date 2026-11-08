// Host-correction test helpers for LIFECYCLE tests (races, cancel, staleness, DOM binding):
//   - deferredClients(): a compute client whose replies the test releases, recording every input;
//   - protocolResult(): a PROTOCOL-SHAPED result echoing the request (stamp, plan). It exercises the
//     helper's transaction/binding gate only and is NOT engine evidence. Real native refusals and
//     native_checked come from the actual WASM in corrections-native-*.test.mjs and
//     corrections-archive.test.mjs.
import { load, readJson } from "./site.mjs";

const { Session } = await load("src/session.js");

const abortError = () => Object.assign(new Error("Cancelled"), { name: "AbortError" });

export function deferredClients({ auto = null } = {}) {
  const calls = [];
  const clients = [];
  const factory = (options) => {
    const client = {
      options, computes: [], cancelled: 0, invalidated: 0, released: 0, disposed: false,
      compute(input) {
        if (client.disposed) return Promise.reject(Object.assign(new Error("disposed"), { code: "CLIENT_DISPOSED" }));
        for (const old of client.computes) old.abort();
        return new Promise((resolve, reject) => {
          const call = { input, settled: false, client,
            resolve: (value) => { if (!call.settled) { call.settled = true; resolve(value); } },
            reject: (error) => { if (!call.settled) { call.settled = true; reject(error); } },
            abort: () => call.reject(abortError()) };
          client.computes.push(call);
          calls.push(call);
          if (auto) setImmediate(() => call.resolve({ result: auto(input) }));
        });
      },
      cancel() { client.cancelled++; for (const c of client.computes) c.abort(); },
      invalidate() { client.invalidated++; for (const c of client.computes) c.abort(); },
      releaseSimulation() { client.released++; return false; },
      dispose() { client.disposed = true; for (const c of client.computes) c.abort(); },
      seekSimulation: () => Promise.reject(Object.assign(new Error("No retained simulation"), { code: "SIMULATION_UNAVAILABLE" })),
    };
    clients.push(client);
    return client;
  };
  return { factory, calls, clients };
}

// The helper's own acceptance shape for "every selected operation generated and checked" (or a
// structured refusal), bound to the request's stamp and echoing its resolved plan.
export function protocolResult(input, { refuse = null } = {}) {
  const setup = input.project.setups[0];
  const ops = input.project.operations.filter((op) => op.enabled);
  if (refuse) {
    return { stamp: input.stamp, plan: input.plan, status: "partial", resultFingerprint: "protocol-fixture-refused", programs: [],
      operationOutcomes: ops.map((op) => (op.id === refuse.id ? { id: op.id, status: "refused", reason: refuse.reason, obstruction: refuse.obstruction }
        : { id: op.id, status: "generated", motionRange: { start: 0, end: 1 } })) };
  }
  return { stamp: input.stamp, plan: input.plan, status: "complete", resultFingerprint: "protocol-fixture",
    operationOutcomes: ops.map((op, i) => ({ id: op.id, status: "generated", motionRange: { start: i, end: i + 1 } })),
    programs: [{ setup: setup.id, stamp: input.stamp, nc: "(protocol fixture, not engine output)\n", motions: ops.length,
      operations: ops.map((op, i) => ({ id: op.id, start: i, end: i + 1 })),
      checks: { motion_readback: "passed", restricted_linuxcnc_modal_readback: "passed", lines_checked: 1 },
      verification: { fixtureBodies: setup.fixtures.length, clearMotions: ops.length, uncertainMotions: 0 }, uncertainMaterialReports: 0 }] };
}

export function memoryStorage() {
  const map = new Map();
  return { getItem: (k) => (map.has(k) ? map.get(k) : null), setItem: (k, v) => map.set(k, String(v)), map };
}

// The recorded sample session (recorded detection and bindings) with a chosen client factory.
export function hostSession({ scenarioId = null, createClient = null, buildInfo = undefined, storage = memoryStorage() } = {}) {
  const options = { recording: readJson("fixtures/recorded-plate.json"), sample: readJson("samples/vise-plate.json"),
    library: readJson("tools.json"), buildInfo: buildInfo === undefined ? readJson("build-info.json") : buildInfo, scenarioId, createClient, storage };
  options.library.fixture_clearance_mm = options.sample.fixture_clearance_mm;
  return new Session(options);
}

export const tick = () => new Promise((resolve) => setImmediate(resolve));
export async function until(condition, label = "condition", turns = 200) {
  for (let i = 0; i < turns; i++) { if (condition()) return; await tick(); }
  throw new Error(`Timed out waiting for ${label}`);
}

// An explicit missed through hole in setup mm (the helper's own native case).
export const MISSED_HOLE = { center: [92, 32], diameter: 4.2, top_z: -1, bottom_z: -11, bottom: "through", toolId: "drill4.2" };
export const apply = (session, target, action, values) => session.applyCorrection({ token: session.describeCorrection(target).token, action, values });
