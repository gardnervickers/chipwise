// What a toolpath cuts as the Geometry tab lists it: face sets and edge
// chains, and the one item being picked. The host keeps face sets as runs
// of its face list (`faceSetSizes`, contracts/picks.js). Pure, so node tests
// drive every transition; ui/GeometryEditor.tsx draws it and the app does
// the picking, saving and drawing on the part.
import { hasChainSource, missingEdges, overrideChains } from '../../contracts/chains.js';
import type { GeometryRole } from './geometryFlow.ts';
import { faceKey as keyOf, faceSetsOf, withFaceSets } from '../../contracts/picks.js';

export type FaceId = string | number;
// Where the tool runs against a chain, where the host offers it: `inside`
// is inside a closed chain or left of an open one along its travel,
// `outside` outside or right, `on` centred. `offset` is in mm: positive
// toward the chosen side, negative toward the chain; centred, positive is
// outside a closed chain and left of an open one.
export type Side = 'inside' | 'outside' | 'on';
export interface Chain {edges: string[], closed: boolean, reversed?: boolean, waypoints?: string[], flipSide?: boolean, startExtension?: number, endExtension?: number, side?: Side, offset?: number}
export type ItemKind = 'faces' | 'chain' | 'faceContours';
export type LoopFilter = 'all' | 'outer' | 'inner';
export const loopLabels: Record<LoopFilter, string> = {all:'All loops', outer:'Outer loops', inner:'Inner loops'};
interface FaceContours {faces: FaceId[], loops: LoopFilter}
export function faceContourEdges(face: {wires?: string[][], outerWireCount?: number | null}, loops: LoopFilter): string[] | null {
  const {wires, outerWireCount} = face;
  if (!wires?.length) return null;
  if (loops === 'all') return wires.flat();
  if (!outerWireCount || outerWireCount > wires.length) return null;
  return (loops === 'outer' ? wires.slice(0, outerWireCount) : wires.slice(outerWireCount)).flat();
}
export type ExtensionKey = 'startExtension' | 'endExtension';

// What the host takes for this toolpath, read from its schema targets.
export interface Caps {faces: boolean, chains: string[], extensions: boolean, closures: string[], placement: boolean, contourSide?: boolean, faceContours?: boolean}
export function capsOf(primary: GeometryRole | undefined, chain: GeometryRole | undefined): Caps {
  return {
    faces:primary?.inputs.includes('faces') ?? false,
    chains:chain?.chainKinds ?? [],
    extensions:chain?.chainExtensions === true,
    closures:chain?.chainClosures ?? [],
    placement:chain?.chainPlacement === true,
    contourSide:chain?.contourSide === true,
    faceContours:primary?.inputs.includes('faceContours') ?? false,
  };
}

export const takesChain = (caps: Caps, chain: Chain) => caps.chains.includes(chain.closed ? 'closed' : 'open');
// An area loop bounds material; only a followed or open chain has a direction.
export const directed = (caps: Caps, chain: Chain) => !chain.closed || !caps.closures.length;
const extended = (chain: Chain) => Boolean(chain.startExtension || chain.endExtension);
const placed = (chain: Pick<Chain, 'side' | 'offset' | 'flipSide'>) => chain.side != null || chain.offset != null || Boolean(chain.flipSide);
// Unsupported placement must be cleared before the chain can be applied.
export const misplaced = (caps: Caps, chain: Chain) => placed(chain) && !caps.placement;
const SIDES: Side[] = ['inside', 'outside', 'on'];

// Only an authored chain, linked route or face-loop recipe adds an editable row.
export type Origin = 'own' | 'linked' | 'faceContours' | null;
export interface Items {faceSets: FaceId[][], chains: Chain[], origin: Origin, link: string | null, faceContours?: FaceContours, maxFacesWithChains?: number}

export interface Known {faces?: Set<string> | null, edges?: Set<string> | null}

// A face as the host reads it: 3, "3" and "face-3" are one face.
export const faceKey = (id: FaceId): string => keyOf(id);
const keys = (ids: Iterable<FaceId>) => new Set([...ids].map(faceKey));

// Faces as the model spells them (its features' and view's ids), so a face
// the host lists as 5 lights the model's "face-5". Faces the model lacks
// keep their own spelling.
export function asModel(ids: Iterable<FaceId>, model: Iterable<FaceId>): FaceId[] {
  const spelled = new Map([...model].map((id) => [faceKey(id), id]));
  return [...ids].map((id) => spelled.get(faceKey(id)) ?? id);
}

// The items as the host holds them: its face sets (runs of `faceSetSizes`,
// contracts/picks.js faceSetsOf) and its chains.
export function itemsOf(targets: any, resolved: Chain[] | null | undefined, maxFacesWithChains?: number): Items {
  const t = targets ?? {};
  const link = t.chainSource ?? null;
  const chains: Chain[] = t.chains ?? (link || t.faceContours ? resolved ?? [] : []);
  if (t.faceContours) return {faceSets:faceSetsOf(t), chains, origin:'faceContours', link, faceContours:t.faceContours};
  const origin: Origin = link ? 'linked' : chains.length ? 'own' : null;
  const items: Items = {faceSets:faceSetsOf(t), chains, origin, link};
  if (maxFacesWithChains != null) items.maxFacesWithChains = maxFacesWithChains;
  return items;
}

