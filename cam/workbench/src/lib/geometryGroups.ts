import { faceKey } from './geometryEdit.ts';

export interface GroupSelector {faces: number[]}
export interface GroupOverride {selector: GroupSelector, params: Record<string, number>}
export interface GeometryGroup {
  selector: GroupSelector;
  label: string;
  editableKeys: string[];
  params: Record<string, number>;
  inherited: Record<string, number>;
  overrides: Record<string, number>;
  labels: Record<string, string>;
  order: number | null;
  shadowedFaces: number;
}

export type GroupLabel = Pick<GeometryGroup, 'selector' | 'label'>;
export interface PendingGroupLabels {
  jobId: string;
  rev: number;
  op: string;
  labels: GroupLabel[];
}

export function pendingGroupLabels(pending: PendingGroupLabels | null, job: {jobId: string, rev: number, planning?: boolean}, op: string) {
  return job.planning && pending?.jobId === job.jobId && pending.rev === job.rev && pending.op === op
    ? pending.labels : [];
}

export const groupValue = (group: GeometryGroup, field: string) =>
  group.params[field] ?? group.inherited[field];

export const ADDITIONAL_AXIAL_STOCK = 'additionalAxialStock';

export const groupKey = (selector: GroupSelector) => selector.faces.map(faceKey).sort().join(',');

export function groupAtFace(groups: GeometryGroup[], face: number | string | null | undefined) {
  if (face == null) return null;
  const key = faceKey(face);
  const matches = groups.filter((group) => group.selector.faces.some((id) => faceKey(id) === key));
  const saved = matches.filter((group) => group.order != null).sort((a, b) => b.order! - a.order!);
  if (saved.length) return saved[0];
  return matches.length === 1 ? matches[0] : null;
}

export function changeGroupOverride(saved: GroupOverride[], selector: GroupSelector, field: string, value: number | null) {
  const key = groupKey(selector);
  const index = saved.findIndex((entry) => groupKey(entry.selector) === key);
  const params = {...saved[index]?.params};
  if (value == null) delete params[field];
  else params[field] = value;
  const next = [...saved];
  if (Object.keys(params).length) {
    const entry = {selector: saved[index]?.selector ?? selector, params};
    if (index < 0) next.push(entry);
    else next[index] = entry;
  } else if (index >= 0) next.splice(index, 1);
  return next;
}
