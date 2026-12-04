// The job's route: Setup, Toolpaths, Check, Post. In the Setup stage the
// left pane lists the current setup's steps (from the manifest's setupRoute)
// and the right card holds the one step that is open. Zero is the gate: a
// setup's toolpaths stay locked until its zero is set on purpose.
import { get, h } from '../format.js';
import { display } from '../contracts/document.js';
import { renderFields, stateOf, widgetOf } from './fields.js';
import { originWords, shiftWords } from './snaps.js';

export const STAGES = [['setup', 'Setup'], ['toolpaths', 'Toolpaths'], ['check', 'Check'], ['post', 'Post']];

// The step that gates a setup's toolpaths: its zero.
export const gateStep = (manifest) => manifest.setupRoute?.find((s) => s.gate)?.id ?? null;

// Whether a setup's zero is set, and the zero suggested for it.
export function zeroOf(setup) {
  return {set:Boolean(setup?.zero?.set), suggested:setup?.zero?.suggested ?? null};
}

// The first setup whose zero is not set yet.
export function firstUnzeroed(job) {
  return job?.setups.find((s) => !zeroOf(s).set) ?? null;
}

// Whether a step or field applies to this record: one that `needs` a value
// (the rotary axis, on a machine with a rotary table) shows only with it.
export const applies = (record) => (x) => !x.needs || get(record, x.needs) != null;

// The steps of one setup's route.
export function routeOf(manifest, record) {
  return (manifest.setupRoute ?? []).filter(applies(record));
}

// The entity sections a setup step shows, in order: every entity field the
// manifest tags with this step, grouped by the entity that owns it.
export function stepSections(manifest, doc, setupId, step) {
  const setup = doc.setups.find((s) => s.id === setupId);
  if (!setup) return [];
  const sources = [doc.stock, setup.fixture, setup.entity];
  return sources.map((entity) => ({
    entity,
    fields:manifest.entity(entity.type).fields.filter((f) => f.step === step && applies(entity.record)(f)),
  })).filter((s) => s.fields.length);
}

// The rotary axis in words: where it came from and which way it runs.
const FROM = {bar:'The bar stock\'s axis', cylinder:'The largest round face\'s axis', longestAxis:'The part\'s longest axis'};

// Whether a value a step needs is in use yet: a suggested rotary axis that
// is not the bar's own is shown but not used until it is set.
export const inUse = (value) => value?.zeroOnAxis !== false;

// What the work zero must respect on this setup, said by the values its
// steps need (on a rotary, the zero sits on the axis).
export function zeroNotes(manifest, record) {
  return routeOf(manifest, record).filter((s) => s.needs).map((s) => get(record, s.needs)?.zeroNote).filter(Boolean);
}

// The setupSettings value that sets a suggested axis as it is.
export function axisBody(axis) {
  return axis?.face ? {face:axis.face} : axis?.edge ? {edge:axis.edge} : {point:axis?.point, direction:axis?.direction};
}
export function describeAxis(axis) {
  if (!axis) return '';
  const d = axis.direction ?? [];
  const at = d.findIndex((v) => Math.abs(v) > 0.999);
  const along = at >= 0 ? `along ${'XYZ'[at]}` : 'at an angle';
  if (axis.source === 'suggested') return `${FROM[axis.suggestedFrom] ?? 'Suggested'}, ${along}`;
  const what = axis.face ? 'From a round face' : axis.edge ? 'From an edge' : 'Set by hand';
  return `${what}, ${along}`;
}

