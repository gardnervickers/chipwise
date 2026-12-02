import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import test from 'node:test';
import { readyClaim } from '../ready-claim.js';

const fixtures = new URL('./fixtures/proof-consistency/', import.meta.url);
const cases = [
  'bracket',
  'bracket-blocker',
  'empty-program',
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

function claimInput({ job, verification, post }) {
  const rev = 1;
  const { state, unfinished, blockerGroups } = job.readiness;
  const blockers = [...job.readiness.blockers];
  let problem = 0;
  const problemGroups = blockerGroups.map((members, id) => ({
    id,
    kind: 'left',
    locations: members.map((blocker) => {
      const target = { problem: ++problem };
      blockers.push({ ...blocker, target });
      return target;
    }),
  }));
  return {
    job: {
      rev,
      planRevision: job.planFailed ? null : rev,
      readiness: { state, unfinished, blockers },
      verification: {
        current: job.verification.current,
        error: job.verification.error ? 'Verification failed' : '',
      },
    },
    verified: verification.verified,
    verification: {
      rev,
      current: verification.current,
      problemGroups,
      problems: verification.stockReviewChanged ? [{ stockReviewChanged: true, accepted: false }] : [],
    },
    postResult: post && {
      rev,
      export: { state: post.state, blockedReasons: Array(post.blockedReasonCount).fill('Blocked') },
    },
  };
}

test('workbench ready claims agree with the setup sheets and post export decisions', () => {
  const files = readdirSync(fixtures).filter((name) => name.endsWith('.json')).sort();
  assert.deepEqual(files, cases.map((name) => `${name}.json`).sort());

  const observed = [];
  for (const name of cases) {
    const fixture = JSON.parse(readFileSync(new URL(`${name}.json`, fixtures), 'utf8'));
    const { job, verification, post, sheet } = fixture;
    assert.equal(typeof verification.verified, 'boolean', name);
    const fields = ['featuresWithoutCut', 'materialLeft', 'switchedOff', 'viseStopped'];
    assert.deepEqual(Object.keys(job.readiness.coverage).sort(), fields, name);
    for (const field of fields) {
      const count = job.readiness.coverage[field];
      assert.ok(Number.isSafeInteger(count) && count >= 0, `${name} ${field} coverage count`);
    }
    assert.ok(Array.isArray(job.readiness.unfinished), name);
    assert.equal(typeof sheet.unfinished, 'string', name);

    const sheetState = sheetStates.get(sheet.statusLabel);
    assert.ok(sheetState, `${name}: unknown setup sheet status ${sheet.statusLabel}`);
    const claim = readyClaim(claimInput(fixture));
    const gap = (check, sheetValue, otherValue) => {
      observed.push({ case: name, check, sheetValue, otherValue });
    };
    if (claim.state !== sheetState) {
      gap('sheet-state', sheet.statusLabel, claim.state);
    }
    if (claim.state !== job.readiness.state) {
      gap('snapshot-state', job.readiness.state, claim.state);
    }
    if (post && claim.state !== post.state) {
      gap('export-state', post.state, claim.state);
    }
    // Blocked sheets have a separate material-left sentence. The claim's
    // blocked detail is reserved for verification or post errors.
    if ((sheetState !== 'blocked' || claim.state !== 'blocked') && claim.detail !== sheet.unfinished) {
      gap('unfinished-detail', sheet.unfinished, claim.detail);
    }
    if (sheetState === 'blocked' && claim.state === 'blocked' &&
        !job.verification.error && !job.planFailed && claim.detail !== '') {
      gap('blocked-detail', '', claim.detail);
    }
    if (sheetState === 'incomplete' && claim.label !== `Part incomplete · ${sheet.unfinished}`) {
      gap('incomplete-label', sheet.statusLabel, claim.label);
    }
    if (name === 'empty-program') {
      assert.equal(post, null);
      assert.equal(verification.verified, false);
      assert.equal(claim.label, 'Posting blocked · 1 blocker');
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

test('proof claims wait for planning and current verification', () => {
  const fixture = JSON.parse(readFileSync(new URL('bracket.json', fixtures), 'utf8'));
  const input = claimInput(fixture);
  assert.equal(input.job.readiness.state, 'incomplete');
  const workingJobs = [
    { ...input.job, planning: true },
    { ...input.job, verification: { current: false } },
  ];
  for (const job of workingJobs) {
    assert.equal(readyClaim({ ...input, job }).state, 'checking');
  }
});
