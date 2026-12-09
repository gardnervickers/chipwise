// The post panel says one thing about where posting stands (#52).
import assert from 'node:assert/strict';
import test from 'node:test';

import { postMenu, programNumberProblem, postStatus } from '../ui/menus.js';

const job = (readiness, extra = {}) => ({rev:4, readiness, ...extra});

test('a post of an unfinished part says it posted and what is missing', () => {
  const status = postStatus(job({state:'incomplete', blockers:[], unfinished:['1 feature without its own cut']}), {rev:4});
  assert.equal(status.text, 'Posted. The part is not finished: 1 feature without its own cut.');
  assert.doesNotMatch(status.text, /not ready/i);
});

test('a finished post just says posted', () => {
  assert.equal(postStatus(job({state:'ready'}), {rev:4}).text, 'Posted.');
});

test('a held post names what holds it, with a target to go to', () => {
  const held = {text:'Chamfer: The cutter could not be confirmed clear of the part', target:{op:'op-4'}, op:{id:'op-4', name:'Chamfer'}};
  const other = {text:'Setup 1: The part is lightly held', target:{setup:'s1'}};
  const status = postStatus(job({state:'blocked'}), {rev:4, export:{eligible:false, heldBy:[held, other], blockedReasons:['x']}});
  assert.equal(status.text, 'Posted, but held by Chamfer: The cutter could not be confirmed clear of the part and 1 more');
  assert.equal(status.held, held);
  assert.equal(status.more, 1);
  const html = postMenu({manifest:{library:() => []}, job:{...job({state:'blocked'}), settings:{}, file:{name:'p.step'}}, result:{rev:4, export:{eligible:false, heldBy:[held]}}});
  assert.match(html, /Posted, but held by <button class="link" data-menu="held"[^>]*>Chamfer: The cutter could not be confirmed clear of the part<\/button><\/p>/);
  // Without a named holder it still says why.
  assert.equal(postStatus(job({state:'blocked'}), {rev:4, export:{eligible:false, blockedReasons:['Run verification for the current job revision']}}).text,
    'Posted, but held. Run verification for the current job revision');
});

test('before posting it says what stands in the way, or nothing', () => {
  assert.equal(postStatus(job({state:'ready'}), null), null);
  assert.equal(postStatus(job({state:'blocked', blockers:[{text:'Tool too short'}]}), null).text, 'Fix before posting: Tool too short');
  assert.match(postStatus(job({state:'incomplete', unfinished:['2 operations switched off']}), null).text, /^Ready to post, but the part won't be finished: 2 operations switched off\.$/);
  assert.equal(postStatus(job({state:'ready'}, {planning:true}), null).text, 'Still planning.');
  assert.match(postStatus(job({state:'checking'}), null).text, /^Still checking/);
});

test('warnings never hold the post: it says how many it can post, or posted, past', () => {
  const ready = job({state:'ready', warnings:2});
  assert.equal(postStatus(ready, null).text, 'Can post with 2 warnings.');
  const posted = {rev:4, export:{eligible:true, warnings:[{text:'Chamfer: Cut clearance, so it is not in the program', target:{op:'op-4'}}]}};
  assert.equal(postStatus(ready, posted).text, 'Posted with 1 warning.');
  // The count opens the Issues list.
  const html = postMenu({manifest:{library:() => []}, job:{...ready, settings:{}, file:{name:'p.step'}}, result:posted});
  assert.match(html, /Posted with <button class="link" data-menu="to-issues">1 warning<\/button>\.<\/p>/);
  assert.equal(postStatus(job({state:'ready', warnings:0}), {rev:4, export:{eligible:true, warnings:[]}}).text, 'Posted.');
});

test('a clean setup is posted while another is held, and its held file goes to what holds it', () => {
  const holder = {text:'Drill 2: A machine part would hit the vise', target:{op:'op-7'}, setup:{id:'s1', name:'Setup 1'}};
  const posted = {rev:4, files:[{name:'p-setup2.ngc', url:'/posted/k/p-setup2.ngc', setup:'s2'}],
    export:{eligible:true, heldBy:[holder], held:[{name:'p-setup1.ngc', setup:'s1', heldBy:holder}]}};
  const status = postStatus(job({state:'blocked'}), posted);
  assert.equal(status.text, 'Posted 1 of 2 setups. Held by Drill 2: A machine part would hit the vise');
  assert.equal(status.held, holder);
  const html = postMenu({manifest:{library:() => []}, job:{...job({state:'blocked'}), settings:{}, file:{name:'p.step'}}, result:posted});
  assert.match(html, /<span>p-setup2\.ngc<\/span>\s*<span><a class="link" href="\/posted\/k\/p-setup2\.ngc" download="p-setup2\.ngc">Download<\/a><\/span>/);
  assert.match(html, /<span>p-setup1\.ngc<\/span>\s*<button class="link" data-menu="held" data-held="0"[^>]*>held<\/button>/);
  assert.doesNotMatch(html, /<span class="note">held<\/span>/);
});

test('the post takes a program number, O and up to five digits', () => {
  assert.equal(programNumberProblem('O1002'), '');
  assert.equal(programNumberProblem('2040'), '');
  assert.match(programNumberProblem('O0'), /1 to 99999/);
  assert.match(programNumberProblem('O123456'), /1 to 99999/);
  assert.match(programNumberProblem('abc'), /1 to 99999/);
  const html = postMenu({manifest:{library:() => []}, job:{...job({state:'ready'}), settings:{}, file:{name:'p.step'}}, program:'O2040'});
  assert.match(html, /id="post-program"[\s\S]*value="O2040"/);
  assert.match(postMenu({manifest:{library:() => []}, job:{...job({state:'ready'}), settings:{}, file:{name:'p.step'}}, comment:'Bracket rev B'}),
    /id="post-comment"[^>]*value="Bracket rev B"/);
});