// The rows of the list, in order, with what each has lost from the model.
export interface Row {kind: ItemKind, index: number, faces?: FaceId[], chain?: Chain, loops?: LoopFilter, missing: number}
export function rowsOf(items: Items, known: Known = {}): Row[] {
  const present = known.faces && keys(known.faces);
  const lostFaces = (set: FaceId[]) => present ? set.filter((id) => !present.has(faceKey(id))).length : 0;
  return [
    ...items.faceSets.map((faces, index) => ({kind:'faces' as const, index, faces, missing:lostFaces(faces)})),
    ...(items.faceContours ? [{kind:'faceContours' as const, index:0, ...items.faceContours, missing:lostFaces(items.faceContours.faces)}] : []),
    ...(items.faceContours ? [] : items.chains.map((chain, index) => ({kind:'chain' as const, index, chain, missing:missingEdges(chain, known.edges ?? null)}))),
  ];
}

const plural = (n: number, one: string) => `${n} ${one}${n === 1 ? '' : 's'}`;
const signed = (v: number) => `${v > 0 ? '+' : ''}${v} mm`;

// The words for a chain's placement: its side choices as this chain's shape
// names them, and its offset's label and which way plus goes. No side, no
// direction: the offset's sign is not read without one.
export function placementWords(chain: Chain) {
  const sides: [Side, string][] = chain.closed ? [['inside', 'Inside'], ['outside', 'Outside'], ['on', 'Center']] : [['inside', 'Left'], ['outside', 'Right'], ['on', 'Center']];
  const effectiveSide = chain.flipSide && chain.side !== 'on' && chain.side != null
    ? chain.side === 'inside' ? 'outside' : 'inside' : chain.side;
  const side = sides.find(([value]) => value === effectiveSide)?.[1] ?? null;
  const plus = chain.side === 'on' ? chain.closed ? 'outside' : 'left' : side?.toLowerCase() ?? null;
  return {sides, side, effectiveSide, offsetLabel:chain.side === 'on' ? 'Centerline offset' : 'Chain offset', plus:plus && `+ ${plus}`};
}

// What a row says: its shape and count, then what is set on it (direction,
// extensions, side and offset) as a second line that may wrap.
export function rowParts(row: Pick<Row, 'kind' | 'faces' | 'chain' | 'loops'>, caps: Caps, joined: boolean): {main: string, detail: string[]} {
  if (row.kind === 'faces') return {main:plural(row.faces!.length, 'face'), detail:[]};
  if (row.kind === 'faceContours') return {main:'Face Contours', detail:[loopLabels[row.loops!], plural(row.faces!.length, 'face')]};
  const c = row.chain!;
  const shape = c.closed ? 'Closed chain' : joined ? 'Chain closed by a line' : 'Open chain';
  const {side} = placementWords(c);
  const detail = [c.reversed && directed(caps, c) && 'reversed', !c.closed && extended(c) && 'extended',
    c.flipSide && 'side flipped',
    side?.toLowerCase(), c.offset != null && `offset ${signed(c.offset)}`].filter(Boolean) as string[];
  return {main:`${shape} · ${plural(c.edges.length, 'edge')}`, detail};
}

export function rowLabel(row: Row, caps: Caps, joined: boolean) {
  const {main, detail} = rowParts(row, caps, joined);
  return [main, ...detail].join(' · ');
}

// ---------- reversing ----------

// The same chain run the other way, every end and side where it was. An
// open chain's start and end swap, so its extensions swap, left becomes
// right, and a centred offset (plus is left) changes sign. A closed chain's
// inside, outside and centred offset (plus is outside) do not depend on its
// direction. With no side the offset's sign means nothing known, so it stays.
export function reversedChain(chain: Chain): Chain {
  const next: Chain = {...chain, reversed:!chain.reversed};
  if (chain.closed) return next;
  delete next.startExtension;
  delete next.endExtension;
  if (chain.endExtension != null) next.startExtension = chain.endExtension;
  if (chain.startExtension != null) next.endExtension = chain.startExtension;
  if (chain.side === 'inside' || chain.side === 'outside') next.side = chain.side === 'inside' ? 'outside' : 'inside';
  else if (chain.side === 'on' && chain.offset != null) next.offset = chain.offset === 0 ? chain.offset : -chain.offset;
  return next;
}

export function flipChainSide(chain: Chain): Chain {
  const next = {...chain};
  if (chain.side === 'on') return next;
  if (chain.flipSide) delete next.flipSide;
  else next.flipSide = true;
  return next;
}

// ---------- the draft ----------

