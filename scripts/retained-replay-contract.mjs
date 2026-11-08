// Validation-only expectations. Runtime output never chooses its own contract.
import assert from 'node:assert/strict';
import { qualifiedReplayContracts } from './backend-oracle-qualification.mjs';
import { createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';

const fixtureURL = new URL('../tests/fixtures/browser-cam/retained-replay-contracts.json', import.meta.url);
const hash = bytes => createHash('sha256').update(bytes).digest('hex');

export async function selectReplayContract(build) {
  const bytes = await readFile(fixtureURL), fixture = JSON.parse(bytes);
  assert.equal(fixture.schemaVersion, 1);
  const identity = { kernelSourceSha256: build.kernel_source_sha256, engineBuildId: build.engine_build_id,
    wasmSha256: build.wasm_sha256, bindingsSha256: build.bindings_sha256 };
  let candidates = fixture.contracts.filter(item => Object.entries(identity).every(([key, value]) => item[key] === value));
  if (!candidates.length) candidates = qualifiedReplayContracts(fixture, identity);
  assert.equal(candidates.length, 1, 'No unique reviewed replay contract for this exact artifact identity');
  const contract = candidates[0];
  assert.equal(build.wasm_sha256, contract.wasmSha256, 'WASM differs from the reviewed replay contract');
  assert.equal(build.bindings_sha256, contract.bindingsSha256, 'Bindings differ from the reviewed replay contract');
  assert.equal(build.engine_build_id, contract.engineBuildId, 'Build identity differs from the reviewed replay contract');
  assert.equal(contract.operations.at(-1).end, contract.motions);
  let completed = 0;
  for (const operation of contract.operations) {
    assert.equal(operation.start, completed); assert(operation.end > operation.start); completed = operation.end;
  }
  return { contract, workload: fixture.workload, fixtureSha256: hash(bytes),
    async assertUnchanged() { assert.equal(hash(await readFile(fixtureURL)), hash(bytes), 'Replay expectations changed during validation'); } };
}

export function assertReplayInputs(workload, { sampleBytes, stepBytes, libraryBytes, task }) {
  assert.equal(hash(sampleBytes), workload.sampleSha256);
  assert.equal(hash(stepBytes), workload.sourceStepSha256);
  assert.equal(hash(libraryBytes), workload.libraryFileSha256);
  assert.deepEqual({ originModel: task.stockProvenance.originModel, rotation: task.stockProvenance.rotation }, workload.setupTransform);
  assert.deepEqual({ min: task.manifest.stock.min_mm, max: task.manifest.stock.max_mm }, workload.stock);
}

export function assertReplayProgram(contract, program, plan, task) {
  assert.equal(program.motions, contract.motions);
  assert.equal(hash(program.nc), contract.ncSha256, 'Checked NC differs from the independently fixed workload expectation');
  assert.equal(program.verification.fixtureBodies, contract.fixtureBodies);
  assert.equal(program.verification.clearMotions, contract.motions);
  assert.equal(program.verification.uncertainMotions, 0);
  assert.equal(program.verification.remainingMaterial, contract.remainingMaterial);
  assert.equal(program.uncertainMaterialReports, 0);
  assert.equal(program.operations.length, contract.operations.length);
  for (const [index, range] of program.operations.entries()) {
    const expected = contract.operations[index], operation = plan.setups[0].operations.find(item => item.id === range.id);
    assert(operation, 'Every posted operation must belong to the exact input plan');
    assert.equal(operation.kind, expected.kind);
    assert.equal(task.manifest.operations.find(item => item.id === range.id)?.tool, expected.toolId);
    if (operation.toolId !== undefined) assert.equal(operation.toolId, expected.toolId);
    assert.equal(range.start, expected.start); assert.equal(range.end, expected.end);
    assert.equal(range.uncertain, 0); assert.equal(range.uncertain_material, 0);
  }
}

export function assertReplayTimeline(contract, frames, ranges, canonicalJson) {
  assert.equal(frames.length, contract.motions);
  const normalized = [];
  for (const [operationIndex, expected] of contract.operations.entries()) {
    const range = ranges[operationIndex];
    for (let index = expected.start; index < expected.end; index++) {
      const frame = frames[index];
      assert.equal(frame.completedBefore, index); assert.equal(frame.operationId, range.id);
      assert.equal(frame.toolId, expected.toolId); assert.equal(frame.status, 'clear');
      normalized.push({ motionId: frame.motionId, operationIndex, toolId: frame.toolId, kind: frame.kind, curve: frame.curve });
    }
  }
  // This representation covers source geometry and motion roles. Feed and
  // timing are checked separately through exact NC and the pose differential.
  if (contract.normalizedSourceGeometryRolesSha256) {
    assert.equal(hash(canonicalJson(normalized)), contract.normalizedSourceGeometryRolesSha256, 'Native-derived source geometry/roles differ');
  }
}

export function assertReplayFinalStock(contract, snapshot, canonicalJson) {
  if (!contract.finalDisplayStock) return;
  const expected = contract.finalDisplayStock;
  assert.deepEqual(snapshot.nativeGrid, expected.nativeGrid); assert.deepEqual(snapshot.displayGrid, expected.displayGrid);
  assert.equal(snapshot.displayAggregation, 'minimum_lower_and_maximum_upper_over_each_complete_source_block');
  assert.equal(hash(canonicalJson({ lowerMm: snapshot.lowerMm, upperMm: snapshot.upperMm })), expected.heightBoundsSha256,
    'Final displayed stock differs from the independently aggregated native stock cells');
}
