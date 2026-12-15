// What a toolpath's Geometry tab selects, as its kind declares it
// (schema.targets.geometry): which editor draws it, the main selection's
// name, the choice that needs no pick if the kind has one, and what a click
// in its features box takes. The editor names are the catalog's; each is
// one workflow in ui/GeometryWorkflows.tsx. No kind id is read here.
import { addChoices, type Caps, type Draft, type ItemKind } from './geometryEdit.ts';

export interface GeometrySpec {
  editor: string, label: string,
  axialSelection?: boolean,
  completeCylinders?: boolean,
  guideRoles?: string[],
  scope?: {id: string, label: string, filter?: string},
  featureMode?: string,
}

// The items each editor adds to its list, in its order; what the kind's
// caps do not take is left out. Holes are picked in the features box only;
// edges to break add chains and, where declared, the faces beside them.
interface Flow {items: ItemKind[], planarRims?: boolean, seats?: boolean, contourSide?: boolean}
const FLOWS = {
  area:{items:['chain', 'faces', 'faceContours'], planarRims:true},
  contour:{items:['chain', 'faces', 'faceContours'], planarRims:true, contourSide:true},
  trace:{items:['chain', 'faces', 'faceContours']},
  surface:{items:['faces', 'chain', 'faceContours']},
  rotary:{items:['chain', 'faces', 'faceContours']},
  swarf:{items:['faces', 'chain']},
  holes:{items:[]},
  chamfer:{items:['chain', 'faces', 'faceContours'], planarRims:true, seats:true},
} satisfies Record<string, Flow>;
export type EditorName = keyof typeof FLOWS;
export const flowOf = (editor: EditorName | null): Flow | null => editor ? FLOWS[editor] : null;

export function geometrySpec(t: any): GeometrySpec | null {
  const g = t?.geometry;
  return g && typeof g.editor === 'string' ? g : null;
}

// The editor a spec names, or null for one this workbench does not have.
export function editorOf(spec: GeometrySpec | null): EditorName | null {
  return spec && Object.hasOwn(FLOWS, spec.editor) ? spec.editor as EditorName : null;
}

export function addsOf(editor: EditorName | null, caps: Caps): ItemKind[] {
  const allowed = addChoices(caps);
  return flowOf(editor)?.items.filter((kind) => allowed.includes(kind)) ?? [];
}

// While picking, only the current item's button is pressed. At rest show
// the operator's selections, even when a reference no longer resolves.
// A planner-generated contour or feature pick never implies an edge pick.
export function itemChosen(kind: ItemKind, targets: any, draft: Draft | null) {
  if (draft) return draft.kind === kind;
  if (kind === 'faceContours') return Boolean(targets?.faceContours);
  return kind === 'faces' ? Boolean(targets?.faces?.length)
    : Boolean(targets?.chains?.length || typeof targets?.chainSource === 'string');
}

// Which of a selection's two choices reads as chosen: picking (picks made,
// or an item or the features box taking clicks) or the kind's no-pick
// scope. A draft has the scope only once it is chosen; a saved toolpath
// with no picks runs on it. Never both, and an unchosen draft has neither.
export function choiceState({draft, whole, explicit, inProgress, scope, saved}:
  {draft: boolean, whole: boolean, explicit: boolean, inProgress: boolean, scope: boolean, saved?: boolean}) {
  const pick = explicit || inProgress;
  return {pick, scope:scope && !pick && (saved ?? (!draft || whole))};
}

// Whether the kind takes anything picked on the part, so needs an editor.
export function takesPicks(t: any) {
  return Boolean(t?.featureKinds?.length || t?.faces?.length || t?.edges?.length || t?.chainKinds?.length);
}

// What a click in the features box takes, named as Fusion names its
// selection types, with the option that widens one click.
const MODES: Record<string, {label: string, same?: 'dia' | 'plane'}> = {
  holes:{label:'Holes', same:'dia'}, pockets:{label:'Pockets', same:'plane'}, edges:{label:'Edges'}, faces:{label:'Faces'},
};

// The modes the features box offers: the spec's own first, then Pockets
// where an edge pick can also take the kind's features.
export function featureModes(spec: GeometrySpec | null, t: any): string[] {
  const first = spec?.featureMode;
  if (!first || !Object.hasOwn(MODES, first)) return [];
  return [first, ...(first === 'edges' && t?.featureKinds?.length ? ['pockets'] : [])];
}

export const modeLabel = (mode: string) => MODES[mode]?.label ?? mode;
export const modeWidens = (mode: string | null) => (mode && MODES[mode]?.same) || null;

// The mode in use: the one chosen for this toolpath if it still offers it,
// else its first.
export function currentMode(modes: string[], chosen: string | null | undefined) {
  return chosen && modes.includes(chosen) ? chosen : modes[0] ?? null;
}
