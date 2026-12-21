import { publishedPlan } from '../../contracts/progress.js';
import { hasPlan } from '../../contracts/status.js';
import { S, redraw } from './state.ts';
import type { MachiningTarget, Op } from '../types.ts';
import { geometryEditor, geometrySaving, surfaceAssignmentDraft } from './geometry.ts';

export interface TargetInspection {target: MachiningTarget, provisional: boolean}

// An incoming revision can be visible in progress before the job snapshot.
function newestRevision() {
  return Math.max(S.job?.rev ?? -1, S.phase?.rev ?? -1, S.progress?.rev ?? -1,
    S.gen?.rev ?? -1, S.targetRevision?.rev ?? -1, S.ready ?? -1);
}

// The edit queue still includes the request that started planning. Its
// target can show once the revision advances, unless another edit waits.
export function markTargetEdit() {
  S.targetEditRev = newestRevision();
}

export function noteTargetRevision(rev: number, state: 'planning' | 'ready' | 'error') {
  if (!Number.isSafeInteger(rev) || rev < newestRevision()) return;
  const seen = S.targetRevision;
  if (seen?.rev === rev && (state === seen.state || state === 'planning' || seen.state === 'error')) return;
  S.targetRevision = {rev, state};
  const p = S.progress;
  if (p && (p.rev < rev || p.rev === rev && state !== 'planning')) p.targets?.clear();
  redraw();
}

function attemptOpen(rev: number) {
  const job = S.job;
  return Boolean(job && rev === newestRevision() && rev > (S.published ?? -1) &&
    !(S.targetRevision?.rev === rev && S.targetRevision.state !== 'planning') &&
    !publishedPlan(S.phase, S.ready, rev) &&
    (rev > job.rev || job.planning));
}

function belongsTo(target: MachiningTarget | undefined, op: string, setup: string | undefined) {
  return Boolean(setup && target?.operation === op && target.setup === setup);
}

export function recordTarget(event: {rev: number, pass: number, op: string, target?: MachiningTarget}) {
  const p = S.progress;
  const {rev, pass, op, target} = event;
  if (!Number.isSafeInteger(pass) || !attemptOpen(rev) || p?.rev !== rev ||
      p.pass !== pass || p.current !== op || p.done.has(op) ||
      target?.operation !== op || !Array.isArray(target.groups)) return;
  // A newly added operation may not be in the snapshot yet. Check its
  // setup identity against the document when its inspector is drawn.
  const targets: Map<string, MachiningTarget> = p.targets ??= new Map();
  targets.set(op, target);
  redraw();
}

// Omission geometry has no provisional form. The server can publish an
// earlier plan for this job. Check the current document and edit revision
// separately from whether the server has published a plan.
export function inspectCutGaps(op: Op) {
  const job = S.job;
  return Boolean(job && job.jobId === S.jobId && hasPlan(job) && newestRevision() === job.rev &&
    S.selected === op.id && op.enabled !== false && S.doc?.ops.get(op.id) === op &&
    S.preview?.state !== 'forking' && !S.edits.size && !S.pending.size && !S.pendingFields.size &&
    !geometryEditor(op).draft &&
    ['generated','refused','skipped'].includes(op.status) && op.readouts?.cutOmissions?.causes?.length);
}

export function inspectTarget(op: Op): TargetInspection | null {
  const job = S.job;
  const rev = newestRevision();
  if (!job || job.jobId !== S.jobId || S.selected !== op.id || op.enabled === false ||
      S.doc?.ops.get(op.id) !== op || S.preview?.state === 'forking' ||
      S.edits.size > 1 || S.edits.size && rev <= S.targetEditRev ||
      geometryEditor(op).draft && !geometrySaving(op)) return null;
  const setup = S.doc.opSetup.get(op.id);
  const p = S.progress;
  const proposal: MachiningTarget | undefined = p?.targets?.get(op.id);
  if (proposal && attemptOpen(p.rev) && belongsTo(proposal, op.id, setup)) {
    return {target:proposal, provisional:true};
  }
  if (rev > job.rev || !hasPlan(job) ||
      S.targetRevision?.rev === job.rev && S.targetRevision.state === 'error') return null;
  const retained: MachiningTarget | undefined = op.readouts?.machiningTarget;
  return retained && belongsTo(retained, op.id, setup) && Array.isArray(retained.groups)
    ? {target:retained, provisional:false}
    : null;
}

export function surfacePatchPreview(inspection: TargetInspection | null) {
  if (!inspection) return null;
  const {target, provisional} = inspection;
  const op = S.doc?.ops.get(target.operation);
  if (!target.surfacePatchMesh || !op || S.geometryTab !== op.id || S.playing || S.inspection ||
      S.panel || S.adding || surfaceAssignmentDraft(op)) return null;
  if (!provisional && (S.pending.has(op.id) ||
      [...S.pendingFields.keys()].some(key => key.startsWith(`${op.id}:`)))) return null;
  return target.surfacePatchMesh;
}
