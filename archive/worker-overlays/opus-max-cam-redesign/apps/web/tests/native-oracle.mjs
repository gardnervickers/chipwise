// Independent native-NC oracle: the ROOT-REVIEWED retained-replay contract table (packaged by the
// build from tests/fixtures/browser-cam into samples/), pinned to the digest in the reviewed
// receipt (.cache/backend-context/next-live-1adc/identity.json: replayContractSha256). Expected
// values come only from that table; nothing here is derived from the WASM under test.
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { readJson, site } from "./site.mjs";

export const REVIEWED_CONTRACT_TABLE_SHA256 = "b0a3ef1f49d8adbbda923a93befac43deb3c0ab451277e0772035ca9abeebbb0";
const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");
export const fileSha256 = (path) => sha256(readFileSync(join(site, path)));
export const textSha256 = (text) => sha256(Buffer.from(text, "utf8"));

export function loadContracts() {
  const digest = fileSha256("samples/retained-replay-contracts.json");
  if (digest !== REVIEWED_CONTRACT_TABLE_SHA256) throw new Error(`Packaged contract table ${digest} is not the reviewed table ${REVIEWED_CONTRACT_TABLE_SHA256}`);
  return readJson("samples/retained-replay-contracts.json");
}

export const siteIdentity = () => {
  const b = readJson("build-info.json");
  return { kernelSourceSha256: b.kernel_source_sha256, engineBuildId: b.engine_build_id, wasmSha256: b.wasm_sha256, bindingsSha256: b.bindings_sha256 };
};

// Strict: every identity field must match; an unknown identity has NO contract (never a default).
export function contractsFor(table, identity = siteIdentity()) {
  return table.contracts.filter((c) => ["kernelSourceSha256", "engineBuildId", "wasmSha256", "bindingsSha256"].every((k) => typeof c[k] === "string" && c[k] === identity[k]));
}

// An accepted result against one reviewed contract: exact NC bytes, motion count, ordered
// operation kinds/tools/ranges, fixture scene size and the remaining-material scope.
export function assertContract(assert, contract, { result, document, kindOf }) {
  assert.equal(result.programs.length, 1, "one posted program");
  const program = result.programs[0];
  assert.equal(program.motions, contract.motions, `${contract.id}: motions`);
  assert.equal(textSha256(program.nc), contract.ncSha256, `${contract.id}: exact posted NC`);
  assert.equal(program.verification.fixtureBodies, contract.fixtureBodies, `${contract.id}: fixture bodies`);
  assert.equal(program.verification.remainingMaterial, contract.remainingMaterial, `${contract.id}: remaining-material scope`);
  assert.equal(program.operations.length, contract.operations.length, `${contract.id}: operations`);
  program.operations.forEach((range, i) => {
    const want = contract.operations[i];
    const op = document.operations.find((o) => o.id === range.id);
    const used = result.cuttingData.find((c) => c.operationId === range.id)?.toolId;
    assert.deepEqual({ kind: kindOf(op), toolId: used, start: range.start, end: range.end }, want, `${contract.id}: operation ${i + 1}`);
  });
}

// Canonical 296 receipt (UI-CANONICAL-296.json + canonical-auto-em12-296.ngc, copied unchanged from
// .cache/backend-context/next-live-1adc). Its provenance is a prior native capture plus reviewed
// final-Raster source equivalence, not a fresh final-guard native run; the UI-flow assertion is the
// fresh execution. Qualified to the recorded sample project text only.
export const CANONICAL_296_RECEIPT_SHA256 = "eeeff5be0b219b582708d340bf80137e45d69aa03533c6dec32af58525dad5b4";
const fixture = (name) => readFileSync(new URL(`./fixtures/oracle-1adc/${name}`, import.meta.url));
export function loadCanonical296() {
  const receiptBytes = fixture("UI-CANONICAL-296.json");
  if (sha256(receiptBytes) !== CANONICAL_296_RECEIPT_SHA256) throw new Error("UI-CANONICAL-296.json is not the reviewed receipt");
  const receipt = JSON.parse(receiptBytes.toString("utf8"));
  const nc = fixture("canonical-auto-em12-296.ngc");
  if (sha256(nc) !== receipt.ncSha256) throw new Error("canonical-auto-em12-296.ngc does not match the receipt's NC digest");
  return { receipt, nc: nc.toString("utf8") };
}
export const receiptCovers = (receipt, identity = siteIdentity()) =>
  receipt.kernelSourceSha256 === identity.kernelSourceSha256 && receipt.wasmSha256 === identity.wasmSha256 && receipt.engineBuildId === identity.engineBuildId;

// The workload qualification: the recorded fixture file and its sample project text, exactly.
export function assertCanonicalWorkload(assert, receipt, { recordingBytes, projectText }) {
  assert.equal(sha256(recordingBytes), receipt.inputRecordingSha256, "receipt-qualified recording");
  assert.equal(textSha256(projectText), receipt.inputRecordedSampleProjectExactTextSha256, "receipt-qualified sample project text");
  assert.equal(fileSha256("plate.step"), receipt.sourceStepSha256, "STEP bytes");
}

export function assertCanonical296(assert, { receipt, nc }, { result, document, kindOf }) {
  assert.equal(result.programs.length, 1, "one posted program");
  const program = result.programs[0];
  assert.equal(program.nc, nc, "the posted NC is byte-for-byte the reviewed canonical NC");
  assert.equal(textSha256(program.nc), receipt.ncSha256);
  assert.equal(program.motions, receipt.motions);
  assert.deepEqual(program.operations.map((r) => r.end), receipt.operationEndpoints, "operation endpoints");
  assert.deepEqual(program.operations.map((r) => result.cuttingData.find((c) => c.operationId === r.id)?.toolId), receipt.tools, "tools the engine used");
  assert.deepEqual(program.operations.map((r) => kindOf(document.operations.find((o) => o.id === r.id))), ["facing", "roughing", "holes", "holes", "holes"]);
  assert.equal(program.verification.fixtureBodies, receipt.fixtureBodies);
  assert.equal(program.verification.clearMotions, receipt.clearMotions);
  assert.equal(program.verification.uncertainMotions, receipt.uncertainMotions);
}

// The table's single workload: same STEP bytes, sample scene and tool library file as this site.
export function assertWorkloadInputs(table, assert) {
  assert.equal(fileSha256("plate.step"), table.workload.sourceStepSha256, "STEP bytes");
  assert.equal(fileSha256("samples/vise-plate.json"), table.workload.sampleSha256, "sample scene");
  assert.equal(fileSha256("tools.json"), table.workload.libraryFileSha256, "tool library file");
}
