// The job in one line: how many tools it uses, how often the machine changes
// them, and how many features are not machined yet. State only.
import { openWork } from './adder.js';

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
  // Once the program is checked, what is not machined is what the server
  // found stock left on, the same count its warnings and the status go by.
  // Until then it is the features no toolpath names yet.
  const left = stockLeft(job);
  return {tools:tools.size, changes, open, checked:left != null,
    unmachined:left ? left.count : open.reduce((sum, {n}) => sum + n, 0)};
}

// The faces the checked program leaves with stock, or null while the job
// has not been checked.
export const stockLeft = (job) => job?.readiness?.stockLeft ?? null;

const s = (n) => n === 1 ? '' : 's';