// One item being picked: a new one (index null) or a saved one, kept as it
// was when the edit began so applying never overwrites a changed item.
// `steps` are the picks to go back through and `redo` the picks undone, to
// go forward through, latest last. Both are the draft's own: the job's
// history sees only the item added or saved.
type ChainSettings = Pick<Chain, 'closed' | 'side' | 'offset' | 'flipSide' | 'startExtension' | 'endExtension'>;
export interface Step {alignment?:Draft['alignment'], kind: ItemKind, faces: FaceId[], chain: Chain | null, emptyChainSettings?: ChainSettings, restorePlacement?: boolean}
export const contourPickLabels = {closed:'Closed chain', open:'Open chain', single:'Single edge'} as const;
export type ContourPick = keyof typeof contourPickLabels;

export interface Draft {
  contourPick?: ContourPick,
  openClosure?: string,
  kind: ItemKind, index: number | null, base: string | null,
  faces: FaceId[], chain: Chain | null, steps: Step[], redo: Step[],
  emptyChainSettings?: ChainSettings,
  message?: string,
  alignment?: {face:FaceId, revision:number, replace:boolean},
  loops?: LoopFilter,
  fromFaceContours?: boolean,
  boundary?: {base:string, max:number, retained:number, origin:Origin},
  wallPicking?: boolean,
  wallFloor?: string,
}
export interface Editor {draft: Draft | null, hideSaved: boolean, paused?: boolean}
export const idleEditor: Editor = {draft:null, hideSaved:false};

// A mode change can start another kind of pick while there is nothing to lose.
export function emptyContourPick(draft: Draft | null) {
  return Boolean(draft?.contourPick && draft.kind === 'chain' && draft.index == null && !draft.chain
    && !draft.steps.length && !draft.redo.length && !draft.wallFloor);
}

// Where a boundary can only limit a subset of faces, a change of
// selection can replace another input. Capture both sides of the edit.
const boundaryBase = (items: Items) => JSON.stringify([items.faceSets, items.chains, items.link, items.maxFacesWithChains]);
export function replacesFaces(items: Items) {
  return items.maxFacesWithChains != null && keys(items.faceSets.flat()).size > items.maxFacesWithChains;
}

function replacesBoundary(draft: Draft) {
  const b = draft.boundary;
  return draft.kind === 'faces' && b?.origin && b.retained + draft.faces.length > b.max;
}

// A repair starts from what the model still has: a face set keeps its
// present faces, a chain with lost edges starts over. What was lost leaves
// only when the draft is applied.
export function startDraft(items: Items, kind: ItemKind, index: number | null = null, known: Known = {}): Draft {
  const empty: Draft = {kind, index:null, base:null, faces:[], chain:null, steps:[], redo:[]};
  if (kind === 'faceContours') {
    const recipe = items.faceContours;
    if (!recipe) return {...empty, loops:'all'};
    const present = known.faces && keys(known.faces);
    const faces = present ? recipe.faces.filter((id) => present.has(faceKey(id))) : [...recipe.faces];
    return {...empty, index:0, base:JSON.stringify(recipe), faces, loops:recipe.loops};
  }
  // A saved face recipe owns the resolved contours. Start a separate
  // replacement without dropping the recipe or editing its derived edges.
  if (index == null && items.faceContours)
    return {...empty, index:0, base:JSON.stringify(items.faceContours), fromFaceContours:true};
  if (items.maxFacesWithChains != null) {
    const retained = items.faceSets.filter((_, i) => kind !== 'faces' || i !== index).flat();
    empty.boundary = {base:boundaryBase(items), max:items.maxFacesWithChains, retained:keys(retained).size, origin:items.origin};
  }
  if (index == null) return empty;
  if (kind === 'faces') {
    const set = items.faceSets[index];
    if (!set) return empty;
    const present = known.faces && keys(known.faces);
    return {...empty, index, base:JSON.stringify(set), faces:present ? set.filter((id) => present.has(faceKey(id))) : [...set]};
  }
  const chain = items.chains[index];
  if (!chain) return empty;
  const existing = {...empty, index, base:JSON.stringify(chain)};
  return missingEdges(chain, known.edges ?? null)
    ? {...existing, emptyChainSettings:chainSettings(chain)} : {...existing, chain:{...chain}};
}

// An empty chain can retain choices, without carrying the old route's
// direction, edges or waypoints into a new pick.
function chainSettings({closed, side, offset, flipSide, startExtension, endExtension}: Chain): ChainSettings {
  return {closed, side, offset, flipSide, startExtension, endExtension};
}

// The new path keeps the draft's choices. The path's own fields (edges,
// closure, direction) are the planner's; it keeps the current travel, so
// ends and left and right stay put. Closed, a chain has no ends to extend;
// opening or closing it changes what its side and offset mean, so they go.
function onPath(path: Chain, from: Chain | null): {chain: Chain, cleared: boolean} {
  const chain: Chain = {...from} as Chain;
  // A field the path leaves unset does not unset the draft's.
  for (const [key, value] of Object.entries(path)) if (value !== undefined) (chain as any)[key] = value;
  if (chain.waypoints) {
    const pins = chain.waypoints.filter(id => chain.edges.includes(id));
    if (pins.length) chain.waypoints = pins;
    else delete chain.waypoints;
  }
  if (chain.closed) { delete chain.startExtension; delete chain.endExtension; }
  const cleared = Boolean(from && from.closed !== chain.closed && placed(from));
  if (cleared) { delete chain.side; delete chain.offset; delete chain.flipSide; }
  return {chain, cleared};
}

