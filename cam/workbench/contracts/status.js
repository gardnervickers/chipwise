// Status: issues with targets, plus the live event stream. Nothing here is
// modal: the pill shows the worst open issue and verification is a quiet badge.

export function issues(job) {
  const out = [];
  for (const b of job.readiness?.blockers ?? []) out.push({severity:'blocks-post', text:b.text, target:b.target, kind:b.kind});
  for (const setup of job.setups) for (const op of setup.ops) {
    if (op.enabled === false) continue;
    if (op.refusal) out.push({severity:'warn', text:`${op.name}: ${op.refusal.title}`, target:{op:op.id}, refusal:op.refusal});
  }
  for (const n of job.readiness?.notes ?? []) out.push({severity:'info', text:n.text, target:n.targets?.[0], count:n.count});
  return out;
}

export function pill(job, {planning, offline, error} = {}) {
  if (offline) return {tone:'bad', text:offline};
  if (error) return {tone:'bad', text:error};
  if (!job) return {tone:'', text:'Open a part'};
  if (planning || job.planning || job.planRevision !== job.rev) return {tone:'busy', text:'Planning toolpaths'};
  if (job.programEmpty) return {tone:'warn', text:job.programMessage || 'No toolpaths yet'};
  const blocker = job.readiness?.blockers?.[0];
  if (blocker) {
    const more = job.readiness.blockers.length - 1;
    return {tone:'warn', text:blocker.text + (more > 0 ? ` (+${more} more)` : ''), target:blocker.target};
  }
  if (job.verification?.error) return {tone:'warn', text:'Check failed. Click to retry', retry:true};
  return {tone:'', text:'Ready to post', post:true};
}

// Background verification is a quiet state, never a gate on looking at the plan.
export const rechecking = (job) => Boolean(job && !job.programEmpty && job.planRevision === job.rev &&
  !job.verification?.error && !(job.verification?.current && job.verification?.pct >= 100));

export function subscribe(source, onEvent) {
  source.onmessage = (event) => {
    try { onEvent(JSON.parse(event.data)); } catch { /* ignore malformed */ }
  };
  return () => source.close();
}
