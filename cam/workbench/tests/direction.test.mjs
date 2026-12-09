// The tool direction row in the Tool step: setup Z, a linked pick on the
// part with a flip, or the machine's own rotary angles.
import assert from 'node:assert/strict';
import test from 'node:test';

import { directionRow } from '../ui/inspector.js';

const pressed = (html) => [...html.matchAll(/data-value="(\w+)" aria-pressed="true"/g)].map((m) => m[1]);

test('setup Z is the default and shows the plan\'s rotary position', () => {
  const html = directionRow({orientation:null, readouts:{rotaryIndex:{A:0}}}, ['A'], false);
  assert.deepEqual(pressed(html), ['setup']);
  assert.match(html, /A 0°/);
  assert.doesNotMatch(html, /data-angle|direction-flip/);
});

test('a pick on the part names what it follows and can flip', () => {
  const html = directionRow({orientation:{kind:'tool_axis', axis:[0, -1, 0], from:{face:14}}, readouts:{rotaryIndex:{A:-90}}}, ['A'], false);
  assert.deepEqual(pressed(html), ['part']);
  assert.match(html, />Face 14</);
  assert.match(html, /data-action="direction-flip"/);
  assert.match(html, /A −?-?90°/);
});

test('picking shows From part pressed with nothing picked yet', () => {
  const html = directionRow({orientation:null}, ['A'], true);
  assert.deepEqual(pressed(html), ['part']);
  assert.match(html, /None picked/);
});

test('angles take one box per rotary axis the machine has', () => {
  const html = directionRow({orientation:{kind:'rotary', a:30}}, ['A', 'C'], false);
  assert.deepEqual(pressed(html), ['angles']);
  assert.match(html, /data-angle="A" value="30"/);
  assert.match(html, /data-angle="C" value="0"/);
  assert.doesNotMatch(html, /data-angle="B"/);
});

test('Angles opens at once, from where the part turns now', () => {
  const op = {orientation:{kind:'tool_axis', axis:[0, 1, 0]}, readouts:{rotaryIndex:{A:90}}};
  const html = directionRow(op, ['A'], false, null, true);
  assert.deepEqual(pressed(html), ['angles']);
  assert.match(html, /data-angle="A" value="90"/);
  const fresh = directionRow({orientation:null}, ['A'], false, null, true);
  assert.deepEqual(pressed(fresh), ['angles']);
  assert.match(fresh, /data-angle="A" value="0"/);
});

test('a direction with no pick behind it reads as its rotary angle', () => {
  const op = {orientation:{kind:'tool_axis', axis:[0, 1, 0]}};
  const html = directionRow(op, ['A'], false, {A:90});
  assert.match(html, />A 90°</);
  assert.doesNotMatch(html, /Along/);
  // Until the angle is known, the axis itself.
  assert.match(directionRow(op, ['A'], false), />Along 0, 1, 0</);
});