const CLEARED = (closed: boolean) => `Side and offset cleared: the chain is now ${closed ? 'closed' : 'open'}.`;

const current = (draft: Draft, restorePlacement?: boolean): Step => ({kind:draft.kind, faces:draft.faces, chain:draft.chain,
  emptyChainSettings:draft.emptyChainSettings,
  ...(draft.alignment && {alignment:draft.alignment}),
  ...(restorePlacement ? {restorePlacement} : {})});

// A proposed floor is a pick, even though accepting it requires a
// separate tool-direction edit. Its face stays distinct from saved faces.
export function proposeFloor(draft: Draft, alignment: NonNullable<Draft['alignment']>): Draft {
  return {...draft, steps:[...draft.steps, current(draft)], redo:[], alignment, message:undefined};
}

// A new pick: the picks undone before it can no longer be redone.
function stepped(draft: Draft, faces: FaceId[], path: Chain | null, restorePlacement?: boolean): Draft {
  const steps = [...draft.steps, current(draft, restorePlacement)];
  if (!path) return {...draft, faces, chain:null, steps, redo:[], message:undefined, alignment:undefined,
    emptyChainSettings:draft.chain ? chainSettings(draft.chain) : draft.emptyChainSettings};
  const {chain, cleared} = onPath(path, draft.chain);
  return {...draft, faces, chain, steps, redo:[], emptyChainSettings:undefined, message:cleared ? CLEARED(chain.closed) : undefined};
}

// What other items hold, so a pick cannot take it twice.
export function heldFaces(items: Items, draft: Draft | null) {
  if (draft?.kind === 'faceContours') return new Set<string>();
  return keys(items.faceSets.flatMap((set, i) => draft?.kind === 'faces' && draft.index === i ? [] : set));
}
export function heldEdges(items: Items, draft: Draft | null) {
  if (draft?.fromFaceContours && items.faceContours) return new Set<string>();
  return new Set(items.chains.flatMap((c, i) => draft?.kind === 'chain' && draft.index === i ? [] : c.edges));
}

interface GrooveFace {wrappedEnds?: {diameter: number, faces: FaceId[]}}
export interface WrappedEnds {diameter: number, missing: FaceId[], selected: FaceId[]}

export function wrappedExtent({missing}: WrappedEnds) {
  return ['Floor and both rounded ends', '1 rounded end missing', 'Cylindrical floor only · 2 ends excluded'][missing.length];
}

// The native matcher owns the geometry. Only offer to change a single
// whole face set, and only when every pick belongs to the same groove.
export function wrappedEnds(items: Items, draft: Draft | null,
  faces: Map<FaceId, GrooveFace>, allowed: (face: GrooveFace) => boolean): WrappedEnds | undefined {
  if (draft && draft.kind !== 'faces') return;
  // During an explicit replacement the operator can select the full
  // floor and ends in one draft. Never extend a saved boundary silently.
  const replacing = draft?.fromFaceContours || draft?.boundary?.max === 1 && !draft.boundary.retained;
  if (items.origin && !replacing) return;
  if (items.faceSets.length !== (draft?.index === null || draft?.fromFaceContours ? 0 : 1)) return;
  const picks = draft?.faces ?? items.faceSets[0];
  if (!picks.length || picks.length > 3) return;
  const ids = asModel(picks, faces.keys());
  const floor = ids.find(id => faces.get(id)?.wrappedEnds);
  if (floor == null) return;
  const {diameter, faces: ends} = faces.get(floor)!.wrappedEnds!;
  if (ends.length !== 2 || new Set([floor, ...ends]).size !== 3 || !Number.isFinite(diameter) || diameter <= 0
    || !ends.every(id => faces.has(id) && allowed(faces.get(id)!)) || new Set(ids).size !== ids.length
    || !ids.every(id => id === floor || ends.includes(id))) return;
  return {diameter, missing:ends.filter(id => !ids.includes(id)), selected:ends.filter(id => ids.includes(id))};
}

type Sector = {group:number, degrees:number};
interface SeatFace {seat?: Sector, cylinder?: Sector}
export interface SeatCompletion {extra: FaceId[], spans: number[], cylinders?: boolean}

// The caller has a proper sector. Rounding must never advertise a full
// turn when even a narrow strip remains outside the selection.
export function sectorAngle(degrees: number) {
  const angle = Math.round(degrees * 10) / 10;
  return angle <= 0 ? '<0.1°' : angle >= 360 ? '>359.9°' : `${angle}°`;
}

