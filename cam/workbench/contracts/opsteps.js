// A toolpath's settings as stacked steps, in the order of the manifest's
// operationRoute (Tool, Geometry, Heights, Passes, Linking). The server tags
// each field with its step and marks as core the few that sum up a folded
// step. Only one step is open at a time; an open step shows all of its
// fields, and a folded step reads as one line.
import { num } from '../src/lib/format.ts';
import { stateOf, widgetOf } from './fields.js';

// The manifest route IDs of tabs with dedicated settings layouts.
export const operationSteps = {
  levels: 'heights',
  cutting: 'passes',
  transfers: 'linking',
};

// Roughing can use a different order in each group of levels. Keep the
// committed result distinct from the editable request, including on fallback.
export function roughingOrderLine(requested, used) {
  if (!used || (requested !== 'compare' && requested !== 'depthFirst')) return '';
  const {depthFirst, levelFirst} = used;
  if (![depthFirst, levelFirst].every(n => Number.isSafeInteger(n) && n >= 0)) return '';
  if (!depthFirst && !levelFirst) return 'Level first · no depth-first candidates';
  if (!depthFirst) return 'Used level first';
  if (!levelFirst) return 'Used depth first';
  return `Mixed · depth first in ${depthFirst} of ${depthFirst + levelFirst} groups`;
}

// The steps a toolpath of these fields shows, each with the core fields that
// sum it up and the rest. The step that holds what the toolpath cuts always shows.
export function groupSteps(route, fields) {
  return route.map((step) => {
    const mine = fields.filter((f) => f.step === step.id);
    const core = mine.filter((f) => f.core);
    // A step with no core field shows all of its few fields.
    return {step, core:core.length ? core : mine, more:core.length ? mine.filter((f) => !f.core) : []};
  }).filter(({step, core}) => core.length || step.targets);
}

// Whether a field's value was set on purpose rather than left to the plan.
export const changedFrom = (values) => (f) => stateOf(values[f.key]).source === 'override';

function shown(field, value) {
  if (value == null || value === '' || typeof value === 'object') return null;
  if (field.choices?.length) return field.choices.find((c) => c.value === value)?.label ?? String(value);
  if (typeof value === 'boolean') return value ? field.label : null;
  // Degrees sit on the number; other units stand apart.
  if (typeof value === 'number') return `${num(value, 2)}${field.unit === '°' ? '°' : field.unit ? ` ${field.unit}` : ''}`;
  return String(value);
}

// One line that says where a step stands: what it cuts, the tool, then its
// core values. Numbers always say what they are.
export function stepLine(group, values, {tool = '', cuts = '', isTool = () => false, extra = ''} = {}) {
  const parts = [];
  if (group.step.targets && cuts) parts.push(cuts);
  if (extra) parts.push(extra);
  const list = [...group.core, ...group.more.filter(changedFrom(values))];
  for (const f of list) {
    if (isTool(f)) { if (tool) parts.push(tool); continue; }
    if (widgetOf(f)) continue;
    const text = shown(f, stateOf(values[f.key]).value);
    if (text != null) parts.push({f, text});
  }
  const said = [...new Set(parts.map((p) => typeof p === 'string' ? p : p.f.unit ? `${p.f.label} ${p.text}` : p.text))];
  return said.slice(0, 3).join(' · ') || 'As planned';
}

// The step a problem belongs to: the step of the first field a refusal's fix
// would change, or the step that holds targets when nothing is picked yet.
export function problemStep(groups, op, {needsTargets = false} = {}) {
  // A fix patches params by key, and other fields (the tool) at the top.
  const keys = (op.refusal?.actions ?? []).flatMap(({patch = {}}) =>
    Object.keys(patch).flatMap((k) => k === 'params' ? Object.keys(patch.params ?? {}) : [k]));
  for (const key of keys) {
    const group = groups.find(({core, more}) => [...core, ...more].some((f) => f.key === key));
    if (group) return group.step.id;
  }
  if (needsTargets) return groups.find(({step}) => step.targets)?.step.id ?? null;
  return null;
}

// After a finishing act on a step, the next one that still needs something;
// null when the rest are fine as planned.
export function nextNeeding(groups, from, needs) {
  const at = groups.findIndex(({step}) => step.id === from);
  return groups.slice(at + 1).find(({step}) => needs(step.id))?.step.id ?? null;
}