// One line that says where a step stands, read from the fields it holds.
export function stepSummary(manifest, doc, job, setupId, step) {
  const setup = doc.setups.find((s) => s.id === setupId);
  if (!setup) return '';
  if (step.shows === 'file') return job.file?.name ?? '';
  if (step.gate && !zeroOf(setup.record).set) return 'Not set yet';
  const parts = [];
  for (const {entity, fields} of stepSections(manifest, doc, setupId, step.id)) {
    const shown = display(manifest, entity.type, entity.record);
    for (const f of fields) {
      if (widgetOf(f) === 'axis') parts.push({f, text:describeAxis(get(entity.record, f.read))});
      if (widgetOf(f) || f.type === 'text') continue;
      const value = shown[f.key];
      if (value == null || value === '' || typeof value === 'object') continue;
      parts.push({f, text:f.unit ? `${value} ${f.unit}` : String(value)});
    }
  }
  // Numbers say what they are once there is more than one; a value two
  // entities share (the fixture type on the job and on the setup) shows once.
  const numbers = parts.filter(({f}) => f.unit).length;
  const said = [...new Set(parts.map(({f, text}) => f.unit && numbers > 1 ? `${f.label} ${text}` : text))];
  return said.slice(0, 3).join(' · ');
}

// The left pane in the Setup stage: the steps for one setup, then what
// opens next.
export function routeHtml({manifest, doc, job, setupId, open}) {
  const setup = doc.setups.find((s) => s.id === setupId);
  if (!setup) return '';
  const zero = zeroOf(setup.record);
  const others = doc.setups.filter((s) => s.id !== setupId);
  const steps = routeOf(manifest, setup.record).map((step, i) => {
    const needs = step.gate && !zero.set || step.needs && !inUse(get(setup.record, step.needs));
    const state = open === step.id ? 'open' : needs ? 'needs' : 'done';
    return `<button class="step ${state}" data-step="${h(step.id)}" aria-expanded="${open === step.id}" title="${h(step.hint ?? '')}">
      <i></i><span><b>${h(step.label)}</b><small>${h(stepSummary(manifest, doc, job, setupId, step))}</small></span><kbd>${i + 1}</kbd></button>`;
  }).join('');
  const switcher = others.length ? `<span class="others">${others.map((s) =>
    `<button class="link" data-route-setup="${h(s.id)}">Setup ${s.index + 1}${zeroOf(s.record).set ? '' : ' ·  zero not set'}</button>`).join('')}</span>` : '';
  return `<div class="routehead"><b>Setup ${setup.index + 1} · ${h(setup.name)}</b>${switcher}</div>
    <div class="steps">${steps}</div>
    <div class="then"><span class="label">Then</span>
      <button class="link" data-stage="toolpaths">Toolpaths</button></div>`;
}

// A setup's steps as a row of chips above its toolpaths, each opening its
// step: an unset zero is an error on the setup, a value not in use yet a
// warning.
export function setupChips({manifest, doc, job, setupId}) {
  const setup = doc.setups.find((s) => s.id === setupId);
  if (!setup) return '';
  const zero = zeroOf(setup.record);
  return routeOf(manifest, setup.record).map((step) => {
    const err = step.gate && !zero.set;
    const warn = step.needs && !inUse(get(setup.record, step.needs));
    const line = stepSummary(manifest, doc, job, setupId, step);
    return `<button class="schip${err ? ' err' : warn ? ' warn' : ''}" data-route-step="${h(setupId)}" data-step-id="${h(step.id)}" title="${h(`${step.label}: ${line}`)}">${err ? `${h(step.label)} not set` : h(step.label)}</button>`;
  }).join('');
}