// Only a picked patch invites completing its ring. Count patches already
// held in other rows, and never offer part of a remaining group.
export function seatCompletion(selected: FaceId[], held: Set<string>, faces: Map<FaceId, SeatFace>,
  allowed: (face: SeatFace) => boolean, field: keyof SeatFace): SeatCompletion | undefined {
  const groups = new Map<number, {degrees:number, extra:FaceId[], blocked:boolean}>();
  for (const id of asModel(selected, faces.keys())) {
    const seat = faces.get(id)?.[field];
    if (seat) groups.set(seat.group, {degrees:0, extra:[], blocked:false});
  }
  if (!groups.size) return;
  const picked = keys(selected);
  for (const [id, face] of faces) {
    const sector = face[field];
    if (!sector) continue;
    const group = groups.get(sector.group);
    if (!group) continue;
    if (picked.has(faceKey(id)) || held.has(faceKey(id))) group.degrees += sector.degrees;
    else if (allowed(face)) group.extra.push(id);
    else group.blocked = true;
  }
  const remaining = [...groups.values()].filter((g) => !g.blocked && g.extra.length);
  if (remaining.length) return {extra:remaining.flatMap((g) => g.extra), spans:remaining.map((g) => g.degrees),
    ...(field === 'cylinder' ? {cylinders:true} : {})};
}

// The server describes analytic planes in the setup frame. Compare the
// separation of their points along each outward normal, independent of
// the setup origin or tool direction. STEP analysis rounds centroids to
// six decimal places (mm) and unit normal components to nine.
interface FaceSupport {shape?: string, normal?: number[] | null, planePoint?: number[] | null}
function planeOf(face: FaceSupport) {
  const {normal, planePoint} = face;
  if (face.shape !== 'plane' || normal?.length !== 3 || !normal.every(Number.isFinite)
    || planePoint?.length !== 3 || !planePoint.every(Number.isFinite)) return null;
  if (Math.abs(Math.hypot(...normal) - 1) > 2e-9) return null;
  return {normal, point:planePoint};
}

// Compare only to the original selection. Never grow transitively through
// matches that could each be a little farther away.
export function coplanarWith(selected: FaceSupport[]) {
  const planes = selected.map(planeOf).filter((p) => p != null);
  return (face: FaceSupport) => {
    const q = planeOf(face);
    if (!q) return false;
    return planes.some((p) => {
      const [a, b] = [p.normal, q.normal];
      if (Math.hypot(a[0]-b[0], a[1]-b[1], a[2]-b[2]) > 2e-9) return false;
      const x = p.point[0] - q.point[0], y = p.point[1] - q.point[1], z = p.point[2] - q.point[2];
      return Math.abs(x*a[0] + y*a[1] + z*a[2]) <= 2e-6 && Math.abs(x*b[0] + y*b[1] + z*b[2]) <= 2e-6;
    });
  };
}

// A click's faces leave the draft when all are in it, else join it. Faces
// another set holds (heldFaces: keys) are refused (null), as is an empty click.
export function pickFaces(draft: Draft, ids: FaceId[], held: Set<string>): Draft | null {
  const have = keys(draft.faces);
  const add = ids.map(faceKey);
  if (!add.length) return null;
  if (add.every((id) => have.has(id))) return stepped(draft, draft.faces.filter((id) => !add.includes(faceKey(id))), draft.chain);
  if (add.some((id) => !have.has(id) && held.has(id))) return null;
  const fresh = ids.filter((id, i) => !have.has(add[i]) && add.indexOf(add[i]) === i);
  return stepped(draft, [...draft.faces, ...fresh], draft.chain);
}

// The chain a pick planned (null when the pick took the last edge away).
export function pickChain(draft: Draft, chain: Chain | null, caps?: Caps): Draft {
  const prior = draft.emptyChainSettings;
  if (!chain || !prior) return stepped(draft, draft.faces, chain);
  if (prior.closed !== chain.closed) {
    const next = stepped(draft, draft.faces, chain);
    return placed(prior) ? {...next, message:CLEARED(chain.closed)} : next;
  }
  const retained: Partial<ChainSettings> = {};
  if (!caps || takesChain(caps, chain)) {
    if (caps?.placement !== false) {
      if (prior.side != null) retained.side = prior.side;
      if (prior.offset != null) retained.offset = prior.offset;
      if (prior.flipSide) retained.flipSide = true;
    }
    if (!chain.closed && caps?.extensions !== false) {
      if (prior.startExtension != null) retained.startExtension = prior.startExtension;
      if (prior.endExtension != null) retained.endExtension = prior.endExtension;
    }
  }
  return stepped(draft, draft.faces, {...retained, ...chain});
}

// Convert only on request. Keep the face recipe's base and loop filter so
// Undo can return to the exact pick and a stale replacement can be refused.
export function pickWallRun(draft: Draft, chain: Chain): Draft {
  if (chain.closed) return draft;
  if (draft.kind === 'faceContours' && draft.faces.length === 1) {
    return {...stepped(draft, [], chain), kind:'chain', fromFaceContours:true};
  }
  if (draft.kind !== 'chain' || !draft.wallPicking || draft.chain?.closed
    || draft.chain?.edges.some(id => !chain.edges.includes(id))) return draft;
  const next = stepped(draft, [], chain, true);
  delete next.chain!.flipSide;
  return {...next, wallPicking:false, wallFloor:undefined};
}

