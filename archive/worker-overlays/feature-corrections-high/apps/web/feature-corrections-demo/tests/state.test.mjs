// Draft binding, redraws, staleness, refresh and async races against the real editor.
import test from 'node:test';
import assert from 'node:assert/strict';
import { effectiveValue, setOverride } from '../../../../.cache/feature-corrections-context/project/index.js';
import { clickOn, gate, harness, slot, text } from './helpers.mjs';

const HOLE = { featureId: 'hole-A' };

test('ordinary redraws keep the draft: show() does not re-describe, and the draft keeps the token it was opened with', async () => {
  let describes = 0;
  const { fx, fc, c, intents, component } = harness({ bind: { describe: (target) => { describes += 1; return fx.editor.describe(target); } } });
  fc.show(HOLE);
  c.open('correct-hole'); c.setValue('diameter', '5.5');
  const bound = fc.inspect().draft.token;
  for (let i = 0; i < 50; i++) fc.show(HOLE);
  assert.equal(describes, 1, 'Unchanged target and context: no describe, so no token churn');
  assert.deepEqual(Object.keys(component).sort(), ['dispose', 'mount', 'show', 'unmount'], 'Pull-only host API');
  const after = fc.inspect();
  assert.equal(after.draft.token, bound);
  assert.equal(after.draft.raw.diameter, '5.5');
  assert.equal(after.draft.phase, 'editing');

  // Remounting into a new slot (host innerHTML rebuild) repaints the typed value.
  const first = slot(); const second = slot();
  fc.mount(first); fc.mount(second);
  assert.equal(first.listening('input'), 0, 'Listeners move with the slot');
  assert.equal(second.listening('input'), 1);
  assert.match(second.html, /value="5.5"/);

  const result = await c.submit();
  assert.equal(result.status, 'applied', result.reason);
  assert.equal(intents[0].token, bound);
});

test('a real context change marks the draft stale at once; Refresh retires its values and nothing is replayed', async () => {
  const { fx, fc, c, intents } = harness();
  fc.show(HOLE);
  c.open('correct-hole'); c.setValue('diameter', '6'); c.setValue('bottom', 'flat');
  const oldToken = fc.inspect().draft.token;
  fx.store.transact('Someone else edits', (draft) => setOverride(draft.operations[0], 'toolId', 'em12'));
  fc.show(HOLE);
  const stale = fc.inspect().draft;
  assert.equal(stale.phase, 'stale');
  assert.equal(stale.token, oldToken);
  assert.match(text(fc.html()), /This correction is out of date/);
  assert.match(text(fc.html()), /Nothing was applied/);
  assert.match(fc.html(), /<fieldset class="fc-fields" disabled>/, 'Stale values are visible but locked');
  assert.equal(c.setValue('diameter', '7'), false, 'A stale draft is not editable');
  const blocked = await c.submit();
  assert.equal(blocked.code, 'STALE');
  assert.equal(intents.length, 0, 'A stale draft never reaches apply()');

  assert.equal(c.refresh(), true);
  const state = fc.inspect();
  assert.notEqual(state.draft.token, oldToken, 'Refresh binds a fresh token');
  assert.equal(state.draft.phase, 'editing');
  assert.equal(state.draft.raw.diameter, '4.2', 'The new draft starts from current values, not the retired ones');
  assert.deepEqual(state.retired.items.map((item) => [item.label, item.text]), [['Diameter', '6 mm'], ['Bottom', 'Flat']]);
  assert.match(text(fc.html()), /Not applied · typed before the refresh/);
  assert.equal(intents.length, 0, 'Refresh itself applies nothing');
  const empty = await c.submit();
  assert.equal(empty.code, 'LOCAL', 'The refreshed draft has no changes until you make them');
  assert.equal(intents.length, 0);
});

test('a backend STALE_EDIT (token evicted by a describe-every-frame host) needs an explicit Refresh', async () => {
  const { fx, fc, c, intents } = harness();
  fc.show(HOLE);
  c.open('correct-hole'); c.setValue('diameter', '5');
  for (let i = 0; i < 40; i++) fx.editor.describe({ operationId: 'face-1' });
  const result = await c.submit();
  assert.equal(result.code, 'STALE_EDIT');
  assert.equal(intents.length, 1);
  const draft = fc.inspect().draft;
  assert.equal(draft.phase, 'stale');
  assert.equal(draft.raw.diameter, '5');
  assert.match(text(fc.html()), /The edit selection changed; refresh its descriptor before applying/);
  assert.equal(effectiveValue(fx.store.document.features[0], 'diameter').origin, 'auto', 'Nothing was saved');
  await c.submit();
  assert.equal(intents.length, 1, 'No automatic replay');
  c.refresh();
  c.setValue('diameter', '5');
  const retried = await c.submit();
  assert.equal(retried.status, 'applied', retried.reason);
  assert.equal(intents.length, 2);
  assert.notEqual(intents[1].token, intents[0].token);
});

