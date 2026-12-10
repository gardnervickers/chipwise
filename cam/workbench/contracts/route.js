// The job's route: Setup, Toolpaths, Check, Post. In the Setup stage the
// left pane lists the current setup's steps (from the manifest's setupRoute)
// and the right card holds the one step that is open. Zero is the gate: a
// setup's toolpaths stay locked until its zero is set on purpose.
import { get } from '../src/lib/format.ts';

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

// Where the zero is now, and the button that picks it in the view: a
// corner, edge middle or centre of the stock or model box, or a point on
// the part.
const SNAP_FROM = [['stock', 'Stock box'], ['part', 'Model box'], ['point', 'Point on part']];

// The setupSettings body that sets the suggested zero, on the work offset the
// setup already has.
export function zeroBody(setup) {
  const zero = zeroOf(setup);
  return {origin:zero.suggested?.origin, wcs:setup.wcs ?? zero.suggested?.wcs};
}
