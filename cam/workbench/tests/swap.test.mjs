// A pane redrawn while someone types keeps the edit: focus, text, caret,
// and the commit when the field is left. Panes redraw whole on every plan
// event, such as another toolpath's plan finishing.
import assert from 'node:assert/strict';
import test from 'node:test';

import { editKey, swap } from '../format.js';

globalThis.CSS ??= {escape:(s) => s};
globalThis.Event ??= class { constructor(type) { this.type = type; } };

// Just enough DOM for swap: inputs with attributes, focus, selection and
// events, in a container whose innerHTML builds them from a description.
class Input {
  constructor(doc, attrs, value) {
    Object.assign(this, {doc, attrs, tagName:'INPUT', id:attrs.id ?? '', value, defaultValue:value, selectionStart:null, selectionEnd:null, listeners:{}});
  }
  getAttributeNames() { return Object.keys(this.attrs); }
  getAttribute(n) { return this.attrs[n]; }
  focus() { this.doc.activeElement = this; }
  setSelectionRange(a, b) { this.selectionStart = a; this.selectionEnd = b; }
  addEventListener(type, fn, {once} = {}) { (this.listeners[type] ??= []).push({fn, once}); }
  dispatchEvent(e) { const list = this.listeners[e.type] ?? []; this.listeners[e.type] = list.filter((l) => !l.once); for (const l of list) l.fn(e); }
  type(text) { this.value = text; this.selectionStart = this.selectionEnd = text.length; }
  blur() { this.doc.activeElement = null; this.dispatchEvent(new Event('blur')); }
}
function pane(doc) {
  return {
    children:[], scrollTop:0,
    set innerHTML(html) { this.children = JSON.parse(html).map(([attrs, value]) => new Input(doc, attrs, value)); },
    contains(el) { return this.children.includes(el); },
    querySelector(sel) { return this.children.find((el) => (el.id && `#${el.id}` === sel) || editKey(el) === sel) ?? null; },
  };
}
// The op pane as the plan last drew it: a tool angle and another field.
const html = (a) => JSON.stringify([[{'data-angle':'A'}, a], [{'id':'f-op-feed', 'data-field':'feed'}, '500']]);

test("a tool angle being typed keeps its focus, text and caret when another toolpath's plan redraws the pane", () => {
  const doc = {activeElement:null};
  const body = pane(doc);
  swap(body, html('0'), doc);
  const angle = body.querySelector('input[data-angle="A"]');
  assert.equal(editKey(angle), 'input[data-angle="A"]');
  angle.focus();
  angle.type('30');
  swap(body, html('0'), doc);
  const now = doc.activeElement;
  assert.notEqual(now, angle);
  assert.equal(now.getAttribute('data-angle'), 'A');
  assert.equal(now.value, '30');
  assert.deepEqual([now.selectionStart, now.selectionEnd], [2, 2]);
  // Leaving the field still commits what was typed.
  const committed = [];
  now.addEventListener('change', () => committed.push(now.value));
  now.blur();
  assert.deepEqual(committed, ['30']);
});

test('a field with focus but nothing typed takes the redrawn value', () => {
  const doc = {activeElement:null};
  const body = pane(doc);
  swap(body, html('0'), doc);
  body.querySelector('#f-op-feed').focus();
  swap(body, JSON.stringify([[{'data-angle':'A'}, '0'], [{'id':'f-op-feed', 'data-field':'feed'}, '650']]), doc);
  assert.equal(doc.activeElement.value, '650');
  assert.equal(doc.activeElement.id, 'f-op-feed');
});
