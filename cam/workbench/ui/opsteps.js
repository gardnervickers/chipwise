// A toolpath's settings as stacked steps, in the order of the manifest's
// operationRoute (Tool, Geometry, Heights, Passes, Linking). The server tags
// each field with its step and marks as core the few that sum up a folded
// step. Only one step is open at a time; an open step shows all of its
// fields, and a folded step reads as one line.
import { h, num } from '../format.js';
import { stateOf, widgetOf } from './fields.js';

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

// The step to open when a toolpath is opened: its problem, else the step
// last used on this type of toolpath, else the first.
export function firstOpen(groups, problem, remembered) {
  const ids = groups.map(({step}) => step.id);
  if (problem && ids.includes(problem)) return problem;
  if (remembered && ids.includes(remembered)) return remembered;
  return ids[0] ?? null;
}

// After a finishing act on a step, the next one that still needs something;
// null when the rest are fine as planned.
export function nextNeeding(groups, from, needs) {
  const at = groups.findIndex(({step}) => step.id === from);
  return groups.slice(at + 1).find(({step}) => needs(step.id))?.step.id ?? null;
}

// The head of a step: its number, label, one line and a dot when anything in
// it was changed, a warning mark when a problem belongs to it.
export function stepHead(group, index, {open, line, dot, warn}) {
  const {step} = group;
  return `<button class="ohead${warn ? ' warn' : ''}" data-ostep-toggle="${h(step.id)}" aria-expanded="${open}" title="${h(step.hint ?? '')}">
    <i class="${dot ? 'dot' : ''}"></i><span><b>${h(step.label)}</b>${open ? '' : `<small>${h(line)}</small>`}</span><kbd>${index + 1}</kbd></button>`;
}

// Remembers the step last used on each type of toolpath, per viewer.
const KEY = 'chipwise.wb.opstep';
export const remembered = {
  get(kind) { try { return JSON.parse(localStorage.getItem(KEY) ?? '{}')[kind] ?? null; } catch { return null; } },
  set(kind, step) {
    try {
      const all = JSON.parse(localStorage.getItem(KEY) ?? '{}');
      all[kind] = step;
      localStorage.setItem(KEY, JSON.stringify(all));
    } catch { /* storage may be unavailable; the default step still opens */ }
  },
};
