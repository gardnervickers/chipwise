// Render and edit the geometry roles published by the CAM host.
import type { Draft, ItemKind } from './geometryEdit.ts';
import { stateOf } from '../../contracts/fields.js';

type FeatureMode = 'holes' | 'pockets' | 'edges';

export interface GeometryRole {
  id: string;
  label: string;
  inputs: string[];
  purpose?: 'surface' | 'floor' | 'profile' | 'rotaryBand' | 'rotaryFinish' | 'flank' | 'guidedSurface' | 'wrappedFloor' | 'traceGuide' | 'slotGuide';
  min: number;
  max?: number;
  maxFacesWithChains?: number;
  floorRadiusToleranceMm?: number;
  ordered: boolean;
  actions?: string[];
  membership?: 'modelFaces' | 'resolvedFaces' | 'resolvedGroups';
  adjustment?: string;
  requires?: string[];
  featureModes?: FeatureMode[];
  faceCompletion?: 'seat' | 'cylinder' | 'wrappedEnds';
  planarRims?: boolean;
  contourSide?: boolean;
  chainKinds?: string[];
  chainExtensions?: boolean;
  chainPlacement?: boolean;
  chainClosures?: string[];
}

export interface GeometrySpec {
  label: string;
  absence: 'scope' | 'required' | 'settings';
  parallelLimits?: boolean;
  scope?: {id: string, label: string, filter?: string};
  roles: GeometryRole[];
  alternatives?: string[][];
}

export function geometrySpec(targets: any): GeometrySpec | null {
  const geometry = targets?.geometry;
  return geometry && Array.isArray(geometry.roles) ? geometry : null;
}

export const addChoices = (role: GeometryRole | undefined): ItemKind[] =>
  role?.inputs.filter((input): input is ItemKind => input === 'faces' || input === 'chain' || input === 'faceContours') ?? [];

// A picked patch can be the contact surface, the wall to profile, or
// just a reference for the span of rotary passes. Use the same meaning
// on the button, under the cursor, and once the selection has been saved.
export function selectionMeaning(role: GeometryRole | undefined, params: any) {
  const purpose = role?.purpose;
  if (purpose === 'traceGuide' && stateOf(params?.depthFrom).value === 'surface') {
    return {purpose, name:'Receiver', heading:'Projected trace', action:'Receive the mark', boundary:'Trace the guide', band:false, boundaryProblem:null};
  }
  if (purpose === 'rotaryFinish' && stateOf(params?.rotaryExtent).value === 'sector') {
    return {purpose, name:'Cylinder', heading:'Outside cylinder', action:'Finish sector', boundary:undefined, band:false,
      boundaryProblem:'An angular sector needs one uninterrupted cylinder without a separate boundary.'};
  }
  const clips = purpose === 'rotaryFinish' && stateOf(params?.rotaryLayout).value === 'along'
    && stateOf(params?.linking).value === 'zigzag';
  const band = purpose === 'rotaryBand' || purpose === 'rotaryFinish' && !clips;
  const name = band ? 'Band reference' : purpose === 'profile' || purpose === 'flank' ? 'Wall'
    : purpose === 'floor' || purpose === 'wrappedFloor' ? 'Floor'
    : purpose === 'surface' || purpose === 'guidedSurface' || clips ? 'Surface' : undefined;
  const boundary = purpose === 'surface' ? 'Tool inside outline' : purpose === 'floor' ? 'Floor outlines'
    : purpose === 'profile' ? 'Follow contour' : undefined;
  const action = band ? 'Set band limits' : purpose === 'profile' ? 'Profile wall'
    : purpose === 'flank' ? 'Follow wall' : purpose === 'floor' ? 'Finish floor'
    : purpose === 'wrappedFloor' ? 'Wrap pocket' : name ? 'Finish surface' : undefined;
  const heading = clips ? 'Surfaces to finish' : role?.label;
  const boundaryProblem = purpose === 'rotaryFinish' && !clips
    ? 'A boundary requires Along the axis and Zig-zag.' : null;
  return {purpose, name, heading, action, boundary, band, boundaryProblem};
}

export function selectionWord(role: GeometryRole | undefined, params: any, kind: ItemKind, fallback: string) {
  const {action, boundary} = selectionMeaning(role, params);
  if (kind === 'faces') return action ?? fallback;
  if (kind === 'faceContours') return role?.purpose === 'surface' ? 'Limit by face outlines'
    : role?.purpose === 'floor' ? 'Use floor outlines' : 'Follow face outlines';
  return boundary ?? fallback;
}

// Describe the selectable shape on the button. The primary and boundary
// roles of one operation need not accept the same shapes.
export function itemLabel(role: GeometryRole, kind: ItemKind) {
  if (kind === 'faces' && role.purpose === 'profile') return 'Wall faces';
  if (kind === 'faces' && role.purpose === 'floor') return 'Floor faces';
  if (kind === 'faces') return 'Faces';
  if (kind === 'faceContours') return 'Face Contours';
  if (role.chainKinds?.length === 1) {
    if (role.chainKinds[0] === 'closed') return 'Closed contour';
    if (role.chainKinds[0] === 'open') return 'Open chain';
  }
  return role.featureModes?.includes('edges') ? 'Chains' : 'Edges';
}

// While picking, only the current item's button is pressed. At rest show
// the authored selections, even when a reference no longer resolves.
export function itemChosen(kind: ItemKind, targets: any, draft: Draft | null) {
  if (draft) return draft.kind === kind;
  if (kind === 'faceContours') return Boolean(targets?.faceContours);
  return kind === 'faces' ? Boolean(targets?.faces?.length)
    : Boolean(targets?.chains?.length || typeof targets?.chainSource === 'string');
}

export function choiceState({explicit, inProgress, scope}: {explicit: boolean, inProgress: boolean, scope: boolean}) {
  const pick = explicit || inProgress;
  return {pick, scope:scope && !pick};
}

const MODES: Record<FeatureMode, {label: string, same?: 'dia' | 'plane'}> = {
  holes:{label:'Holes', same:'dia'}, pockets:{label:'Pockets', same:'plane'}, edges:{label:'Edges'},
};

export function featureModes(spec: GeometrySpec | null): FeatureMode[] {
  return spec?.roles.find((role) => role.id === 'primary')?.featureModes?.filter((mode) => Object.hasOwn(MODES, mode)) ?? [];
}

export const modeLabel = (mode: string) => MODES[mode as FeatureMode]?.label ?? mode;
export const modeWidens = (mode: string | null) => (mode && MODES[mode as FeatureMode]?.same) || null;

// Keep the chosen pick mode while the role offers it.
export function currentMode(modes: string[], chosen: string | null | undefined) {
  return chosen && modes.includes(chosen) ? chosen : modes[0] ?? null;
}
