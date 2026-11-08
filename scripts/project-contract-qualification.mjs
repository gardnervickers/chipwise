// One reviewed consumer-lock qualification, not a dependency-equivalence policy.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';

const sha = bytes => createHash('sha256').update(bytes).digest('hex');
const identity = Object.freeze({
  schemaVersion: 1,
  oracleFixtureSha256: '6e0fcacef0c5a93a08ed142977e20020e5fbcbb2ebf83298acaa2414c91c70eb',
  oracleCargoLockSha256: 'ca20f25a6818d81630225ca7a43c2c3d68f1a3103c4ce260247a2305bc4c3c92',
  consumerCargoLockSha256: '58297140cdbd876f846bb63ce9b11413b16805420461cb113bc1c2139625bf48',
  projectDependencyClosureSha256: 'e201afb302f6c3bef45d69ed415fc8f540d81d5debc7b6efcb22365e9e30b100',
});

export function assertFrozenProjectFixture(fixtureBytes, current, qualification, canonical) {
  const oracle = JSON.parse(fixtureBytes);
  if (canonical(oracle) === canonical(current)) return null;
  assert(qualification, 'Project fixture inputs/source identities changed without a reviewed qualification');
  for (const [key, expected] of Object.entries(identity)) assert.equal(qualification[key], expected, `Unreviewed project qualification ${key}`);
  assert.equal(sha(fixtureBytes), identity.oracleFixtureSha256, 'Original project oracle fixture bytes changed');
  assert.equal(oracle.sourceSha256['Cargo.lock'], identity.oracleCargoLockSha256);
  assert.equal(current.sourceSha256['Cargo.lock'], identity.consumerCargoLockSha256, 'Unreviewed current consumer lock');
  assert.equal(qualification.projectDependencyClosure.length, 12);
  assert.equal(sha(canonical(qualification.projectDependencyClosure)), identity.projectDependencyClosureSha256,
    'Reviewed project dependency closure receipt changed');
  const qualified = { ...current, sourceSha256: { ...current.sourceSha256, 'Cargo.lock': identity.oracleCargoLockSha256 } };
  assert.equal(canonical(oracle), canonical(qualified), 'Project cases or non-lock source identities changed');
  return { ...identity, oracleSourceSha256: oracle.sourceSha256, qualification: 'reviewed exact consumer lock; original oracle authorship retained' };
}
