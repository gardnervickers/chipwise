import { num } from './format.ts';
import type { Chain, FaceId } from './geometryEdit.ts';
import { readText } from './values.ts';

export interface AxialFeature {
  id: string;
  dia?: number | null;
  depth?: number | null;
  faces?: FaceId[];
  opening?: {center?: number[]} | null;
}

export type AxialMode = 'faces' | 'sameDiameter' | 'diameterRange' | 'points';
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

// A new selection keeps settings that consume its geometry. Method-owned
// inputs are cleared so changing methods cannot reuse a hidden selection.
export function withAxialSettings(targets: any, axial: AxialSettings) {
  const next = {...targets, axial:{...axial}};
  delete next.filter;
  if (axial.mode !== 'faces' && axial.mode !== 'sameDiameter') {
    for (const key of ['features', 'faces', 'faceSetSizes', 'face_references']) delete next[key];
  }
  if (axial.mode !== 'sameDiameter') {
    delete next.axial.sameDepth;
    delete next.axial.sameTop;
  }
  if (axial.mode !== 'sameDiameter' && axial.mode !== 'diameterRange') delete next.axial.exclude;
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
