// Independent shared f64 oracle, never the GPU implementation's arithmetic.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createHash } from 'node:crypto';
import { compareResult } from '../gpu-dexel/oracle/oracle.mjs';

const fixturesBytes = await readFile(new URL('../gpu-dexel/oracle/fixtures.json', import.meta.url));
const fixtures = JSON.parse(fixturesBytes);
const actual = JSON.parse(await readFile(process.argv[2], 'utf8'));
const subset = process.argv.includes('--subset');
const hash = bytes => createHash('sha256').update(bytes).digest('hex');
const checks = actual.results.map(({ id, result, caseMs }) => {
  const fixture = fixtures.cases.find(item => item.id === id);
  assert(fixture, `Unknown fixture ${id}`);
  const { expected, ...proof } = compareResult(fixture.input, result,
    { tolerance: fixture.toleranceMm, allowNumericalRefusal: fixture.allowNumericalRefusal === true });
  return { id, ...proof, caseMs, status: result.status, committedBatches: result.committedBatches };
});
assert(checks.length > 0);
assert.equal(new Set(checks.map(item => item.id)).size, checks.length);
if (!subset) assert.deepEqual(checks.map(item => item.id).sort(), fixtures.cases.map(item => item.id).sort(), 'Full qualification requires every shared fixture exactly once');
console.log(JSON.stringify({ status: subset ? 'pass_explicit_subset' : 'pass_complete_fixture_set', cubecl: actual.cubecl, adapter: actual.adapter, runtime: actual.runtime,
  fixturesSha256: hash(fixturesBytes), rustKernelSha256: hash(await readFile(new URL('src/kernel.rs', import.meta.url))),
  cargoLockSha256: hash(await readFile(new URL('Cargo.lock', import.meta.url))), initializationMs: actual.initializationMs,
  timingScope: actual.timingScope, checkedCases: checks.length, checks }, null, 2));
