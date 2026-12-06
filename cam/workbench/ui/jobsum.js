// The job in one line: how many tools it uses, how often the machine changes
// them, and how many features of each setup no toolpath cuts yet. State only.
import { openWork } from './adder.js';
import { get } from '../format.js';
import { valueOf } from '../contracts/document.js';

export function jobSummary({manifest, job, features = new Map()}) {
  const tools = new Set();
  // Changes are the ones the job clock charges for, so the two agree; before
  // timing arrives, every switch to another tool counts.
  let changes = 0, timed = 0, last = null;
  for (const setup of job?.setups ?? []) {
    for (const op of setup.ops ?? []) {
      if (op.enabled === false) continue;
      if ((op.timeBreakdown?.toolChange ?? 0) > 0) timed++;
      const tool = op.toolNumber ?? op.toolId;
      if (tool == null) continue;
      tools.add(tool);
      if (last != null && tool !== last) changes++;
      last = tool;
    }
  }
  if (timed) changes = timed;
  const open = (job?.setups ?? []).map((setup) => ({setup:setup.id, n:openWork(manifest, job, features.get(setup.id), setup.id).length}))
    .filter(({n}) => n > 0);
  return {tools:tools.size, changes, open, unmachined:open.reduce((sum, {n}) => sum + n, 0)};
}

const s = (n) => n === 1 ? '' : 's';

export function summaryHtml({tools, changes, unmachined, open}, h, controls = '') {
  if (!tools && !unmachined) return controls;
  const parts = [`<span>${tools} tool${s(tools)} · ${changes} change${s(changes)}</span>`];
  if (unmachined) parts.push(`<button class="left" data-unmachined="${h(open[0].setup)}">${unmachined} not machined yet</button>`);
  if (controls) parts.push(controls);
  return parts.join('');
}

// The job's own choices (how hard automatic feeds push) as segmented
// buttons on the job line. The manifest names the fields; the job's
// settings hold their values.
export function jobControlsHtml(manifest, settings, h) {
  return manifest.entity('job').fields.filter((field) => field.choices?.length && field.editable !== false).map((field) => {
    const value = valueOf(get(settings ?? {}, field.read)) ?? field.default;
    const buttons = field.choices.map((choice) => {
      const on = choice.value === value;
      return `<button class="${on ? 'on' : ''}" aria-pressed="${on}" data-job-field="${h(field.key)}" data-value="${h(choice.value)}">${h(choice.label)}</button>`;
    }).join('');
    return `<span class="seg" role="group" aria-label="${h(field.label)}"><span>${h(field.label)}</span>${buttons}</span>`;
  }).join('');
}
