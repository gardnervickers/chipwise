import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import test from 'node:test';
import { readyClaim } from '../ready-claim.js';

// Representative inputs written by crates/chipwise-cam-server/tests/proof_consistency.rs
// with CHIPWISE_WRITE_PROOF_FIXTURES=1, plus a hand-written checking sample.
// They need not match the current planner: each one carries its own expected
// setup-sheet state and unfinished text.
const fixtures = new URL('./fixtures/proof-consistency/', import.meta.url);
const fixtureNames = readdirSync(fixtures).filter((name) => name.endsWith('.json')).sort();
const loadFixture = (name) => JSON.parse(readFileSync(new URL(name, fixtures), 'utf8'));

const sheetStates = new Map([
  ['READY TO RUN', 'ready'],
  ['POSTED — PART INCOMPLETE', 'incomplete'],
  ['NOT READY — DO NOT RUN', 'blocked'],
]);

// A sample without a setup sheet was captured before planning settled.
const sheetState = ({ sheet }) => (sheet ? sheetStates.get(sheet.statusLabel) : 'checking');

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

test('the samples cover every claim state the workbench shows', () => {
  const states = new Set(fixtureNames.map((name) => sheetState(loadFixture(name))));
  for (const state of ['blocked', 'checking', 'incomplete']) assert.ok(states.has(state), state);
  assert.ok(fixtureNames.includes('empty-program.json'));
});

test('workbench ready claims agree with each sample\'s setup sheet', () => {
  for (const name of fixtureNames) {
    const fixture = loadFixture(name);
    const { job, sheet } = fixture;
    const state = sheetState(fixture);
    assert.ok(state, `${name}: unknown setup sheet status ${sheet?.statusLabel}`);
    const claim = readyClaim(claimInput(fixture));
    assert.equal(claim.state, state, name);
    if (state === 'checking') {
      assert.deepEqual(claim, { state, label: 'Re-checking…', detail: '' }, name);
    } else if (state === 'blocked') {
      // Blocked sheets have a separate material-left sentence. The claim's
      // blocked detail is reserved for verification or plan errors.
      if (!job.verification.error && !job.planFailed) assert.equal(claim.detail, '', name);
    } else {
      assert.equal(claim.detail, sheet.unfinished, name);
    }
    if (state === 'incomplete') {
      assert.equal(claim.label, `Part incomplete · ${sheet.unfinished}`, name);
    }
  }
  const empty = loadFixture('empty-program.json');
  assert.equal(empty.post, null);
  assert.equal(empty.verification.verified, false);
  assert.equal(readyClaim(claimInput(empty)).label, 'Posting blocked · 1 blocker');
});

test('proof claims wait for planning and current verification', () => {
  const name = fixtureNames.find((name) => sheetState(loadFixture(name)) === 'incomplete');
  const input = claimInput(loadFixture(name));
  assert.equal(input.job.readiness.state, 'incomplete');
  const workingJobs = [
    { ...input.job, planning: true },
    { ...input.job, verification: { current: false } },
  ];
  for (const job of workingJobs) {
    assert.equal(readyClaim({ ...input, job }).state, 'checking');
  }
});
