import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import test from 'node:test';
import { readyClaim } from '../ready-claim.js';

const fixtures = new URL('./fixtures/proof-consistency/', import.meta.url);
const cases = [
  'bracket',
  'bracket-blocker',
  'manifold',
  'manifold-finishes-off',
  'mold',
  'mold-air',
  'mold-tabs',
  'user-disabled-finish',
];

const sheetStates = new Map([
  ['READY TO RUN', 'ready'],
  ['POSTED — PART INCOMPLETE', 'incomplete'],
  ['NOT READY — DO NOT RUN', 'blocked'],
]);

// Each row identifies one observed gap by case and check and explains why.
const KNOWN_GAPS = [];
const gapKey = ({ case: name, check }) => `${name}/${check}`;

test('workbench ready claims agree with the setup sheets and post export decisions', () => {
  const files = readdirSync(fixtures).filter((name) => name.endsWith('.json')).sort();
  assert.deepEqual(files, cases.map((name) => `${name}.json`).sort());

  const observed = [];
  for (const name of cases) {
    const { state, sheet } = JSON.parse(readFileSync(new URL(`${name}.json`, fixtures), 'utf8'));
    const { eligible } = state.postResult.export;
    assert.equal(typeof eligible, 'boolean', name);
    assert.equal(state.postResult.rev, state.job.rev, name);
    assert.equal(state.verification.rev, state.job.rev, name);
    assert.equal(typeof state.verified, 'boolean', name);
    assert.equal(typeof sheet.unfinished, 'string', name);

    const sheetState = sheetStates.get(sheet.statusLabel);
    assert.ok(sheetState, `${name}: unknown setup sheet status ${sheet.statusLabel}`);
    const claim = readyClaim(state);
    const gap = (check, sheetValue, otherValue) => {
      observed.push({ case: name, check, sheetValue, otherValue });
    };
    if (claim.state !== sheetState) {
      gap('sheet-state', sheet.statusLabel, claim.state);
    }
    if ((sheetState === 'incomplete' || claim.state === 'incomplete') &&
        claim.detail !== sheet.unfinished) {
      gap('unfinished-detail', sheet.unfinished, claim.detail);
    }
    if (!eligible && claim.state !== 'blocked') {
      gap('export-blocked', sheet.statusLabel, { eligible, claimState: claim.state });
    }
  }

  const expectedKeys = new Set(KNOWN_GAPS.map(gapKey));
  assert.equal(expectedKeys.size, KNOWN_GAPS.length, 'Duplicate KNOWN_GAPS row');
  const observedKeys = new Set(observed.map(gapKey));
  const added = observed.filter((gap) => !expectedKeys.has(gapKey(gap)));
  const removed = KNOWN_GAPS.filter((gap) => !observedKeys.has(gapKey(gap)));
  assert.deepEqual(
    [...added.map((gap) => `New gap: ${JSON.stringify(gap)}`),
      ...removed.map((gap) => `Gap disappeared: delete ${gapKey(gap)} from KNOWN_GAPS`)],
    [],
  );
});
