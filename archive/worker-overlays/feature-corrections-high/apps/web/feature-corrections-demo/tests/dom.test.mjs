// Slot binding with a minimal element stub: delegated events reach the
// controller, typing patches instead of repainting, and the host is never
// asked to render from inside its own render.
import test from 'node:test';
import assert from 'node:assert/strict';
import { clickOn, flush, harness, slot, text } from './helpers.mjs';

const input = (dataset, value) => ({ target: { dataset, value } });

test('show() and mount() never call back into the host; mount on the same slot repaints only when state changed', () => {
  const { fx, fc, changes } = harness();
  const el = slot();
  fc.show({ featureId: 'hole-A' }); fc.mount(el);
  fc.show({ featureId: 'hole-A' }); fc.mount(el);
  assert.equal(el.writes, 1, 'Same state, same slot: nothing to paint');
  assert.deepEqual(changes, [], 'Host-driven updates never trigger onChange');
  fx.store.transact('Elsewhere', (draft) => { draft.operations[0].enabled = false; });
  fc.show({ featureId: 'hole-A' }); fc.mount(el);
  assert.equal(el.writes, 2, 'New context: one repaint');
  assert.deepEqual(changes, []);
});

test('delegated clicks open, choose and toggle; typing updates the draft without a full repaint', () => {
  const { fc, changes } = harness();
  const el = slot();
  fc.show({ featureId: 'hole-A' }); fc.mount(el);
  el.fire('click', clickOn({ fcAct: 'open', action: 'add-hole' }));
  assert.equal(fc.inspect().draft.action, 'add-hole');
  const painted = el.writes;
  el.fire('input', input({ fcInput: 'value', key: 'diameter' }, '3.3'));
  el.fire('input', input({ fcInput: 'point', key: 'center', index: '1' }, '12'));
  assert.equal(el.writes, painted, 'Value input patches live regions only, so focus and caret survive');
  assert.deepEqual(changes.slice(-2), ['value', 'value']);
  assert.equal(fc.inspect().draft.raw.diameter, '3.3');
  assert.deepEqual(fc.inspect().draft.raw.center, ['', '12']);
  el.fire('click', clickOn({ fcAct: 'choose', key: 'bottom', value: 'flat' }));
  assert.equal(fc.inspect().draft.raw.bottom, 'flat');
  assert.equal(el.writes, painted + 1, 'A choice that changes visible fields repaints');
  assert.doesNotMatch(el.html, /data-key="exit_clear_mm"/);
  el.fire('change', input({ fcInput: 'select', key: 'toolId' }, 'drill4.2'));
  assert.equal(fc.inspect().draft.raw.toolId, 'drill4.2');
  el.fire('click', { target: { closest: () => ({ dataset: { fcAct: 'cancel' }, disabled: true }) } });
  assert.ok(fc.inspect().draft, 'Disabled controls are ignored');
});

test('ring cells, scratch inputs and vertex buttons work through the slot', () => {
  const { fc } = harness();
  const el = slot();
  fc.show({}); fc.mount(el);
  el.fire('click', clickOn({ fcAct: 'open', action: 'add-pocket-region' }));
  assert.match(el.html, /Start from a rectangle/, 'An empty boundary opens with the rectangle starter');
  for (const [part, value] of [['x', '0'], ['y', '0'], ['w', '20'], ['h', '10']]) el.fire('input', input({ fcInput: 'scratch', name: 'rect:outer:', part }, value));
  el.fire('click', clickOn({ fcAct: 'rect', key: 'outer', ring: '' }));
  assert.equal(fc.inspect().draft.raw.outer.length, 4);
  el.fire('input', input({ fcInput: 'cell', key: 'outer', ring: '', vertex: '1', coord: '0' }, '25'));
  assert.deepEqual(fc.inspect().draft.raw.outer[1], ['25', '0', '']);
  el.fire('click', clickOn({ fcAct: 'vertex-remove', key: 'outer', ring: '', vertex: '3' }));
  assert.equal(fc.inspect().draft.raw.outer.length, 3);
  el.fire('click', clickOn({ fcAct: 'ring-add', key: 'holes' }));
  el.fire('input', input({ fcInput: 'cell', key: 'holes', ring: '0', vertex: '0', coord: '1' }, '4'));
  assert.deepEqual(fc.inspect().draft.raw.holes[0][0], ['', '4', '']);
  el.fire('click', clickOn({ fcAct: 'ring-remove', key: 'holes', ring: '0' }));
  assert.deepEqual(fc.inspect().draft.raw.holes, []);
});