// The closing route offered for an open draft.
export function closeDraft(draft: Draft, closing: Chain): Draft | null {
  if (!draft.chain || draft.chain.closed || !closing?.closed) return null;
  return stepped(draft, draft.faces, {...closing, reversed:closing.reversed ?? draft.chain.reversed});
}

// The picks as of a step, back or forward. Choices are not picks: those
// made since stay while the chain keeps its shape; across opening or
// closing, the step's own choices come back.
function restore(draft: Draft, step: Step): Step {
  const now = draft.chain, then = step.chain;
  const chain = !step.restorePlacement && then && now && now.closed === then.closed
    ? onPath({edges:then.edges, closed:then.closed, reversed:then.reversed,
      waypoints:then.waypoints ?? (now.waypoints && [])}, now).chain : then;
  return {kind:step.kind, faces:step.faces, chain, emptyChainSettings:step.emptyChainSettings, alignment:step.alignment};
}

// Back one pick, kept to redo.
export function undoPick(draft: Draft): Draft {
  const step = draft.steps.at(-1);
  if (!step) return draft;
  return {...draft, ...restore(draft, step), steps:draft.steps.slice(0, -1), redo:[...draft.redo, current(draft, step.restorePlacement)],
    wallPicking:false, wallFloor:undefined, message:undefined};
}

// Forward one undone pick, until a new pick drops them.
export function redoPick(draft: Draft): Draft {
  const step = draft.redo.at(-1);
  if (!step) return draft;
  return {...draft, ...restore(draft, step), steps:[...draft.steps, current(draft, step.restorePlacement)],
    redo:draft.redo.slice(0, -1), wallPicking:false, wallFloor:undefined, message:undefined};
}

// Reversing turns every step back and forward too, so undoing or redoing
// a pick keeps the direction chosen.
export function reverseDraft(draft: Draft): Draft {
  if (!draft.chain) return draft;
  const turn = (s: Step) => ({...s, chain:s.chain && reversedChain(s.chain)});
  return {...draft, chain:reversedChain(draft.chain), steps:draft.steps.map(turn), redo:draft.redo.map(turn), message:undefined};
}

export function flipDraftSide(draft: Draft): Draft {
  if (!draft.chain) return draft;
  const flip = (s: Step) => ({...s, chain:s.chain && flipChainSide(s.chain)});
  return {...draft, chain:flipChainSide(draft.chain), steps:draft.steps.map(flip), redo:draft.redo.map(flip), message:undefined};
}

// A typed extension: a finite, nonnegative length in mm on an open chain.
// Anything else is refused (null); an empty box clears it.
export function extendDraft(draft: Draft, key: ExtensionKey, text: string): Draft | null {
  const typed = String(text).replace(',', '.').trim();
  const value = Number(typed);
  if (!draft.chain || draft.chain.closed || typed && (!Number.isFinite(value) || value < 0)) return null;
  const chain = {...draft.chain};
  if (typed) chain[key] = value;
  else delete chain[key];
  return {...draft, chain, message:undefined};
}

// The side chosen inline; null clears it.
export function placeDraft(draft: Draft, side: Side | null): Draft | null {
  if (!draft.chain || side != null && !SIDES.includes(side)) return null;
  const chain = {...draft.chain};
  if (side) chain.side = side;
  else delete chain.side;
  delete chain.flipSide;
  return {...draft, chain, message:undefined};
}

// Side and offset both cleared: the way back for a chain that has one the
// toolpath cannot take.
export function clearPlacement(draft: Draft): Draft {
  if (!draft.chain || !placed(draft.chain)) return draft;
  const chain = {...draft.chain};
  delete chain.side;
  delete chain.offset;
  delete chain.flipSide;
  return {...draft, chain, message:undefined};
}

// A typed signed offset in mm; an empty box clears it. Zero is kept as typed.
export function offsetDraft(draft: Draft, text: string): Draft | null {
  const typed = String(text).replace(',', '.').trim();
  const value = Number(typed);
  if (!draft.chain || typed && !Number.isFinite(value)) return null;
  const chain = {...draft.chain};
  if (typed) chain.offset = value;
  else delete chain.offset;
  return {...draft, chain, message:undefined};
}

// The draft's heading, in order of weight: what is being done (a new item,
// or a saved one edited or, with parts lost, re-picked), how many faces or
// edges it has, and whether a chain is open or closed. What is set on it
// reads in its controls.
export function draftParts(draft: Draft, missing = 0): {title: string, count: string, picked: number, shape: 'Open' | 'Closed' | null} {
  const faces = draft.kind !== 'chain';
  const what = draft.kind === 'faceContours' ? 'Face Contours' : faces ? 'face set' : 'chain';
  const title = draft.index == null || draft.fromFaceContours && draft.kind !== 'faceContours'
    ? `New ${what}` : missing ? `Re-pick ${what}` : `Editing ${what}`;
  const picked = faces ? draft.faces.length : draft.chain?.edges.length ?? 0;
  const count = picked ? plural(picked, faces ? 'face' : 'edge') : faces ? 'No faces yet' : 'No edges yet';
  return {title, count, picked, shape:draft.chain ? draft.chain.closed ? 'Closed' : 'Open' : null};
}

