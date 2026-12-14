export function jobSummary({job}) {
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
  return {tools:tools.size, changes};
}
