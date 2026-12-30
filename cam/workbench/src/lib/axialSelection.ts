import { num } from './format.ts';
import type { Chain, FaceId } from './geometryEdit.ts';
import { readText } from './values.ts';
import { faceKey } from '../../contracts/picks.js';

export interface AxialFeature {
  id: string;
  dia?: number | null;
  depth?: number | null;
  faces?: FaceId[];
  opening?: {center?: number[]} | null;
}

export type AxialMode = 'faces' | 'sameDiameter' | 'diameterRange' | 'points' | 'all';
export const axialFacePick = 'axialFaces';
export const axialRimPick = 'axialRims';
export type AxialReference = 'segment' | 'hole';
export type AxialOrder = 'selection' | 'shortestDistance' | 'insideOut' | 'x' | 'y';
export interface AxialPoint {
  id: string;
  position: [number, number, number];
  bottomZ: number;
}
export interface AxialSettings {
  mode: AxialMode;
  range?: {min: number; max: number};
  points?: AxialPoint[];
  containment?: Chain[];
  exclude?: string[];
  toleranceMm?: number;
  sameDepth?: boolean;
  sameTop?: boolean;
  autoMerge?: boolean;
  checkOcclusions?: boolean;
  topReference?: AxialReference;
  bottomReference?: AxialReference;
  order?: AxialOrder;
  reverse?: boolean;
}

export interface AxialSite {
  id: string;
  feature?: string;
  faces: FaceId[];
  center: [number, number];
  diameter?: number;
  segmentTopZ?: number;
  segmentBottomZ?: number;
  holeTopZ?: number;
  holeBottomZ?: number;
  topZ: number;
  bottomZ: number;
}

/** Geometry lives here. The actual cut depth belongs to the planned heights. */
export function axialLevels(site: AxialSite): string[] {
  const span = (top: number, bottom: number) => `${num(top)} to ${num(bottom)}`;
  const selected = span(site.topZ, site.bottomZ);
  if (!site.feature) return [`Z ${selected}`];
  const levels = [`Mouth Z ${num(site.topZ)}`, `Base Z ${num(site.bottomZ)}`];
  const {segmentTopZ, segmentBottomZ, holeTopZ, holeBottomZ} = site;
  if (segmentTopZ == null || segmentBottomZ == null || holeTopZ == null || holeBottomZ == null) return levels;
  const segment = span(segmentTopZ, segmentBottomZ);
  const hole = span(holeTopZ, holeBottomZ);
  if (segment !== selected && segment !== hole) levels.push(`Segment ${segment}`);
  if (hole !== selected) levels.push(`Whole hole ${hole}`);
  return levels;
}

interface AxialCapabilities {
  modes: readonly AxialMode[];
  rimEdges?: boolean;
  conicalFaces?: boolean;
  bossFaces?: boolean;
  heightReferences?: boolean;
  scopeLabel?: string;
}

export function axialCapabilities(geometry: {roles?: readonly {id: string; inputs: readonly string[]}[]} | null | undefined): AxialCapabilities | undefined {
  const role = geometry?.roles?.find((role) => role.id === 'axial' && role.inputs.includes('axialSites'));
  const capability = role as AxialCapabilities | undefined;
  return Array.isArray(capability?.modes) ? capability : undefined;
}

export function axialSettings(targets: any, scopeFilter?: string): AxialSettings {
  return targets.axial ?? {mode:scopeFilter && targets.filter === scopeFilter ? 'all' : 'faces'};
}

export const axialSeedMode = (mode: AxialMode) => mode === 'faces' || mode === 'sameDiameter';
export const axialQueryMode = (mode: AxialMode) => mode === 'sameDiameter' || mode === 'diameterRange' || mode === 'all';

interface RimEdge {
  axialRim?: boolean;
  faces?: FaceId[];
}

interface RimTopology {
  faceOf: Map<FaceId, {shape?: string}>;
  owners: Map<FaceId, AxialFeature[]>;
}