test('form submit applies once through the host; a second submit while pending is refused', async () => {
  let release;
  const { fx, fc, intents } = harness({ apply: (intent) => new Promise((resolve) => { release = () => resolve(fx.editor.apply(intent)); }) });
  const el = slot();
  fc.show({ featureId: 'hole-A' }); fc.mount(el);
  el.fire('click', clickOn({ fcAct: 'open', action: 'correct-hole' }));
  el.fire('input', input({ fcInput: 'value', key: 'diameter' }, '5'));
  el.fire('submit', {});
  el.fire('submit', {});
  assert.equal(intents.length, 1);
  assert.match(el.html, /<fieldset class="fc-fields" disabled>/);
  assert.match(el.html, /disabled title="An edit being applied can’t be withdrawn"/);
  release();
  await flush(); await flush();
  assert.equal(fc.inspect().receipt.actionId, 'correct-hole');
  assert.match(el.html, /Hole corrected/);
});

test('after an add, "Open the new region" hands the created target to the host and carries the receipt there', async () => {
  const selected = [];
  const { fx, fc, c } = harness({ bind: { onSelect: (target) => selected.push(target) } });
  const el = slot();
  fc.show({ featureId: 'hole-A' }); fc.mount(el);
  c.open('add-pocket-region');
  c.setValue('outer', [[0, 0], [10, 0], [10, 10], [0, 10]]); c.setValue('top_z', '0'); c.setValue('floor_z', '-1');
  const result = await c.submit();
  assert.equal(result.featureId, 'hole-A', 'The result echoes the original feature, which is not what was created');
  assert.match(el.html, /Open the new region/);
  el.fire('click', clickOn({ fcAct: 'goto' }));
  assert.deepEqual(selected, [{ regionId: result.regionId, operationId: result.operationId }]);
  fc.show(selected[0]); fc.mount(el);
  assert.equal(fc.inspect().receipt.actionId, 'add-pocket-region');
  assert.match(el.html, /Region you entered/);
  fc.show({ featureId: 'hole-A' });
  assert.equal(fc.inspect().receipt, null);
  assert.ok(fx.store.document.regions.some((region) => region.id === result.regionId));
});

test('a blur that changes nothing in the footer never rewrites it (the Apply click survives mousedown)', () => {
  const { fc } = harness();
  const foot = { writes: 0, getAttribute: () => 'foot', set innerHTML(value) { this.writes += 1; }, get innerHTML() { return ''; } };
  const el = slot();
  el.querySelectorAll = (selector) => (selector === '[data-fc-live]' ? [foot] : []);
  fc.show({ featureId: 'hole-A' }); fc.mount(el);
  el.fire('click', clickOn({ fcAct: 'open', action: 'correct-hole' }));
  el.fire('input', input({ fcInput: 'value', key: 'diameter' }, '5'));
  assert.ok(foot.writes >= 1, 'Typing updates the footer hint');
  // A structural change repaints everything; then the user tabs through a field and clicks Apply.
  el.fire('click', clickOn({ fcAct: 'choose', key: 'bottom', value: 'flat' }));
  const afterPaint = foot.writes;
  el.fire('focusout', { target: { dataset: { fcInput: 'value', key: 'top_z' } } });
  assert.equal(foot.writes, afterPaint, 'Touching a field leaves the footer and its Apply button in place');
});

/**
 * Focus world for the remount regression found in the browser: the host's
 * innerHTML removes the focused input (no focusout in Chrome), then mounts a
 * new slot. Elements here model exactly the properties the component reads.
 */