test('after a backend STALE_EDIT, Discard and a new start use a fresh token, never the evicted one', async () => {
  const { fx, fc, c, intents } = harness();
  fc.show(HOLE);
  c.open('correct-hole'); c.setValue('diameter', '5');
  for (let i = 0; i < 40; i++) fx.editor.describe({ operationId: 'face-1' });
  assert.equal((await c.submit()).code, 'STALE_EDIT');
  assert.equal(c.cancel(), true);
  assert.equal(c.open('correct-hole'), true);
  assert.notEqual(fc.inspect().draft.token, intents[0].token);
  c.setValue('diameter', '5');
  assert.equal((await c.submit()).status, 'applied');
});

test('busy prevents duplicates, cancel cannot withdraw a pending edit, and a late result lands on its own target only', async () => {
  const native = gate();
  const { fx, fc, c, intents, applied } = harness({ validateNative: native.fn });
  fc.show(HOLE);
  c.open('correct-hole'); c.setValue('diameter', '5');
  const pending = c.submit();
  assert.equal(fc.inspect().draft.phase, 'applying');
  assert.match(fc.html(), /Applying…/);
  assert.equal((await c.submit()).code, 'BUSY');
  assert.equal(c.cancel(), false, 'An edit being applied cannot be discarded');
  assert.equal(c.setValue('diameter', '9'), false);

  // Selection moves while the native check runs.
  fc.show({ regionId: 'pocket-1' });
  assert.equal(c.open('assign-operation'), true, 'Another target can be drafted meanwhile');
  c.setValue('floor_z', '-5');
  assert.equal((await c.submit()).code, 'BUSY', 'but not applied while one edit is in flight');
  assert.match(text(fc.html()), /Another correction is still being applied/);
  native.releaseAll();
  const result = await pending;
  assert.equal(result.status, 'applied', result.reason);
  assert.equal(intents.length, 1);

  const here = fc.inspect();
  assert.deepEqual(here.target, { regionId: 'pocket-1' });
  assert.equal(here.receipt, null, 'The region panel shows nothing from the hole edit');
  assert.equal(here.draft.raw.floor_z, '-5', 'and keeps its own draft');
  assert.deepEqual(applied[0].info.target, HOLE);

  fc.show(HOLE);
  const back = fc.inspect();
  assert.equal(back.draft, null);
  assert.equal(back.receipt.actionId, 'correct-hole', 'The hole panel shows its own result');
  assert.ok(back.descriptorToken, 'and is re-described for the new revision');
  assert.deepEqual(effectiveValue(fx.store.document.features[0], 'diameter'), { value: 5, origin: 'user' });
});

test('an undo while the native check runs: the backend refuses, and the draft goes stale instead of retrying', async () => {
  const native = gate();
  const { fx, fc, c, intents } = harness({ validateNative: native.fn });
  fx.store.transact('Prior edit', (draft) => setOverride(draft.operations[1], 'feed_mm_min', 90));
  fc.show(HOLE);
  c.open('correct-hole'); c.setValue('diameter', '5');
  const pending = c.submit();
  fx.store.undo();
  fc.show(HOLE);
  assert.equal(fc.inspect().draft.phase, 'applying', 'A moving context does not interrupt an edit in flight');
  native.releaseAll();
  const result = await pending;
  assert.equal(result.code, 'STALE_EDIT');
  assert.equal(fc.inspect().draft.phase, 'stale');
  assert.equal(intents.length, 1);
  assert.equal(effectiveValue(fx.store.document.features[0], 'diameter').origin, 'auto');
});

test('a non-stale refusal after the context moved during apply is still treated as stale', async () => {
  let release;
  const { fx, fc, c } = harness({ apply: () => new Promise((resolve) => { release = resolve; }) });
  fc.show(HOLE);
  c.open('correct-hole'); c.setValue('diameter', '5');
  const pending = c.submit();
  fx.redetect();
  fc.show(HOLE);
  release({ status: 'unavailable', code: 'EDIT_PENDING', reason: 'Another feature edit is awaiting native evidence.' });
  await pending;
  assert.equal(fc.inspect().draft.phase, 'stale');
});

