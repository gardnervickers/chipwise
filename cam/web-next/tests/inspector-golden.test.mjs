import assert from 'node:assert/strict';
import { readFileSync, writeFileSync } from 'node:fs';
import test from 'node:test';
import { opPanel, selectionRows, startPanel } from '../operations.js';
import { machines, makeOp, materials, tools } from './fixtures.mjs';

const fixture = (name) => new URL(`./fixtures/${name}.json`, import.meta.url);
const operationKinds = JSON.parse(readFileSync(fixture('operation-kinds'), 'utf8'));

function cases() {
  const result = new Map();
  function add(name, op, panelKey) {
    const state = {
      job: {file: {size: [100, 70, 40]}, settings: {material: materials[0].id,
        machine: {profileId: machines[0].id}, prefs: {}}, setups: [{ops: [op]}]},
      op: op.id, materials, machines, tools, features: [], operationKinds,
    };
    if (panelKey) {
      const row = selectionRows(state, op).find(({key}) => key === panelKey);
      assert.ok(row?.editable, `${name} needs an editable ${panelKey} row`);
      state.panel = startPanel(state, op, row);
    }
    assert.ok(!result.has(name), `Duplicate case ${name}`);
    result.set(name, controls(opPanel(state)));
  }

  for (const {id} of operationKinds) add(id, makeOp(1, id));

  const roughContour = makeOp(1, 'contour', undefined, {
    roughingStepdown: 2, roughingStepover: 0.8, roughingFeed: 1200,
    finishStepdownMode: 'value', finishStepdown: 1,
  });
  roughContour.readouts.contourPasses = {roughing: {stepdownMm: 2, feedMmMin: 1200}};
  add('contour / roughing passes', roughContour);

  const tap = makeOp(1, 'tap', undefined, {tapMode: 'threadMill'});
  delete tap.params.mode; // makeOp supplies the legacy spelling.
  add('tap / thread mill', tap);
  add('flatFinish / one-way parallel cleanup', makeOp(1, 'flatFinish', undefined, {
    pattern: 'parallel', linking: 'oneWay', boundaryCleanup: true,
  }));
  for (const kind of ['adaptive', 'rough3d', 'pocket', 'slot']) {
    add(`${kind} / chip clearance`, makeOp(1, kind, undefined, {chipClearance: true}));
  }
  add('contour / saved tab positions', makeOp(1, 'contour', undefined, {
    holdingTabs: true, tabPlacement: 'positions', tabPositions: [[12.5, -3], [0, 7.25]],
  }));

  const contour = makeOp(1, 'contour', undefined, {floorZ: -8, breakthrough: 0.2});
  add('contour / saved depth', contour);
  add('contour / depth panel', contour, 'depth');
  const parallel = makeOp(1, 'parallel', undefined, {height: {top: 0, bottom: -6}, slopeMax: 45});
  add('parallel / saved limits', parallel);
  add('parallel / limits panel', parallel, 'limits');
  return Object.fromEntries(result);
}

