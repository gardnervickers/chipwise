// Status: issues with targets, plus the live event stream. Nothing here is
// modal: the pill shows the worst open issue and verification is a quiet badge.

export function issues(job) {
  const out = [];
  for (const b of job.readiness?.blockers ?? []) out.push({severity:'blocks-post', text:b.text, target:b.target, kind:b.kind});
  for (const setup of job.setups) for (const op of setup.ops) {
    if (op.enabled === false) continue;
    if (op.refusal) out.push({severity:'warn', text:`${op.name}: ${op.refusal.title}`, target:{op:op.id}, refusal:op.refusal});
    for (const error of op.errors ?? []) out.push({severity:'blocks-post', text:`${op.name}: ${error.text}`, target:{op:op.id}, at:error.at ? {...error.at, setup:setup.id} : null});
  }
  for (const n of job.readiness?.notes ?? []) out.push({severity:'info', text:n.text, target:n.targets?.[0], count:n.count});
  return out;
}

// The server says whether the job is ready (readiness.state); the pill only
// words that state. Servers without it fall through to the older fields.
// `blocking`, when given, is the loaded issues list's open blockers, which
// the pill counts in place of the readiness blockers it groups.
export function pill(job, {planning, offline, error, blocking} = {}) {
  if (offline) return {tone:'bad', text:offline};
  if (error) return {tone:'bad', text:error};
  if (!job) return {tone:'', text:'Open a part'};
  // A plan being made outranks what the last plan said.
  if (planning) return {tone:'busy', text:'Planning toolpaths'};
  // A job still being set up has nothing wrong with it, only nothing to cut.
  if (!job.setups?.some((s) => s.ops?.length)) return {tone:'', text:job.setups?.length ? 'No toolpaths yet' : 'No setups yet'};
  const state = job.readiness?.state;
  if (state) return stated(job, state, planning, blocking);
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

function stated(job, state, planning, blocking) {
  const r = job.readiness;
  if (state === 'blocked') {
    // One blocker reads as itself; several read as the issues list heads them.
    const listed = blocking?.length ? blocking : null;
    const blocker = listed ? {text:listed[0].title ?? listed[0].text} : r.blockers?.[0];
    const count = listed?.length ?? r.blockers?.length ?? 0;
    const text = count > 1 ? `${count} to fix before posting` : blocker?.text ?? 'Not ready to post';
    return {tone:'bad', text, target:count > 1 ? undefined : blocker?.target};
  }
  // Until every server reports an empty program as a blocker.
  if (job.programEmpty) return {tone:'warn', text:job.programMessage || 'No toolpaths yet'};
  if (job.verification?.error) return {tone:'warn', text:'Check failed. Click to retry', retry:true};
  if (state === 'checking' || state === 'working') return {tone:'busy', text:planning || job.planning ? 'Planning toolpaths' : 'Checking toolpaths'};
  // Warnings never hold the post, but the job never reads plainly ready
  // while one stands: it says how many there are to look at.
  const warned = r.warnings ?? 0;
  // A toolpath the program goes without is said by name of kind, not as
  // one warning among others.
  const leftOut = r.coverage?.leftOut ?? 0;
  if (leftOut > 0) return {tone:'warn', text:`Can post, but ${leftOut === 1 ? '1 toolpath is' : `${leftOut} toolpaths are`} not in the program`, post:true};
  // What the program leaves undone is said in the same words, with the
  // same count, as the job panel and the Post dialog say it.
  const undone = state === 'incomplete' ? (r.unfinished ?? []).filter((u) => typeof u === 'string') : [];
  if (undone.length && warned > 0) return {tone:'warn', text:`Can post: ${undone.join(', ')}`, post:true};
  if (warned > 0) return {tone:'warn', text:`Can post with ${warned} ${warned === 1 ? 'warning' : 'warnings'}`, post:true};
  if (state === 'incomplete') {
    const first = r.unfinished?.[0];
    return {tone:'warn', text:typeof first === 'string' ? first : first?.text ?? 'Some of the part is not cut yet'};
  }
  return {tone:'', text:'Ready to post', post:true};
}

// Background verification is a quiet state, never a gate on looking at the plan.
export const rechecking = (job) => Boolean(job && !job.programEmpty && job.planRevision === job.rev &&
  !job.verification?.error && !(job.verification?.current && job.verification?.pct >= 100));

export function subscribe(source, onEvent) {
  // After the server restarts, the stream reconnects: say so, so the page
  // fetches the job again.
  source.onopen = () => onEvent({type:'open'});
  source.onmessage = (event) => {
    try { onEvent(JSON.parse(event.data)); } catch { /* ignore malformed */ }
  };
  return () => source.close();
}

// A toolpath's collisions: errors the planner found on a path it still
// made. Each with a time on it lands on the job clock at its toolpath's
// start plus that time, in clock order, so playback can stop there.
export function collisions(doc, clock) {
  const out = [];
  for (const [id, op] of doc.ops) {
    if (op.enabled === false) continue;
    (op.errors ?? []).forEach((error, index) => {
      const span = clock?.span(id);
      const t = span && error.t >= 0 ? Math.min(span.t1, span.t0 + error.t) : null;
      out.push({op:id, setup:doc.opSetup.get(id), index, t, at:error.at ?? null, text:error.text ?? ''});
    });
  }
  return out.sort((a, b) => (a.t ?? Infinity) - (b.t ?? Infinity));
}

// The first collision playback reaches going from t0 to t1, if any.
export function stopBetween(stops, t0, t1, pausedAt = null) {
  const start = pausedAt?.t === t0 ? stops.indexOf(pausedAt) + 1 : 0;
  for (let i = start; i < stops.length; i++) {
    const stop = stops[i];
    if (stop.t == null || stop.t > t1) break;
    if (stop.t >= t0) return stop;
  }
  return null;
}