test('Cancel discards the draft without touching the project; Escape through the slot keeps typed values', () => {
  const { fx, fc, c, intents } = harness();
  const before = fx.store.save();
  fc.show(HOLE);
  c.open('add-hole'); c.setValue('diameter', '3');
  assert.equal(c.cancel(), true);
  assert.equal(fc.inspect().draft, null);
  assert.equal(fx.store.save(), before);
  assert.equal(intents.length, 0);
  const el = slot(); fc.mount(el);
  c.open('add-hole'); c.setValue('diameter', '3');
  el.fire('keydown', { key: 'Escape' });
  assert.equal(fc.inspect().draft.raw.diameter, '3', 'Escape never quietly discards typed values');
  el.fire('click', clickOn({ fcAct: 'cancel' }));
  assert.equal(fc.inspect().draft, null);
  c.open('add-hole');
  el.fire('keydown', { key: 'Escape' });
  assert.equal(fc.inspect().draft, null, 'An untouched form closes on Escape');
  assert.equal(fx.store.save(), before);
});

test('open() never silently drops typed values, and starts from the current descriptor when the context moved', () => {
  const { fx, fc, c } = harness();
  fc.show(HOLE);
  c.open('add-hole'); c.setValue('diameter', '3');
  assert.equal(c.open('correct-hole'), false, 'A draft with input must be cancelled first');
  c.cancel();
  const oldToken = fc.inspect().descriptorToken;
  fx.redetect();
  assert.equal(c.open('correct-hole'), true);
  assert.notEqual(fc.inspect().draft.token, oldToken, 'A pristine start uses a fresh token for the current context');
});

test('tokens are opaque strings: any string works end to end, and non-string tokens are rejected', async () => {
  const map = new Map(); const back = new Map(); let n = 0;
  const odd = ['__proto__', 'constructor', '<b>tok</b>', 'toString', ''];
  const { fx, fc, c, intents } = harness({
    bind: { describe: (target) => {
      const d = fx.editor.describe(target);
      if (!d.token) return d;
      const alias = odd[n++ % (odd.length - 1)] + n;
      map.set(alias, d.token); back.set(d.token, alias);
      return { ...d, token: alias };
    } },
    apply: (intent) => fx.editor.apply({ ...intent, token: map.get(intent.token) }),
  });
  fc.show(HOLE);
  c.open('correct-hole'); c.setValue('diameter', '5');
  const result = await c.submit();
  assert.equal(result.status, 'applied', result.reason);
  assert.equal(typeof intents[0].token, 'string');
  assert.ok(map.has(intents[0].token));
  assert.doesNotMatch(fc.html(), /<b>tok/);
});

test('a malformed or throwing describe is a read-only "couldn\'t read" state, never an unknown-apply warning', () => {
  let mode = 'object-token';
  const { fx, fc, c, intents } = harness({ bind: { describe: (target) => {
    if (mode === 'object-token') return { ...fx.editor.describe(target), token: { id: 'x' } };
    if (mode === 'throw') throw new Error('catalog worker restarted');
    return fx.editor.describe(target);
  } } });
  fc.show(HOLE);
  let page = text(fc.html());
  assert.match(page, /Couldn’t read this selection Nothing was changed\. Check again; if it keeps failing, reopen the project\./);
  assert.match(page, /DESCRIBE_FAILED/);
  assert.doesNotMatch(page, /unknown whether anything changed/);
  assert.equal(c.open('correct-hole'), false);
  mode = 'throw';
  c.refresh();
  assert.match(text(fc.html()), /catalog worker restarted DESCRIBE_FAILED/);
  mode = 'ok';
  assert.equal(c.refresh(), true, 'Check again describes once more');
  assert.ok(fc.inspect().descriptorToken);
  assert.equal(intents.length, 0);
});

test('a throwing host apply is reported as unknown outcome, not as "nothing saved"', async () => {
  const { fc, c } = harness({ apply: () => { throw new Error('socket closed'); } });
  fc.show(HOLE);
  c.open('correct-hole'); c.setValue('diameter', '5');
  const result = await c.submit();
  assert.equal(result.code, 'HOST_ERROR');
  const page = text(fc.html());
  assert.match(page, /The correction request failed/);
  assert.match(page, /unknown whether anything changed/);
  assert.doesNotMatch(page, /Nothing was saved/);
  assert.equal(fc.inspect().draft.phase, 'editing', 'The draft stays for a deliberate retry');
});

