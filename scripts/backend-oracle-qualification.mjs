// Validation only: one independently proved artifact may use the unchanged
// historical workload oracles. Runtime results never choose expectations.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';

export const REVIEWED_QUALIFICATION_SHA256 = 'cc0586ab4bdd6c58a207f5ee5b9e7bd32eea13d6dc908a16ef3bb21cbf7ce35a';
const fields = ['kernelSourceSha256', 'engineBuildId', 'wasmSha256', 'bindingsSha256'];
const hash = bytes => createHash('sha256').update(bytes).digest('hex');
const canonical = value => Array.isArray(value) ? `[${value.map(canonical).join(',')}]`
  : value !== null && typeof value === 'object'
    ? `{${Object.keys(value).sort().map(key => `${JSON.stringify(key)}:${canonical(value[key])}`).join(',')}}`
    : JSON.stringify(value);
const objectHash = value => hash(canonical(value));

function qualification(identity) {
  const bytes = readFileSync(new URL('../tests/fixtures/browser-cam/nightly-plain-oracle-qualification.json', import.meta.url));
  assert.equal(hash(bytes), REVIEWED_QUALIFICATION_SHA256, 'Backend oracle qualification is not the reviewed record');
  const record = JSON.parse(bytes);
  assert.equal(record.schemaVersion, 1);
  return fields.every(key => typeof identity?.[key] === 'string'
    && identity[key] === record.identity[key]) ? record : null;
}

export function qualifiedReplayContracts(table, identity) {
  const record = qualification(identity);
  if (!record) return [];
  const tableBytes = readFileSync(new URL('../tests/fixtures/browser-cam/retained-replay-contracts.json', import.meta.url));
  assert.equal(hash(tableBytes), record.replay.tableSha256, 'Historical replay table changed');
  const contracts = table.contracts.filter(contract => contract.id === record.replay.historicalContractId);
  assert.equal(contracts.length, 1, 'Qualification requires one exact historical replay contract');
  assert.equal(objectHash(contracts[0]), record.replay.contractObjectSha256, 'Historical replay expectation changed');
  assert.equal(objectHash(table.workload), record.replay.workloadObjectSha256, 'Historical replay workload changed');
  return [{ ...structuredClone(contracts[0]), ...record.identity,
    id: record.replay.qualifiedContractId, qualificationSha256: REVIEWED_QUALIFICATION_SHA256 }];
}

export function qualifiedCanonicalReceipt(receipt, identity) {
  const record = qualification(identity);
  return Boolean(record && objectHash(receipt) === record.canonical296.receiptObjectSha256);
}