// The right card for one step: the fields it holds, each section routed to
// the entity that owns it, plus what the step itself adds.
export function stepCard({manifest, doc, job, setupId, step, items, picking = false, zeroPicking = false, snapBox = 'stock'}) {
  const setup = doc.setups.find((s) => s.id === setupId);
  const route = routeOf(manifest, setup?.record);
  const at = route.findIndex((s) => s.id === step);
  const meta = route[at];
  const fields = [];
  let body = meta?.gate && setup ? pickCard(setup, zeroPicking, snapBox) : '';
  for (const {entity, fields:list} of stepSections(manifest, doc, setupId, step)) {
    const values = {};
    const keyed = list.map((f) => ({...f, key:`${entity.id}|${f.key}`, base:f.key}));
    for (const f of keyed) {
      const raw = get(entity.record, f.read);
      const state = stateOf(raw);
      const source = f.source ? get(entity.record, f.source) : state.source;
      values[f.key] = {...state, source:source === 'auto' ? 'calc' : source};
      fields.push({key:f.key, field:f, entity});
    }
    const shown = keyed.filter((f) => f.editable || values[f.key].value != null || widgetOf(f));
    // Visibility rules name sibling fields by their own keys.
    const context = Object.fromEntries(keyed.map((f) => [f.base, values[f.key].value]));
    const fctx = {scope:entity.id, manifest, setupScoped:entity.type !== 'stock', context,
      widgets:{items:(f, state, {editable}) => itemsHtmlFor(entity, items, editable),
        axis:(f, state, {editable}) => axisHtml(entity, get(entity.record, f.read), editable, picking)}};
    if (shown.length) body += `<div class="sec"><div class="fields">${renderFields(shown, values, fctx)}</div></div>`;
  }
  if (meta?.shows === 'file') body += partCard(job, setup);
  if (meta?.shows === 'checks') body += placementCard(setup);
  if (meta?.gate) body += zeroCard(manifest, setup);
  const prev = route[at - 1], next = route[at + 1];
  const nav = `<div class="sec stepnav">${prev ? `<button class="btn" data-step-go="${h(prev.id)}">← ${h(prev.label)}</button>` : '<span></span>'}
    ${next ? `<button class="btn primary" data-step-go="${h(next.id)}">${h(next.label)} →</button>`
      : `<button class="btn primary" data-zero-accept="${h(setupId)}">${zeroOf(setup?.record).set ? 'Toolpaths →' : 'Set this zero · Toolpaths →'}</button>`}</div>`;
  return {title:meta?.label ?? '', count:`step ${at + 1} of ${route.length}`, html:body + nav, fields};
}

// The rotary axis: where it came from and which way it runs, set by picking
// a round face or an edge on the part.
function axisHtml(entity, axis, editable, picking) {
  const id = h(entity.record.id);
  const waiting = !inUse(axis);
  const notes = [waiting ? 'Suggested, and not used until you set it.' : '', axis?.zeroNote ?? ''].filter(Boolean);
  return `<p class="note">${h(describeAxis(axis))}.${picking ? ' Click a round face or an edge on the part.' : ''}</p>
    ${notes.map((n) => `<p class="note${waiting ? ' warn' : ''}">${h(n)}</p>`).join('')}
    ${editable ? `<div class="acts">${waiting && !picking ? `<button class="btn primary" data-axis-use="${id}">Use this axis</button>` : ''}
    <button class="btn${picking ? ' primary' : ''}" data-axis-pick="${id}" aria-pressed="${picking}">${picking ? 'Picking… (Esc to stop)' : 'Pick from the part'}</button>
    ${axis?.source === 'set' ? `<button class="btn quiet" data-axis-reset="${id}">Use the suggestion</button>` : ''}</div>` : ''}`;
}

let itemsHtmlFor = () => '';
export function setItemsRenderer(fn) { itemsHtmlFor = fn; }

function partCard(job, setup) {
  const n = job.file?.featureCount;
  return `<div class="sec"><p class="note">${h(job.file?.name ?? 'The part')}${n ? ` · ${h(n)} features found` : ''}. The whole model is the part.</p></div>`;
}

function placementCard(setup) {
  const a = setup?.record.workholdingAdequacy;
  if (!a?.summary) return '';
  return `<div class="sec"><span class="label">Checks</span><p class="note${a.ok === false ? ' warn' : ''}">${h(a.summary)}</p></div>`;
}

// Where the zero is now, and the button that picks it in the view: a
// corner, edge middle or centre of the stock or model box, or a point on
// the part.
const SNAP_FROM = [['stock', 'Stock box'], ['part', 'Model box'], ['point', 'Point on part']];
const SNAP_HELP = {
  stock:'Click a corner, edge middle or centre of the <span class="sw stock"></span>stock box.',
  part:'Click a corner, edge middle or centre of the <span class="sw part"></span>model box.',
  point:'Click an <span class="sw model"></span>edge end, edge middle or hole centre, or anywhere on the part; the zero stays at that point of the model.',
};