test('unchanged values stop locally; a real backend refusal (EDIT_PENDING from another caller) keeps the draft and says nothing was saved', async () => {
  const native = gate();
  const { fx, fc, c, intents } = harness({ validateNative: native.fn });
  fc.show({ operationId: 'face-1' });
  c.open('assign-operation');
  c.setValue('toolId', 'em12');
  assert.equal((await c.submit()).code, 'LOCAL', 'The current tool typed again is not a change');
  c.setValue('toolId', 'em6');

  // Another part of the host is applying through the same editor.
  const elsewhere = fx.editor.apply({ token: fx.editor.describe({}).token, action: 'add-hole',
    values: { center: [5, 5], diameter: 3, top_z: -1, bottom_z: -4, bottom: 'flat' } });
  const refused = await c.submit();
  assert.equal(refused.code, 'EDIT_PENDING');
  assert.equal(intents.length, 1);
  const draft = fc.inspect().draft;
  assert.equal(draft.phase, 'editing');
  assert.equal(draft.raw.toolId, 'em6');
  assert.match(text(fc.html()), /Another correction is still being checked Another feature edit is awaiting native evidence\. Nothing was saved\. Wait for it to finish/);

  native.releaseAll();
  assert.equal((await elsewhere).status, 'applied');
  fc.show({ operationId: 'face-1' });
  assert.equal(fc.inspect().draft.phase, 'stale', 'The other edit moved the context, so this draft needs Refresh');
});

test('an edited draft and an undismissed receipt survive browsing many other targets, and the panel says where the draft is', async () => {
  const selected = [];
  const { fx, fc, c } = harness({ bind: { onSelect: (target) => selected.push(target) } });
  fc.show({});
  c.open('add-pocket-region');
  c.setValue('outer', [[0, 0], [12, 0], [12, 9], [0, 9]]);
  fc.show({ operationId: 'face-1' });
  c.open('assign-operation'); c.setValue('toolId', 'em6'); await c.submit();
  const ghosts = Array.from({ length: 14 }, (_, i) => ({ featureId: `nowhere-${i}` }));
  for (const target of ghosts) fc.show(target);
  const page = text(fc.html());
  assert.match(page, /Unfinished correction on Add missed geometry \(Add manual pocket region\) ?\. It stays open until you apply or cancel it\./);
  assert.match(fc.html(), /data-fc-act="goto-draft" data-index="0"/);
  fc.show({});
  assert.deepEqual(fc.inspect().draft.raw.outer, [['0', '0', ''], ['12', '0', ''], ['12', '9', ''], ['0', '9', '']], 'The typed boundary is intact');
  fc.show({ operationId: 'face-1' });
  assert.equal(fc.inspect().receipt.actionId, 'assign-operation', 'The receipt was kept too');
  assert.ok(fc.inspect().entries <= 8 + 2, 'Only plain cached descriptors were dropped');
  assert.equal(fx.store.revision, 1);
  assert.equal(selected.length, 0);
});

test('Escape closes an open rectangle or paste panel first, keeps a draft with input, and only discards an untouched one', () => {
  const { fc, c, intents } = harness();
  fc.show({});
  c.open('add-pocket-region');
  c.setScratch('rect:outer:', 'x', '5');
  assert.deepEqual(c.escape(), { closed: ['rect:outer:'] }, 'The starter rectangle panel closes first');
  assert.ok(fc.inspect().draft);
  c.setValue('outer', [[0, 0], [10, 0], [10, 10]]);
  c.toggle('draft.paste:outer:');
  assert.deepEqual(c.escape(), { closed: ['paste:outer:'] });
  assert.deepEqual(c.escape(), { kept: true }, 'Typed geometry is never discarded by Escape');
  assert.equal(fc.inspect().draft.raw.outer.length, 3);
  assert.match(text(fc.html()), /What you entered is kept\. Use Cancel to discard it\./);
  assert.equal(c.cancel(), true, 'Cancel is the explicit discard');
  c.open('add-hole');
  assert.deepEqual(c.escape(), { cancelled: true }, 'Nothing typed: Escape closes the form');
  assert.equal(fc.inspect().draft, null);
  assert.equal(intents.length, 0);
});

