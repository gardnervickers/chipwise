// Boots demo.js against the real backend with a tiny document stub. This shows
// the demo host follows the protocol without a browser; visual checks are separate.
import test from 'node:test';
import assert from 'node:assert/strict';
import { flush } from './helpers.mjs';

function element(id) {
  const listeners = {};
  const el = {
    id, html: '', textContent: '', disabled: false, children: {},
    set innerHTML(value) { this.html = String(value); this.children = {}; },
    get innerHTML() { return this.html; },
    addEventListener(type, fn) { (listeners[type] ??= []).push(fn); },
    removeEventListener(type, fn) { listeners[type] = (listeners[type] ?? []).filter((item) => item !== fn); },
    querySelector(selector) {
      if (selector === '[data-fc-slot]' && this.html.includes('data-fc-slot')) return (this.children.slot ??= element(`${id}-slot`));
      return null;
    },
    querySelectorAll() { return []; },
    fire(type, init) { for (const fn of listeners[type] ?? []) fn({ type, preventDefault() {}, ...init }); },
  };
  return el;
}

test('the demo host boots on the frozen backend, mounts the slot and follows selection', async () => {
  const elements = new Map();
  globalThis.document = { getElementById: (id) => { if (!elements.has(id)) elements.set(id, element(id)); return elements.get(id); }, activeElement: null };
  try {
    await import('../demo.js');
    const insp = elements.get('insp');
    const slotEl = insp.querySelector('[data-fc-slot]');
    assert.match(insp.html, /Hole ⌀ 4\.2 at X20 Y20/);
    assert.match(slotEl.html, /class="fc"/);
    assert.match(slotEl.html, /Recognized feature/);
    assert.doesNotMatch(slotEl.html, /holes:31|Location/);
    assert.match(elements.get('status').html, /No native engine in this demo/);
    assert.match(elements.get('side').html, /Missed something\?/);

    elements.get('side').fire('click', { target: { closest: () => ({ dataset: { target: JSON.stringify({ featureId: 'hole-lost' }) } }) } });
    assert.match(insp.querySelector('[data-fc-slot]').html, /The recognized feature can’t be found/);

    elements.get('side').fire('click', { target: { closest: () => ({ dataset: { target: JSON.stringify({ regionId: 'pocket-1' }) } }) } });
    elements.get('delay').fire('change', { target: { value: '0' } });
    const slotNow = insp.querySelector('[data-fc-slot]');
    slotNow.fire('click', { target: { closest: () => ({ dataset: { fcAct: 'open', action: 'assign-operation' }, getAttribute: () => null }) } });
    slotNow.fire('click', { target: { closest: () => ({ dataset: { fcAct: 'choose', key: 'kind', value: 'contour' }, getAttribute: () => null }) } });
    slotNow.fire('submit', {});
    await flush(); await flush();
    assert.match(elements.get('log').html, /assign-operation applied at revision 1; validation unresolved/);
    assert.match(elements.get('rev').textContent, /Revision 1/);
    assert.match(insp.querySelector('[data-fc-slot]').html, /Operation updated/);

    // A new manual hole is named in the sidebar by the same render the store triggers, before onApplied.
    elements.get('side').fire('click', { target: { closest: () => ({ dataset: { target: JSON.stringify({}) } }) } });
    const addSlot = insp.querySelector('[data-fc-slot]');
    const act = (dataset) => addSlot.fire('click', { target: { closest: () => ({ dataset, getAttribute: () => null }) } });
    act({ fcAct: 'open', action: 'add-hole' });
    for (const [fcInput, key, value, index] of [['point', 'center', '7', '0'], ['point', 'center', '9', '1'], ['value', 'diameter', '3'], ['value', 'top_z', '0'], ['value', 'bottom_z', '-4']]) {
      addSlot.fire('input', { target: { dataset: { fcInput, key, index }, value } });
    }
    const sideRenders = [];
    const side = elements.get('side');
    const original = Object.getOwnPropertyDescriptor(side, 'innerHTML');
    Object.defineProperty(side, 'innerHTML', { configurable: true, set(value) { sideRenders.push(String(value)); original.set.call(this, value); }, get() { return original.get.call(this); } });
    addSlot.fire('submit', {});
    await flush(); await flush();
    assert.ok(sideRenders.length >= 1);
    assert.match(sideRenders[0], /Manual hole ⌀ 3 at X7 Y9/, 'The first sidebar render after the edit already has the human name');
    assert.doesNotMatch(sideRenders[0], />feature-[0-9a-f-]{8,}</, 'No raw durable ID as a row title');
  } finally {
    delete globalThis.document;
  }
});
