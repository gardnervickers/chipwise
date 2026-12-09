// The issues panel: blockers are prominent, notes fold, rows name their
// toolpath and setup, and fixes carry the server's command batches.
import assert from 'node:assert/strict';
import test from 'node:test';

import { issuesMenu } from '../ui/menus.js';

const list = [
  {id:'a', severity:'blocks-post', title:'No safe way into the cut', detail:'Give it more room.',
    setup:{id:'top', name:'Top'}, op:{id:'p', name:'Mill outside profile'}, fixes:[{label:'Review cutter', field:'toolId'}]},
  {id:'b', severity:'blocks-post', title:'The flip has nothing to clamp on', detail:'Face 10.', causedBy:'a',
    setup:{id:'bottom', name:'Bottom'}, fixes:[]},
  {id:'c', severity:'warn', title:'2 suggested toolpaths were switched off', setup:{id:'top', name:'Top'},
    items:[{text:'Finish floor: no pass', target:{op:'f'}, fixes:[{label:'Switch on', commands:[{action:'edit', target:'f', body:{enabled:true}}]}]}],
    fixes:[{label:'Switch them all back on', commands:[{action:'edit', target:'f', body:{enabled:true}}]}]},
  {id:'d', severity:'info', title:'No flood coolant on this machine'},
];

test('blockers lead, notes fold, causes link back', () => {
  const html = issuesMenu({issues:list, state:'blocked'});
  assert.match(html, /<h3>2 to fix before posting<\/h3>/);
  assert.ok(html.indexOf('Fix before posting') < html.indexOf('Worth a look'));
  assert.match(html, /<details class="sec "><summary>Notes/);
  assert.match(html, /Caused by <button class="link" data-menu="issue" data-index="0">No safe way into the cut in Mill outside profile/);
  assert.match(html, /Setup · Bottom/);
  assert.match(html, /data-menu="fix" data-index="2" data-fix="0"[^>]*>Switch them all back on/);
  assert.match(html, /data-menu="item-fix" data-index="2" data-item="0">Switch on/);
  assert.doesNotMatch(html, /Post G-code/);
});

test('grouped findings accept one at a time', () => {
  const html = issuesMenu({issues:[{id:'e', severity:'info', title:'Inside corners stay round (5 mm radius)', acceptable:false,
    items:[{text:'Slot corner 1', accept:1}, {text:'Slot corner 2', accept:2}]}], state:'incomplete'});
  assert.match(html, /data-menu="item-accept" data-index="0" data-item="1"/);
});

test('nothing blocking offers posting and says what it goes past', () => {
  const html = issuesMenu({issues:list.slice(2), state:'incomplete'});
  assert.match(html, /<h3>Can post with 1 warning<\/h3>/);
  assert.match(html, /Post G-code/);
  assert.match(issuesMenu({issues:list.slice(3), state:'ready'}), /<h3>Nothing blocks posting<\/h3>/);
});

// ux40 r2 S10: a toolpath left out of the program heads the list.
test('a toolpath left out of the program is the head, not "nothing blocks"', () => {
  const left = {id:'l', severity:'warn', kind:'leftOut', title:'Cut clearance, so it is not in the program', op:{id:'c', name:'Chamfer'}};
  const html = issuesMenu({issues:[left, ...list.slice(2)], state:'incomplete'});
  assert.match(html, /<h3>Can post, but 1 toolpath is not in the program<\/h3>/);
});
