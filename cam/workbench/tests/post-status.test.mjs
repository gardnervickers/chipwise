// The post panel says one thing about where posting stands (#52).
import assert from 'node:assert/strict';
import test from 'node:test';

import { postStatus } from '../ui/menus.js';

const job = (readiness, extra = {}) => ({rev:4, readiness, ...extra});

test('a post of an unfinished part says it posted and what is missing', () => {
  const status = postStatus(job({state:'incomplete', blockers:[], unfinished:['1 feature without its own cut']}), {rev:4});
  assert.equal(status.text, 'Posted. The part is not finished: 1 feature without its own cut.');
  assert.doesNotMatch(status.text, /not ready/i);
});

test('a finished post just says posted', () => {
  assert.equal(postStatus(job({state:'ready'}), {rev:4}).text, 'Posted.');
});

test('a held post says it is held and why', () => {
  const status = postStatus(job({state:'blocked', blockers:[{text:'Tool too short'}]}), {rev:4, export:{eligible:false, reason:'Resolve the collision first.'}});
  assert.equal(status.text, 'Posted, but held. Resolve the collision first.');
});

test('before posting it says what stands in the way, or nothing', () => {
  assert.equal(postStatus(job({state:'ready'}), null), null);
  assert.equal(postStatus(job({state:'blocked', blockers:[{text:'Tool too short'}]}), null).text, 'Fix before posting: Tool too short');
  assert.match(postStatus(job({state:'incomplete', unfinished:['2 operations switched off']}), null).text, /^Ready to post, but the part won't be finished: 2 operations switched off\.$/);
  assert.equal(postStatus(job({state:'ready'}, {planning:true}), null).text, 'Still planning.');
  assert.match(postStatus(job({state:'checking'}), null).text, /^Still checking/);
});