function focusWorld() {
  const body = { tagName: 'BODY', isConnected: true };
  const doc = { body, activeElement: body, hasFocus: () => true };
  globalThis.document = doc;
  const makeInput = (key, root) => ({ key, root, isConnected: true, selectionStart: 0, selectionEnd: 0, ranges: [], value: '',
    dataset: { fcInput: 'value', key: key.replace(/^v:/, '') },
    getAttribute: (name) => (name === 'data-fc-focus' ? key : null),
    focus() { doc.activeElement = this; },
    setSelectionRange(start, end) { this.selectionStart = start; this.selectionEnd = end; this.ranges.push([start, end]); } });
  const slotWith = () => {
    const el = slot(); const inputs = new Map();
    el.contains = (node) => node?.root === el;
    el.querySelector = (selector) => {
      const match = /data-fc-focus="([^"]+)"/.exec(selector);
      if (!match || !el.html.includes(`data-fc-focus="${match[1]}"`)) return null;
      if (!inputs.has(match[1])) inputs.set(match[1], makeInput(match[1], el));
      return inputs.get(match[1]);
    };
    return el;
  };
  return { doc, body, slotWith, cleanup: () => { delete globalThis.document; } };
}
const settle = () => new Promise((resolve) => setTimeout(resolve, 5));

async function typedDiameter(world) {
  const { fc } = harness();
  const a = world.slotWith();
  fc.show({ featureId: 'hole-A' }); fc.mount(a);
  a.fire('click', clickOn({ fcAct: 'open', action: 'correct-hole' }));
  const input = a.querySelector('[data-fc-focus="v:diameter"]');
  input.focus(); a.fire('focusin', { target: input });
  input.value = '5'; input.selectionStart = 1; input.selectionEnd = 1;
  a.fire('input', { target: input });
  return { fc, a, input };
}
const replaceSlot = (world, a, input) => { input.isConnected = false; a.isConnected = false; world.doc.activeElement = world.body; };

test('host remount restores the focused input and caret that its own innerHTML removed', async () => {
  const world = focusWorld();
  try {
    const { fc, a, input } = await typedDiameter(world);
    replaceSlot(world, a, input);
    const b = world.slotWith(); fc.mount(b);
    const restored = b.querySelector('[data-fc-focus="v:diameter"]');
    assert.equal(world.doc.activeElement, restored, 'Focus is back in the new Diameter input');
    assert.deepEqual(restored.ranges, [[1, 1]], 'Caret restored');
    assert.match(b.html, /value="5"/);

    // A browser that fires focusout on removal must not count as the user leaving.
    restored.selectionStart = 1; restored.selectionEnd = 1;
    restored.isConnected = false; b.isConnected = false; world.doc.activeElement = world.body;
    b.fire('focusout', { target: restored });
    await settle();
    const c = world.slotWith(); fc.mount(c);
    assert.equal(world.doc.activeElement, c.querySelector('[data-fc-focus="v:diameter"]'));
  } finally { world.cleanup(); }
});

test('host remount never takes focus back after the user moved it, even to nothing', async () => {
  for (const moveTo of ['button', 'blank']) {
    const world = focusWorld();
    try {
      const { fc, a, input } = await typedDiameter(world);
      const elsewhere = { tagName: 'BUTTON', isConnected: true };
      world.doc.activeElement = moveTo === 'button' ? elsewhere : world.body;
      a.fire('focusout', { target: input });
      await settle();
      replaceSlot(world, a, input);
      if (moveTo === 'button') world.doc.activeElement = elsewhere;
      const b = world.slotWith(); fc.mount(b);
      assert.notEqual(world.doc.activeElement, b.querySelector('[data-fc-focus="v:diameter"]'), `focus moved to ${moveTo} stays there`);
      assert.match(b.html, /value="5"/, 'The draft itself is still preserved');
    } finally { world.cleanup(); }
  }
});

test('Escape through the slot keeps typed work; the unfinished-draft note can select its item', () => {
  const selected = [];
  const { fc } = harness({ bind: { onSelect: (target) => selected.push(target) } });
  const el = slot();
  fc.show({ featureId: 'hole-A' }); fc.mount(el);
  el.fire('click', clickOn({ fcAct: 'open', action: 'correct-hole' }));
  el.fire('input', input({ fcInput: 'value', key: 'diameter' }, '5'));
  el.fire('keydown', { key: 'Escape' });
  assert.equal(fc.inspect().draft.raw.diameter, '5');
  fc.show({ featureId: 'hole-B' }); fc.mount(el);
  assert.match(el.html, /Unfinished correction on/);
  el.fire('click', clickOn({ fcAct: 'goto-draft', index: '0' }));
  assert.deepEqual(selected, [{ featureId: 'hole-A' }]);
});

