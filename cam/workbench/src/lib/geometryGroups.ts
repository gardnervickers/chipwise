import { faceKey, type FaceId } from './geometryEdit.ts';

export type SurfaceAction = 'machine' | 'avoid';
export const surfaceActions: Record<SurfaceAction, string> = {machine:'Machine', avoid:'Avoid'};
export interface GroupSelector {faces: FaceId[]}
interface SurfaceSelection {selector: GroupSelector, role?: SurfaceAction}
export type GroupParam = number | boolean;
export interface GroupOverride extends SurfaceSelection {params: Record<string, GroupParam>}
export interface GeometryGroup extends SurfaceSelection {
  label: string;
  editableKeys: string[];
  params: Record<string, GroupParam>;
  inherited: Record<string, GroupParam>;
  overrides: Record<string, GroupParam>;
  labels: Record<string, string>;
  order: number | null;
  shadowedFaces: number;
}

export const groupValue = (group: GeometryGroup, field: string) =>
  group.params[field] ?? group.inherited[field];

export const ADDITIONAL_AXIAL_STOCK = 'additionalAxialStock';
export const ADDITIONAL_CLEARANCE = 'additionalClearance';

export const groupKey = (selector: GroupSelector) => selector.faces.map(faceKey).sort().join(',');
export const surfaceAction = (group: SurfaceSelection): SurfaceAction => group.role ?? 'machine';
export const surfaceKey = (group: SurfaceSelection) => `${surfaceAction(group)}:${groupKey(group.selector)}`;

export function matchesGroupRow(group: GeometryGroup, row: GroupOverride, index: number) {
  return group.order === index && surfaceKey(group) === surfaceKey(row);
}

export function hasDuplicateGroup(saved: GroupOverride[], draft: SurfaceSelection, edited: GroupOverride | undefined) {
  const key = surfaceKey(draft);
  return (!edited || surfaceKey(edited) !== key) && saved.some((row) => surfaceKey(row) === key);
}

// Copy model membership as a whole. A missing face in a reused set must
// not change what the source selected into a smaller selection.
export function selectableFaces(faces: FaceId[], eligible: FaceId[]): FaceId[] | null {
  const byId = new Map(eligible.map((face) => [faceKey(face), face]));
  const selected = faces.map((face) => byId.get(faceKey(face)));
  return selected.every((face): face is FaceId => face != null) ? selected : null;
}

export function groupAtFace(groups: GeometryGroup[], face: number | string | null | undefined) {
  if (face == null) return null;
  const key = faceKey(face);
  const matches = groups.filter((group) => group.selector.faces.some((id) => faceKey(id) === key));
  const saved = matches.filter((group) => group.order != null).sort((a, b) => b.order! - a.order!);
  if (saved.length) return saved[0];
  return matches.length === 1 ? matches[0] : null;
}

export function changeGroupOverride(saved: GroupOverride[], selection: SurfaceSelection, index: number | null,
  field: string, value: GroupParam | null, keepMembership: boolean) {
  const row = index == null ? undefined : saved[index];
  if (index == null ? hasDuplicateGroup(saved, selection, undefined) : !row || surfaceKey(row) !== surfaceKey(selection)) return null;
  const params = {...row?.params};
  if (value == null) delete params[field];
  else params[field] = value;
  const next = [...saved];
  if (Object.keys(params).length || row && keepMembership) {
    // A selected row may include labels, inherited values and plan results.
    // Persist only the input contract, including explicit zero and false.
    const {selector, role} = row ?? selection;
    const entry = {selector, ...(role ? {role} : {}), params};
    if (index == null) next.push(entry);
    else next[index] = entry;
  } else if (index != null) next.splice(index, 1);
  return next;
}