function pickCard(setup, picking, snapBox) {
  const record = setup.record;
  const origin = record.origin;
  const custom = Array.isArray(origin?.custom);
  const shift = shiftWords(origin?.offset);
  const ref = origin?.reference === 'part' ? 'model' : 'stock';
  const how = [custom ? 'A fixed point on the model' : `Follows the ${ref} box`, shift ? `shifted ${shift}` : '']
    .filter(Boolean).join(' · ');
  const id = h(setup.id);
  return `<div class="sec zpick${picking ? ' live' : ''}">
    <div class="zcur"><span><b>${h(originWords(origin) || 'Default zero')}</b><small>${h(how)}</small></span>
      <button class="btn${picking ? ' primary' : ''}" data-zero-pick="${id}" aria-pressed="${picking}">${picking ? 'Picking… (Esc)' : 'Pick in the view'}</button></div>
    <div class="seg snapfrom" role="group" aria-label="Pick from">${SNAP_FROM.map(([value, label]) =>
      `<button class="${picking && snapBox === value ? 'on' : ''}" data-snap-box="${value}" data-snap-setup="${id}" aria-pressed="${picking && snapBox === value}">${label}</button>`).join('')}</div>
    ${picking ? `<p class="note">${SNAP_HELP[snapBox] ?? ''} Esc stops.</p>` : ''}
  </div>`;
}

function zeroCard(manifest, setup) {
  const zero = zeroOf(setup?.record);
  const notes = zeroNotes(manifest, setup?.record).map((n) => `<p class="note">${h(n)}</p>`).join('');
  // Every setup starts on the default zero; it reads as what it is.
  if (zero.set && !zero.chosen) return `<div class="sec">${notes}<p class="note">Using the default zero: ${h(describeZero(manifest, zero.suggested, setup.record.wcs))}. Change it above.</p></div>`;
  if (zero.set) return `<div class="sec">${notes}</div>`;
  return `<div class="sec gate">${notes}<span class="label">Suggestion</span>
    <p class="note">${h(describeZero(manifest, zero.suggested, setup.record.wcs))}. Change it above, or set it as it is.</p>
    <div class="acts"><button class="btn primary" data-zero-suggest="${h(setup.id)}">Use the suggested zero</button></div></div>`;
}

// The setupSettings body that sets the suggested zero, on the work offset the
// setup already has.
export function zeroBody(setup) {
  const zero = zeroOf(setup);
  return {origin:zero.suggested?.origin, wcs:setup.wcs ?? zero.suggested?.wcs};
}

// The suggested zero in words, from the labels of the setup fields that
// write each part of the origin: "Top of stock, left edge and front edge of
// the stock, on G54".
export function describeZero(manifest, suggested, wcs) {
  const custom = suggested?.origin?.custom;
  if (Array.isArray(custom)) {
    const [x, y, z] = custom.map((v) => +Number(v).toFixed(3));
    return `The zero this job already uses, at model X${x} Y${y} Z${z}, on ${wcs ?? suggested?.wcs ?? 'its work offset'}`;
  }
  const fields = manifest.entity('setup').fields;
  const label = (axis) => {
    const value = suggested?.origin?.[axis];
    const f = fields.find((x) => x.write?.path === `origin.${axis}`);
    return f?.choices?.find((c) => c.value === value)?.label ?? value ?? '';
  };
  const [z, x, y, ref] = ['z', 'x', 'y', 'ref'].map(label);
  const at = [x, y].filter(Boolean).map((s) => s.toLowerCase()).join(' and ');
  return `${z}${at ? `, ${at}` : ''}${ref ? ` of the ${ref.toLowerCase()}` : ''}, on ${wcs ?? suggested?.wcs ?? 'its work offset'}`;
}