const entities = {'&amp;': '&', '&lt;': '<', '&gt;': '>', '&quot;': '"', '&#39;': "'"};
const decode = (text) => text.replace(/&(?:amp|lt|gt|quot|#39);/g, (entity) => entities[entity]);

// The inspector emits balanced markup with quoted attributes. Keep document order
// and ancestors so moving a field across a section or disclosure changes the golden.
function elementsIn(html) {
  const elements = [];
  const stack = [];
  for (const [token] of html.matchAll(/<[^>]+>|[^<]+/g)) {
    if (token.startsWith('</')) {
      assert.equal(stack.pop()?.tag, token.slice(2, -1));
    } else if (token.startsWith('<')) {
      const [, tag, attributes] = /^<([\w-]+)([^>]*)>$/.exec(token);
      const attrs = Object.fromEntries(Array.from(attributes.matchAll(/([^\s=]+)(?:="([^"]*)")?/g),
        ([, key, value]) => [key, decode(value ?? '')]));
      const element = {tag, attrs, children: [], ancestors: [...stack]};
      elements.push(element);
      stack.at(-1)?.children.push(element);
      if (!['input', 'br', 'hr', 'img'].includes(tag)) stack.push(element);
    } else {
      stack.at(-1)?.children.push(decode(token));
    }
  }
  assert.equal(stack.length, 0);
  return elements;
}

const child = (node, tag) => node?.children.find((item) => item.tag === tag);
const hasClass = (node, name) => node.attrs?.class?.split(/\s+/).includes(name);
const textOf = (node) => typeof node === 'string' ? node : (node?.children || []).map(textOf).join('');

function sectionOf(node) {
  return node.ancestors.filter(({tag}) => ['details', 'section', 'fieldset'].includes(tag)).map((parent) => {
    const heading = child(parent, 'h3');
    // Section headings may contain a separate action such as "Tool library…".
    if (heading) return heading.children.filter((item) => item.tag !== 'button').map(textOf).join('').trim();
    return parent.attrs['aria-label'] || textOf(child(parent, 'summary') || child(parent, 'legend')).trim();
  }).filter(Boolean).join(' / ');
}

function controls(html) {
  const elements = elementsIn(html);
  const labels = new Map(elements.filter(({tag}) => tag === 'label').map((el) => [el.attrs.for, textOf(el).trim()]));
  const records = [];
  for (const el of elements) {
    const {attrs, tag} = el;
    if (hasClass(el, 'selection-row')) {
      const label = textOf(child(el, 'span'));
      records.push({section: sectionOf(el), key: attrs['data-value'] ?? null, label, type: tag,
        value: textOf(el.children.find((item) => hasClass(item, 'row-value'))), ...disabled(attrs)});
      continue;
    }
    if (!['input', 'select', 'textarea'].includes(tag)) continue;

    const binding = attrs['data-bind'] || '';
    const key = binding.match(/^(?:op|param):[^:]+:(.+)$/)?.[1] ?? attrs.id?.replace(/^param-/, '');
    const cell = el.ancestors.findLast(({tag}) => tag === 'td');
    const label = cell ? attrs['aria-label'] : labels.get(attrs.id);
    assert.ok(key && label, `Missing key or label on ${tag} ${attrs.id}`);
    const container = el.ancestors.findLast((item) => hasClass(item, 'ctl'));
    const unit = textOf(container?.children.find((item) => hasClass(item, 'unit')));
    const type = tag === 'input' ? attrs.type || 'text' : tag;
    const record = {section: sectionOf(el), key, label, unit, type};
    // Tab coordinates use a table header for the visible axis and unit.
    if (cell) {
      const row = cell.ancestors.at(-1);
      const column = row.children.filter((item) => ['th', 'td'].includes(item.tag)).indexOf(cell);
      const table = row.ancestors.findLast(({tag}) => tag === 'table');
      const headers = child(child(table, 'thead'), 'tr').children.filter((item) => item.tag === 'th');
      record.column = textOf(headers[column]);
      record.unit = record.column.match(/\(([^()]*)\)$/)?.[1] ?? '';
    }
    if (tag === 'select') {
      const options = elements.filter((item) => item.tag === 'option' && item.ancestors.includes(el));
      record.choices = options.map((item) => ({value: item.attrs.value, label: textOf(item), ...disabled(item.attrs)}));
      const selected = options.find((item) => 'selected' in item.attrs) ?? options.find((item) => !('disabled' in item.attrs));
      record.value = selected?.attrs.value ?? '';
    } else {
      record.value = type === 'checkbox' ? 'checked' in attrs : attrs.value ?? textOf(el);
      if ('placeholder' in attrs) record.placeholder = attrs.placeholder;
    }
    records.push({...record, ...disabled(attrs)});
  }
  return records;
}

function disabled(attrs) {
  return 'disabled' in attrs ? {disabled: true} : {};
}

test('rendered operation inspector matches the golden for each catalog kind and job variant', () => {
  const actual = cases();
  const path = fixture('inspector-golden');
  if (process.env.UPDATE_GOLDEN === '1') writeFileSync(path, JSON.stringify(actual, null, 2) + '\n');
  const expected = JSON.parse(readFileSync(path, 'utf8'));
  assert.deepEqual(Object.keys(actual), Object.keys(expected), 'rendered inspector cases');
  for (const [name, records] of Object.entries(actual)) {
    for (let index = 0; index < Math.max(records.length, expected[name].length); index++) {
      assert.deepEqual(records[index], expected[name][index], `${name}, control ${index + 1}`);
    }
  }
});
