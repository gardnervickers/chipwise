// Editing a toolpath stops the sim where it is, and the plan the edit
// starts does not set it playing again.
import assert from 'node:assert/strict';
import test from 'node:test';

globalThis.document ??= {addEventListener() {}, querySelector() { return null; }, visibilityState:'hidden'};
globalThis.location ??= {origin:'http://127.0.0.1/'};
const { S, clockSig } = await import('../src/app/state.ts');
const { pauseForEdit } = await import('../src/app/plan.ts');

test('an edit pauses playback and keeps the playhead', () => {
  Object.assign(S, {playing:true, t:42, gen:{playing:true}});
  clockSig.value = {t:42, playing:true, label:'', motion:null};
  pauseForEdit();
  assert.equal(S.playing, false);
  assert.equal(S.gen.playing, false);
  assert.equal(S.t, 42);
  assert.equal(clockSig.value.playing, false);
  assert.equal(clockSig.value.t, 42);
});