test('a stale draft also survives Escape; only Refresh or Discard moves it on', () => {
  const { fx, fc, c } = harness();
  fc.show(HOLE);
  c.open('correct-hole'); c.setValue('diameter', '6');
  fx.redetect();
  fc.show(HOLE);
  assert.equal(fc.inspect().draft.phase, 'stale');
  assert.deepEqual(c.escape(), { kept: true });
  assert.equal(fc.inspect().draft.phase, 'stale');
  assert.equal(fc.inspect().draft.raw.diameter, '6');
});

test('after Undo the receipt is kept but historical: no Undo instruction, no "Open the new" link, no current-state claim', async () => {
  const { fx, fc, c } = harness({ bind: { onSelect: () => {} } });
  fc.show(HOLE);
  c.open('correct-hole'); c.setValue('diameter', '5');
  await c.submit();
  let page = text(fc.html());
  assert.match(page, /Hole corrected · saved; project revision 1 when the result arrived/);
  assert.match(page, /Undo reverts the latest project change; if nothing else has changed since this correction, that is this one\./);
  assert.doesNotMatch(page, /Use Undo to revert this correction/, 'Undo is never claimed to target this correction');

  fx.store.undo();
  fc.show(HOLE);
  page = text(fc.html());
  assert.match(page, /Earlier: hole corrected · saved; project revision 1 when the result arrived/);
  assert.match(page, /Result at that time Saved without machining evidence/);
  assert.match(page, /The project has changed since\. Undo now reverts the latest change, which may not be this one\./);
  assert.doesNotMatch(page, /if nothing else has changed since/);
  assert.match(page, /Not export approval/);

  // An add receipt loses its "Open the new …" link once the project moved on.
  fc.show({});
  c.open('add-pocket-region');
  c.setValue('outer', [[0, 0], [10, 0], [10, 10]]); c.setValue('top_z', '0'); c.setValue('floor_z', '-1');
  await c.submit();
  assert.match(fc.html(), /data-fc-act="goto"/);
  fx.store.transact('Elsewhere', (draft) => { draft.operations[0].enabled = false; });
  fc.show({});
  assert.doesNotMatch(fc.html(), /data-fc-act="goto"/);
  assert.equal(c.follow(), null);
  assert.match(text(fc.html()), /Earlier: pocket region added/);
});

test('a store subscriber that commits during the apply: the receipt stays, makes only conditional claims, and nothing retries', async () => {
  const { fx, fc, c, intents } = harness();
  let armed = true;
  fx.store.subscribe((store) => {
    if (!armed || store.revision !== 1) return;
    armed = false;
    store.transact('Subscriber follow-up', (draft) => setOverride(draft.operations[0], 'feed_mm_min', 700));
  });
  fc.show(HOLE);
  c.open('correct-hole'); c.setValue('diameter', '5');
  const result = await c.submit();
  assert.equal(result.status, 'applied');
  assert.equal(fx.store.revision, 2, 'The subscriber committed on top of the correction');
  assert.equal(result.revision, 2, 'The result reports the revision when it returned, not the correction’s own');
  assert.equal(intents.length, 1, 'No retry');
  fc.show(HOLE);
  const page = text(fc.html());
  assert.match(page, /Hole corrected · saved; project revision 2 when the result arrived/, 'The receipt is not hidden');
  assert.match(page, /if nothing else has changed since this correction, that is this one/, 'Undo copy stays conditional');
  assert.doesNotMatch(page, /\bverified\b|\bapproved\b|ready to run/i);
});

test('Escape: a preset Reset shortcut with nothing typed closes; unused rectangle or paste entries count as work', () => {
  const { fx, fc, c } = harness();
  fc.show(HOLE);
  c.open('correct-hole'); c.setValue('diameter', '5');
  return c.submit().then(() => {
    assert.equal(c.open('reset-field', { scope: 'feature', field: 'diameter' }), true);
    assert.deepEqual(c.escape(), { cancelled: true }, 'Nothing typed: no "kept" claim');
    fc.show({});
    c.open('add-contour-region');
    assert.deepEqual(c.escape(), { closed: ['rect:outer:'] });
    c.toggle('draft.paste:outer:');
    c.setScratch('paste:outer:', null, '1, 2');
    assert.deepEqual(c.escape(), { closed: ['paste:outer:'] });
    assert.deepEqual(c.escape(), { kept: true }, 'Pasted text not yet used is still work');
    assert.equal(fx.store.revision, 1);
  });
});