test('browser P2: a Rectangle corner typed before "Use rectangle" survives Escape, Escape, reopen and Escape; only Cancel discards', () => {
  const { fx, fc, intents } = harness();
  const el = slot();
  let stopped = 0;
  const escape = () => el.fire('keydown', { key: 'Escape', stopPropagation() { stopped += 1; } });
  fc.show({}); fc.mount(el);
  el.fire('click', clickOn({ fcAct: 'open', action: 'add-pocket-region' }));
  assert.match(el.html, /Start from a rectangle/);
  el.fire('input', input({ fcInput: 'scratch', name: 'rect:outer:', part: 'x' }, '10'));

  escape();
  assert.ok(fc.inspect().draft, 'First Escape closes the Rectangle panel only');
  assert.doesNotMatch(el.html, /Start from a rectangle/);
  assert.equal(stopped, 1, 'Handled Escape does not reach the host');

  el.fire('click', clickOn({ fcAct: 'toggle', name: 'draft.rect:outer:' }));
  assert.match(el.html, /value="10" data-fc-input="scratch" data-name="rect:outer:" data-part="x"/, 'Reopened panel still holds 10');
  escape();
  escape();
  assert.ok(fc.inspect().draft, 'Second Escape keeps the draft: the corner is typed work');
  assert.equal(stopped, 3);
  assert.match(text(fc.html()), /What you entered is kept\. Use Cancel to discard it\./);
  assert.equal(intents.length, 0, 'Nothing applied');
  assert.equal(fx.store.revision, 0);

  el.fire('click', clickOn({ fcAct: 'cancel' }));
  assert.equal(fc.inspect().draft, null, 'Cancel is the explicit discard');
});

test('restored focus is bound to the exact item and draft: another item’s parked draft with the same field is never focused', async () => {
  const world = focusWorld();
  try {
    const { fc } = harness();
    const a = world.slotWith();
    fc.show({ featureId: 'hole-B' }); fc.mount(a);
    a.fire('click', clickOn({ fcAct: 'open', action: 'add-hole' }));
    a.fire('input', input({ fcInput: 'value', key: 'diameter' }, '3'));
    fc.show({ featureId: 'hole-A' }); fc.mount(a);
    a.fire('click', clickOn({ fcAct: 'open', action: 'correct-hole' }));
    const field = a.querySelector('[data-fc-focus="v:diameter"]');
    field.focus(); a.fire('focusin', { target: field });
    field.value = '5'; field.selectionStart = 1; field.selectionEnd = 1;
    a.fire('input', { target: field });

    // The host switches selection without moving focus, and rebuilds the inspector.
    replaceSlot(world, a, field);
    fc.show({ featureId: 'hole-B' });
    const b = world.slotWith(); fc.mount(b);
    assert.match(b.html, /value="3"/, 'hole-B shows its own parked draft');
    assert.equal(world.doc.activeElement, world.body, 'Its Diameter is not focused');

    world.doc.activeElement = world.body;
    fc.show({ featureId: 'hole-A' });
    const c = world.slotWith(); fc.mount(c);
    assert.equal(world.doc.activeElement, world.body, 'The claim ended at the mismatched remount; it is not revived later');
  } finally { world.cleanup(); }
});

test('unmount detaches listeners; a later mount repaints the preserved draft', () => {
  const { fc } = harness();
  const a = slot();
  fc.show({ featureId: 'hole-A' }); fc.mount(a);
  a.fire('click', clickOn({ fcAct: 'open', action: 'add-hole' }));
  a.fire('input', input({ fcInput: 'value', key: 'top_z' }, '-2'));
  fc.unmount();
  assert.equal(a.listening('click'), 0);
  a.fire('input', input({ fcInput: 'value', key: 'top_z' }, '-9'));
  assert.equal(fc.inspect().draft.raw.top_z, '-2');
  const b = slot(); fc.mount(b);
  assert.match(b.html, /value="-2"/);
});