export function axialRimWalls(ladder: RimTopology, edge: RimEdge, cones?: boolean) {
  if (!edge.axialRim) return [];
  return (edge.faces ?? []).flatMap((id) => {
    const shape = ladder.faceOf.get(id)?.shape;
    if (shape !== 'cylinder' && !(cones && shape === 'cone')) return [];
    const owners = (ladder.owners.get(id) ?? []).filter((owner) => owner.dia != null &&
      (shape === 'cone' || owner.faces?.some((member) => faceKey(member) === faceKey(id))));
    return owners.length ? [{id, owners}] : [];
  });
}

// Snap past an ineligible edge only when both edges identify the same
// hole. A nearby neighbor may be closer in screen space than the real rim.
export function axialRimsShareHole(ladder: RimTopology, nearest: RimEdge, edge: RimEdge, cones?: boolean) {
  const ids = (rim: RimEdge) => new Set(axialRimWalls(ladder, rim, cones).flatMap(({owners}) => owners.map(({id}) => id)));
  const nearestIds = ids(nearest), edgeIds = ids(edge);
  return nearestIds.size === 1 && edgeIds.size === 1 && [...edgeIds].every((id) => nearestIds.has(id));
}

// A circular shelf intersection can share a cylindrical hole face while
// lying midway along its wall. Rim picks must reach an end of the wall in
// the tool direction, including when that direction differs from setup Z.
export function axialRimAtWallEnd(points: number[][], wall: number[][], axis: number[]) {
  if (points.length < 2 || !wall.length) return false;
  const height = (p: number[]) => p[0] * axis[0] + p[1] * axis[1] + p[2] * axis[2];
  const level = height(points[0]);
  if (!points.every((p) => Math.abs(height(p) - level) <= 0.001)) return false;
  let low = Infinity, high = -Infinity;
  for (const vertex of wall) {
    const z = height(vertex);
    low = Math.min(low, z);
    high = Math.max(high, z);
  }
  return high > low && Math.min(Math.abs(level - low), Math.abs(level - high)) <= 0.025;
}

// Carry settings that still apply to the chosen selection.
export function withAxialSettings(targets: any, axial: AxialSettings) {
  const next = {...targets, axial:{...axial}};
  delete next.filter;
  if (!axialSeedMode(axial.mode)) {
    for (const key of ['features', 'faces', 'faceSetSizes', 'face_references', 'edges', 'edge_references', 'chains']) delete next[key];
  }
  if (axial.mode !== 'sameDiameter') {
    delete next.axial.sameDepth;
    delete next.axial.sameTop;
  }
  if (!axialQueryMode(axial.mode)) delete next.axial.exclude;
  if (axial.mode !== 'diameterRange') delete next.axial.range;
  if (axial.mode !== 'points') delete next.axial.points;
  else {
    delete next.axial.containment;
    delete next.axial.autoMerge;
    delete next.axial.topReference;
    delete next.axial.bottomReference;
  }
  return next;
}

export function axialFeatureRows(ids: string[], features: AxialFeature[] | undefined) {
  const byId = new Map(features?.map((feature) => [feature.id, feature]));
  return ids.map((id) => {
    const feature = byId.get(id);
    const center = feature?.opening?.center;
    const location = center?.length === 3 && center.every(Number.isFinite)
      ? center.map((value, i) => `${'XYZ'[i]} ${num(value, 2)}`).join(' · ')
      : '';
    return {
      id, location, faces:feature?.faces ?? [],
      missing:features !== undefined && !feature,
      diameter:feature?.dia != null ? `Ø${num(feature.dia, 2)} mm` : '',
      depth:feature?.depth != null ? `${num(feature.depth, 2)} mm deep` : '',
    };
  });
}

export function diameterRange(minimum: string, maximum: string) {
  const min = readText({type:'number'}, minimum);
  const max = readText({type:'number'}, maximum);
  return Number.isFinite(min) && Number.isFinite(max) && min >= 0 && max > 0 && min <= max ? {min, max} : null;
}

export function axialPoint(id: string, coordinates: string[]): AxialPoint | null {
  const [x, y, z, bottomZ] = coordinates.map((text) => readText({type:'number'}, text));
  return [x, y, z, bottomZ].every(Number.isFinite) && bottomZ < z ? {id, position:[x, y, z], bottomZ} : null;
}
