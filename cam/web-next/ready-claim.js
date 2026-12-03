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

export const hasCurrentVerification = ({job,verification,verified,planning}) => Boolean(
  job && !planning && !job.planning && job.planRevision !== null && !job.verification?.error &&
  job.readiness?.state !== 'checking' &&
  verified && verification && verification.rev === job.rev &&
  verification.current !== false && job.verification?.current !== false);

const checking = () => ({state:'checking',label:'Re-checking…',detail:''});

export function readyClaim(s) {
  const {job,verification} = s;
  if (!job || s.offline || s.pending || (s.planning && !job.planning)) return checking();

  const readiness = job.readiness?.state;
  const failure = job.verification?.error || (!job.planning && job.planRevision === null ? 'Planning failed' : '');
  const current = hasCurrentVerification(s);
  const result = s.postResult;
  const post = current && result?.rev != null && result.rev === job.rev ? result.export : undefined;
  const state = readiness === 'blocked' ? readiness : post?.state ?? readiness;
  if (state === 'checking' || (state !== 'blocked' && !current && !failure)) return checking();
  if (state === 'blocked' || failure || s.postError) {
    const blockers = readinessRows(s,job.readiness?.blockers || []);
    const count = blockers.length || post?.blockedReasons?.length || 1;
    const changed = current && verification.problems?.some((issue) => issue.stockReviewChanged && !issue.accepted);
    const title = changed ? 'Checked stock changed since acceptance' : 'Posting blocked';
    const label = `${title} · ${count} blocker${count === 1 ? '' : 's'}`;
    return {state:'blocked',label,detail:failure || s.postError || ''};
  }

  if (state === 'incomplete') {
    const detail = job.readiness?.unfinished?.join(', ') ?? '';
    return {state,label:detail ? `Part incomplete · ${detail}` : 'Part incomplete',detail};
  }
  if (state === 'ready') return {state,label:'Ready to run',detail:''};
  return checking();
}
