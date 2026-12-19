// A selection box clicked while it is live stays live, as in Fusion, and
// Delete never takes the toolpath away while picking or from its pane.
import assert from 'node:assert/strict';
import test from 'node:test';

globalThis.document ??= {addEventListener() {}, querySelector() { return null; }, visibilityState:'hidden', activeElement:null};
globalThis.location ??= {origin:'http://127.0.0.1/'};
const { S, setViewport } = await import('../src/app/state.ts');
const { opAction } = await import('../src/app/edits.ts');
const { deletesToolpath, onKey } = await import('../src/app/keys.ts');

// A viewport that takes every call and answers nothing.
const quiet = new Proxy(function () {}, {get:(_, key) => key === 'active' ? 'top' : key === 'canvas' ? {style:{}, focus() {}} : quiet, apply:() => undefined});
setViewport(quiet);

const op = {id:'rough', kind:'k', params:{}, targets:{}};
function open() {
  Object.assign(S, {manifest:{kind:() => null, fields:() => [], operationRoute:[], availability:() => ({available:true})},
    doc:{ops:new Map([['rough', op]]), opSetup:new Map([['rough', 'top']])}, selected:'rough', panel:null, adding:null, sel:null,
    chain:null, live:null, valuePick:null, orientPick:null, cutLive:{op:'rough'}, geometryTab:'rough'});
}

test('Fit works straight from a toolpath row without claiming typing or browser Find', (t) => {
  open();
  let fits = 0;
  setViewport({fit() { fits++; }});
  t.after(() => setViewport(quiet));
  const press = (focus, extra = {}) => {
    const target = {closest:sel => sel.split(',').includes(focus) ? {} : null};
    const e = {target, key:'f', preventDefault() { this.defaultPrevented = true; }, ...extra};
    const before = fits;
    onKey(e);
    return fits - before;
  };
  for (const focus of ['button','summary','canvas']) assert.equal(press(focus),1,focus);
  for (const focus of ['input','select','textarea','[role="slider"]']) assert.equal(press(focus),0,focus);
  for (const flag of ['metaKey','ctrlKey','altKey','defaultPrevented','isComposing']) {
    assert.equal(press('canvas',{[flag]:true}),0,flag);
  }
  assert.equal(press('button',{target:{isContentEditable:true}}),0);
  assert.equal(press('button',{key:' ',preventDefault:assert.fail}),0);
});

test('a click on the live Cut box keeps it live', () => {
  open();
  opAction(op, 'live-field', {key:''});
  assert.deepEqual(S.cutLive, {op:'rough'});
});

test('another box takes the clicks; its own stop button ends it', () => {
  open();
  opAction(op, 'live-field', {key:'heights', slot:'top'});
  assert.equal(S.cutLive, null);
  assert.deepEqual(S.live, {op:'rough', key:'heights', slot:'top'});
  opAction(op, 'live-field', {key:'heights', slot:'top'});
  assert.deepEqual(S.live, {op:'rough', key:'heights', slot:'top'});
  opAction(op, 'live-field', {key:'heights', slot:'top', stop:true});
  assert.equal(S.live, null);
});

test('Delete takes the toolpath only from the job browser, and not while picking', () => {
  open();
  const at = (pane) => ({closest:(sel) => sel === pane ? {} : null});
  const body = {closest:() => null};
  assert.equal(deletesToolpath(at('.left')), false, 'picking');
  S.cutLive = null; S.geometryTab = null;
  assert.equal(deletesToolpath(at('.right')), false, 'in its pane');
  // A click on a blank spot of the pane leaves focus on the page itself.
  assert.equal(deletesToolpath(body), false, 'page');
  assert.equal(deletesToolpath(at('.left')), true);
});