// What committing the draft says: adding an item, or changing one.
export function replacesGeometry(draft: Draft, targets: any) {
  if (draft.boundary) return draft.kind === 'chain' ? draft.boundary.retained > draft.boundary.max : Boolean(replacesBoundary(draft));
  return draft.kind === 'faceContours' ? hasOtherContourTargets(targets)
    : Boolean(draft.fromFaceContours && draft.index != null);
}

export function commitLabel(draft: Draft, targets?: any) {
  if (draft.boundary && replacesGeometry(draft, targets)) {
    if (draft.kind === 'chain') return 'Replace faces';
    return draft.boundary.origin === 'linked' ? 'Replace linked contours' : 'Replace contours';
  }
  if (replacesGeometry(draft, targets)) return draft.kind === 'faceContours' ? 'Replace geometry' : 'Replace Face Contours';
  if (draft.index != null) return 'Preview changes';
  if (draft.kind === 'chain' && draft.boundary?.retained === 1) return 'Limit face';
  if (draft.kind === 'faceContours') return 'Add Face Contours';
  return draft.kind === 'faces' ? 'Add face set' : 'Add chain';
}

export function ready(draft: Draft, caps: Caps) {
  if (draft.alignment) return false; // Reorienting the tool needs its own explicit confirmation.
  if (draft.kind === 'faceContours') return Boolean(caps.faceContours && draft.faces.length);
  if (draft.kind === 'faces') return caps.faces && draft.faces.length > 0;
  const c = draft.chain;
  return Boolean(c && takesChain(caps, c)
    && (!extended(c) || caps.extensions && !c.closed)
    && (!placed(c) || caps.placement && (c.side == null || SIDES.includes(c.side)) && (c.offset == null || Number.isFinite(c.offset))));
}

// ---------- writing the targets ----------

// A change to the toolpath's targets, face sets included (`faceSetSizes`):
// null restores the automatic choice.
export interface TargetEdit {targets: any | null}
export const CHANGED = 'This item changed while it was being edited.';

const withSets = (t: any, sets: FaceId[][]): TargetEdit => ({targets:withFaceSets(t, sets)});
const CONFLICTING_CONTOUR_TARGETS = ['faces', 'faceSetSizes', 'traceGuide', 'slotGuides', 'edges', 'features', 'face_references', 'edge_references', 'chains', 'chainSource', 'chainUses', 'openClosure', 'filter'];
export const hasOtherContourTargets = (t: any) => CONFLICTING_CONTOUR_TARGETS.some((key) =>
  Array.isArray(t?.[key]) ? t[key].length > 0 : t?.[key] != null);

// A receiving toolpath edits its use of the route. Match by the same
// unordered STEP edge identities as the planner, never by the row index.
type ChainUse = Omit<Chain, 'closed' | 'waypoints'>;
const routeKey = (c: ChainUse) => JSON.stringify([...c.edges].sort());

function changedUse(t: any, before: Chain, after: Chain) {
  const key = routeKey(before);
  const uses: ChainUse[] = t.chainUses ?? [];
  const prior = uses.find(c => routeKey(c) === key);
  const remaining = uses.filter(c => routeKey(c) !== key);
  const reversed = Boolean(prior?.reversed) !== (Boolean(before.reversed) !== Boolean(after.reversed));
  const {edges, side, flipSide, offset, startExtension, endExtension} = after;
  if (reversed || side || flipSide || offset || startExtension || endExtension) {
    remaining.push({edges, reversed, side, flipSide, offset, startExtension, endExtension});
  }
  const next = {...t};
  if (remaining.length) next.chainUses = remaining;
  else delete next.chainUses;
  return next;
}

