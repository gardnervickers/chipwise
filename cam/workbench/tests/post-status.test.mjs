// The post panel says one thing about where posting stands (#52).
import assert from 'node:assert/strict';
import test from 'node:test';

import { programNumberProblem, postStatus } from '../contracts/menus.js';

const job = (readiness, extra = {}) => ({rev:4, readiness, ...extra});

test('a post of an unfinished part says it posted and what is missing', () => {
  const status = postStatus(job({state:'incomplete', blockers:[], unfinished:['1 operation switched off']}), {rev:4});
  assert.equal(status.text, 'Posted. The part is not finished: 1 operation switched off.');
  assert.doesNotMatch(status.text, /not ready/i);
});

test('material left is said before and after posting and holds nothing', () => {
  const left = job({state:'ready', blockers:[], unfinished:[], warnings:0, stockLeft:{count:1, faces:['face-3'], text:'1 place with material left'}});
  assert.deepEqual(postStatus(left, null), {tone:'', text:'Ready to post. 1 place with material left.'});
  assert.deepEqual(postStatus(left, {rev:4}), {tone:'', text:'Posted. 1 place with material left.'});
});

test('a finished post just says posted', () => {
  assert.equal(postStatus(job({state:'ready'}), {rev:4}).text, 'Posted.');
});

test('before posting it says what stands in the way, or nothing', () => {
  assert.equal(postStatus(job({state:'ready'}), null), null);
  assert.equal(postStatus(job({state:'blocked', blockers:[{text:'Tool too short'}]}), null).text, 'Fix before posting: Tool too short');
  assert.match(postStatus(job({state:'incomplete', unfinished:['2 operations switched off']}), null).text, /^Ready to post, but the part won't be finished: 2 operations switched off\.$/);
  assert.equal(postStatus(job({state:'ready'}, {planning:true}), null).text, 'Still planning.');
  assert.match(postStatus(job({state:'checking'}), null).text, /^Still checking/);
});


test('a post made while the plan is still being checked says so, not held', () => {
  const s = postStatus({readiness:{state:'checking'}}, {export:{state:'checking', eligible:false, heldBy:[]}});
  assert.equal(s.tone, '');
  assert.match(s.text, /still being checked/);
});
