import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { qualifiedReplayContracts, qualifiedCanonicalReceipt } from '../scripts/backend-oracle-qualification.mjs';
import { selectReplayContract } from '../scripts/retained-replay-contract.mjs';

const table = JSON.parse(readFileSync(new URL('./fixtures/browser-cam/retained-replay-contracts.json', import.meta.url)));
const record = JSON.parse(readFileSync(new URL('./fixtures/browser-cam/nightly-plain-oracle-qualification.json', import.meta.url)));
const build = identity => ({ kernel_source_sha256: identity.kernelSourceSha256,
  engine_build_id: identity.engineBuildId, wasm_sha256: identity.wasmSha256, bindings_sha256: identity.bindingsSha256 });

test('only the exact qualified four-field peer gains the unchanged historical replay oracle', async () => {
  const original = structuredClone(table);
  const [contract] = qualifiedReplayContracts(table, record.identity);
  const historical = table.contracts.find(value => value.id === record.replay.historicalContractId);
  assert.equal(contract.ncSha256, historical.ncSha256);
  assert.deepEqual(contract.operations, historical.operations);
  assert.deepEqual(contract.finalDisplayStock, historical.finalDisplayStock);
  assert.equal((await selectReplayContract(build(record.identity))).contract.id, record.replay.qualifiedContractId);
  for (const key of Object.keys(record.identity)) {
    for (const replacement of [undefined, '0'.repeat(64)]) {
      const identity = { ...record.identity, [key]: replacement };
      assert.deepEqual(qualifiedReplayContracts(table, identity), []);
      assert.equal(qualifiedCanonicalReceipt({}, identity), false);
      await assert.rejects(selectReplayContract(build(identity)), /No unique reviewed replay contract/);
    }
  }
  assert.deepEqual(table, original, 'Historical fixtures are never relabelled or mutated');
});

test('qualified identity cannot select changed expected output or different workload inputs', () => {
  const altered = structuredClone(table);
  altered.contracts.find(value => value.id === record.replay.historicalContractId).ncSha256 = '0'.repeat(64);
  assert.throws(() => qualifiedReplayContracts(altered, record.identity), /Historical replay expectation changed/);
  const input = structuredClone(table);
  input.workload.sourceStepSha256 = '0'.repeat(64);
  assert.throws(() => qualifiedReplayContracts(input, record.identity), /Historical replay workload changed/);
  assert.equal(qualifiedCanonicalReceipt({}, record.identity), false);
});

test('every original exact historical artifact keeps its original replay contract', async () => {
  for (const contract of table.contracts) {
    assert.equal((await selectReplayContract(build(contract))).contract.id, contract.id);
  }
});