// The draft as one item of the targets, every other item as it is.
export function applyDraft(targets: any, items: Items, draft: Draft): TargetEdit | {error: string} {
  if (draft.alignment) return {error:'Confirm the new floor and tool direction together.'};
  const t = draft.kind === 'chain' && draft.chain && !draft.chain.closed && draft.openClosure
    ? {...targets, openClosure:draft.openClosure} : targets ?? {};
  if (draft.kind === 'faceContours') {
    const current = items.faceContours ? JSON.stringify(items.faceContours) : null;
    if (current !== draft.base) return {error:CHANGED};
    const faces = draft.faces.map((id) => /^\d+$/.test(faceKey(id)) ? Number(faceKey(id)) : NaN);
    if (!faces.length || faces.some((id) => !Number.isSafeInteger(id) || id < 0)) return {error:'Pick a model face.'};
    const next = {...t, faceContours:{faces, loops:draft.loops ?? 'all'}};
    for (const key of CONFLICTING_CONTOUR_TARGETS) delete next[key];
    return {targets:next};
  }
  if (draft.fromFaceContours) {
    const current = items.faceContours ? JSON.stringify(items.faceContours) : null;
    if (current !== draft.base || hasOtherContourTargets(t)) return {error:CHANGED};
    const next = {...t};
    delete next.faceContours;
    if (draft.kind === 'faces') return draft.faces.length ? withSets(next, [[...draft.faces]]) : {error:'Pick a face.'};
    if (!draft.chain) return {error:'Pick an edge.'};
    return {targets:overrideChains(next, [draft.chain])};
  }
  if (items.faceContours) return {error:'Remove Face Contours before adding other geometry.'};
  if ((draft.boundary || items.maxFacesWithChains != null) && boundaryBase(items) !== draft.boundary?.base) return {error:CHANGED};
  if (draft.kind === 'faces') {
    const sets = items.faceSets.map((s) => [...s]);
    if (draft.index != null && JSON.stringify(sets[draft.index]) !== draft.base) return {error:CHANGED};
    if (!draft.faces.length) return {error:'Pick a face.'};
    if (draft.index == null) sets.push([...draft.faces]);
    else sets[draft.index] = [...draft.faces];
    return withSets(replacesBoundary(draft) ? overrideChains(t, []) : t, sets);
  }
  const chains = [...items.chains];
  if (draft.index != null && JSON.stringify(chains[draft.index]) !== draft.base) return {error:CHANGED};
  if (!draft.chain) return {error:'Pick an edge.'};
  if (items.link && draft.index == null) return {error:'Make a local copy before adding another chain.'};
  if (items.link && draft.index != null) {
    const before = chains[draft.index];
    if (routeKey(before) === routeKey(draft.chain) && JSON.stringify(before.waypoints ?? []) === JSON.stringify(draft.chain.waypoints ?? [])) {
      return {targets:changedUse(t, before, draft.chain)};
    }
    return {error:'Edit the source toolpath or make a local copy before changing the route.'};
  }
  if (draft.index == null) chains.push(draft.chain);
  else chains[draft.index] = draft.chain;
  return {targets:overrideChains(replacesGeometry(draft, t) ? withoutFaces(t) : t, chains)};
}

export function removeRow(targets: any, items: Items, row: Pick<Row, 'kind' | 'index'>): TargetEdit {
  const t = targets ?? {};
  if (row.kind === 'faceContours') {
    const next = {...t};
    delete next.faceContours;
    return {targets:next};
  }
  if (row.kind === 'faces') return withSets(t, items.faceSets.filter((_, i) => i !== row.index));
  if (items.link) return {targets:t};
  return {targets:overrideChains(t, items.chains.filter((_, i) => i !== row.index))};
}

export function reverseRow(targets: any, items: Items, index: number, reverse: (chain: Chain) => Chain = reversedChain): TargetEdit | null {
  if (items.faceContours) return null;
  const chain = items.chains[index];
  if (!chain) return null;
  if (items.link) return {targets:changedUse(targets, chain, reverse(chain))};
  const chains = items.chains.map((c, i) => i === index ? reverse(c) : c);
  return {targets:overrideChains(targets ?? {}, chains)};
}

// How open chains close against stock, for the whole toolpath.
export function withClosure(targets: any, caps: Caps, value: string): any | null {
  return caps.closures.includes(value) ? {...targets, openClosure:value} : null;
}

// Chains from another toolpath (an id), or from this one (empty).
function withoutFaces(targets: any) {
  const next = withFaceSets(targets, []);
  delete next.face_references;
  return next;
}

export function linkChains(targets: any, source: string, items?: Items) {
  const next = source && items && replacesFaces(items) ? withoutFaces(targets) : {...targets};
  delete next.chains;
  delete next.chainUses;
  if (source) next.chainSource = source;
  else delete next.chainSource;
  return next;
}

export function copyChains(targets: any, items: Items) {
  return items.chains.length ? overrideChains(targets ?? {}, items.chains) : null;
}

// Back to the chains the toolpath's face and feature picks give.
export function featureChains(targets: any) {
  const next = {...targets};
  delete next.chains;
  delete next.openClosure;
  delete next.chainUses;
  delete next.chainSource;
  return next;
}

// ---------- on the part ----------

// What the part shows: saved items (none while hidden, and not the one being
// edited) and the draft, which is drawn in its own colour.
export interface Scene {saved: {faces: FaceId[], chains: Chain[]}, draft: {faces: FaceId[], chain: Chain | null} | null}
export function sceneOf(items: Items, editor: Editor): Scene {
  const d = editor.draft;
  const saved = editor.hideSaved ? {faces:[], chains:[]} : {
    faces:items.faceSets.flatMap((set, i) => d?.kind === 'faces' && d.index === i ? [] : set),
    chains:(d?.kind === 'faceContours' || d?.fromFaceContours) && items.faceContours ? [] : items.chains.filter((_, i) => !(d?.kind === 'chain' && d.index === i)),
  };
  return {saved, draft:d && {faces:d.alignment ? [d.alignment.face] : d.faces, chain:d.chain}};
}
