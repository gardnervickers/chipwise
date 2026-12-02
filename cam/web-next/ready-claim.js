import { allOps, stockGroupSummary } from './ui.js';

export const switchedOffOps = (job) => allOps(job).filter((op) => op.enabled === false && op.switchedOff);

export function readinessRows(s, issues) {
  const groups = new Map();
  if (s.verified) for (const group of s.verification?.problemGroups || []) {
    if (group.kind !== 'left') continue;
    for (const {problem} of group.locations) groups.set(String(problem),group);
  }
  const seen = new Set();
  return issues.flatMap((issue,index) => {
    if (issue.accepted || issue.kind === 'switchedOff') return [];
    const group = groups.get(String(issue.target?.problem));
    if (group && seen.has(group.id)) return [];
    if (group) seen.add(group.id);
    const feature = group?.nearestFeature?.name;
    const text = group?.locations[0]?.regionDescription ||
      (feature && group.count > 1 ? `Material left near ${feature}` : issue.text || issue);
    return [{issue,index,text,summary:group && stockGroupSummary(group)}];
  });
}

// Match unfinished() in chipwise-report, including check_tag's default of Note.
function unfinished(job) {
  let off = 0, left = 0, vise = 0, features = 0;
  for (const note of job.readiness?.notes || []) {
    if (!note || typeof note !== 'object' || ['pass','fail','info'].includes(note.status)) continue;
    const targets = note.targets?.length ? note.targets : note.target ? [note.target] : [];
    const count = note.count ?? Math.max(targets.length,1);
    switch (note.kind) {
      case 'switchedOff': off += count; break;
      case 'left': left += count; break;
      case 'vise': vise += count; break;
      case 'chamfer': break;
      default:
        if (targets.some(({feature}) => typeof feature === 'number' || (typeof feature === 'string' && feature.length > 0))) {
          features += count;
        }
    }
  }
  // The server groups one switchedOff note per planner-disabled operation.
  // Either representation can supply the count when the other is absent.
  off = Math.max(off,switchedOffOps(job).length);
  return [
    off && `${off} operation${off === 1 ? '' : 's'} switched off`,
    left && `${left} place${left === 1 ? '' : 's'} with material left`,
    vise && `${vise} operation${vise === 1 ? '' : 's'} stopped above the vise`,
    features && `${features} ${features === 1 ? 'feature without its own cut' : 'features without their own cut'}`,
  ].filter(Boolean).join(', ');
}

export function readyClaim(s) {
  const {job,verification} = s;
  const failure = job?.verification?.error || (job?.planRevision === null ? 'Planning failed' : '');
  const current = s.verified && verification && verification.rev === job?.rev &&
    verification.current !== false && job?.verification?.current !== false;
  // A terminal failure cannot produce current verification. Pending edits
  // still take precedence over a failure on the previous snapshot.
  if (!job || s.offline || s.pending || s.planning || (!current && !failure)) {
    return {state:'checking',label:'Re-checking…',detail:''};
  }

  const blockers = readinessRows(s,job.readiness?.blockers || []);
  const post = s.postResult;
  const denied = post && (post.rev == null || post.rev === job.rev) && post.export?.eligible !== true;
  if (failure || blockers.length || s.blocked || denied || s.postError) {
    const count = blockers.length || (denied && post.export?.blockedReasons?.length) || 1;
    const changed = current && verification.problems?.some((issue) => issue.stockReviewChanged && !issue.accepted);
    const title = changed ? 'Checked stock changed since acceptance' : 'Posting blocked';
    const label = `${title} · ${count} blocker${count === 1 ? '' : 's'}`;
    return {state:'blocked',label,detail:failure || s.postError || ''};
  }

  const detail = unfinished(job);
  return detail ? {state:'incomplete',label:`Part incomplete · ${detail}`,detail} :
    {state:'ready',label:'Ready to run',detail:''};
}
