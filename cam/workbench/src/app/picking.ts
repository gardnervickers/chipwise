// The part: one live selection. What a click on the part means depends only
// on what is open, and the tag at the cursor says it before the click. With
// a toolpath open, a click adds a feature to what it cuts, or takes a picked
// one away. With nothing open, clicks build the selection for a
// toolpath the operator chooses. Picking a zero, an axis, a value off
// the part or a height works the same way, each while its box is on.
import { limitLoops } from '../lib/loopTargets.ts';
import { compoundChips } from '../lib/cuts.ts';
import { pickedTargets, scopeSummary } from '../../contracts/construct.js';
import { api } from '../api.ts';
import { inspectionHere, inspectionPoint, setSection } from './stockInspection.ts';
import { alongAxis, faceKey, keepFaceSets, pickAt, picksOf, withoutEntries } from '../../contracts/picks.js';
import { accepts, faceRefusal, withTarget } from '../../contracts/features.js';
import { chainPreview, chainsFor } from '../../contracts/chains.js';
import { Ladder, RUNG_WORDS, chamferWidth, edgeAngle, faceSlope, nearestOnEdge } from '../../contracts/ladder.js';
import { compound, compoundParts } from '../../contracts/compound.js';
import { stateOf, widgetOf } from '../../contracts/fields.js';
import { chartToModel, dragLevel, movedBottom, heightLevels, heightSlots, heightSurface, indexTurn, levelAt, levelText, radial } from '../../contracts/planes.js';
import { edgeSnaps, nearestSnap, partSnapsNear, setupSnaps, snapOrigin } from '../../contracts/snaps.js';
import { toModel, toWork } from '../../contracts/items.js';
import { resizeStockPreview } from '../../contracts/setuppanel.js';
import { currentMode, featureModes, geometrySpec, modeLabel, modeWidens } from '../lib/geometryFlow.ts';
import { axialCapabilities, axialRimAtWallEnd, axialRimPick, axialRimsShareHole, axialRimWalls, axialSeedMode, axialSettings, withAxialSettings } from '../lib/axialSelection.ts';
import { limitLine, limitOverlay, limitPair } from '../lib/parallelLimits.ts';
import { activeDial, pickDialFace, syncDial } from './angle.ts';
import { featureLabel, indexes, stepOpen, opPickStep } from './inspect.ts';
import { S, editingOp, lensSig, litSig, redraw, tagsSig, toast, viewport } from './state.ts';
import { enqueue } from './session.ts';
import { previewEdit } from './preview.ts';
import { activeChain, chainPick, loopName, pauseChain } from './chains.ts';
import { armDefaultContour, geometryAim, geometryCaps, geometryClick, geometryEditor, geometryGroups, geometryLive, leaveBoundary, partScene, pointGeometryGroup, pointSurfaceAssignmentFace, reverseSavedChain, savedFaces, selectGeometryGroup, surfaceAssignmentDraft, syncBoundary, toggleSurfaceAssignmentFace, undoGeometryPick } from './geometry.ts';
import { groupKey, surfaceActions, surfaceAction, surfaceKey } from '../lib/geometryGroups.ts';
import { contourPickLabels, type FaceId } from '../lib/geometryEdit.ts';
import { pickFree, select, setSelection } from './select.ts';
import { aFromPick, editSetup, panelNumber, pickSetupAxisDone, setupOf, stockHandleGeometry, stockHandles, stockNow, axisMapOf } from './setup.ts';
import { edit, orient, withPending } from './edits.ts';
import { num } from '../lib/format.ts';
import { finishPoint, pointText, point3, pointFrame } from '../lib/partPoint.ts';
import type { Job } from '../types.ts';
import { update } from './view.ts';

// ---------- what is open ----------

// The toolpath whose picks a click changes: the open one, on the setup in view.
export function openOp() {
  const op = editingOp();
  return op && S.doc.opSetup.get(op.id) === viewport.active ? op : null;
}

// A toolpath's targets, including picks still on their way to the server.
export function targetsOf(op: any) { return S.pending.get(op.id)?.targets ?? op.targets ?? {}; }

// Picking runs while a selection box on the Geometry tab is switched on:
// the features box (S.cutLive), the stock contours box, another pick list
// (S.live), or the face set or chain being drawn in the tab's list. None is
// on as the tab opens except the default pick of an empty 2D Contour.
export function pickBox(op: any) {
  if (!op || S.geometryTab !== op.id) return null;
  if (activeChain(op)) return 'stock';
  if (S.cutLive?.op === op.id) return 'cut';
  if (S.live?.op === op.id && !S.live.slot) return S.live.key;
  return geometryLive(op) ? 'geometry' : null;
}

// The Select types of the features box, as the kind declares them.
export function featureModesOf(op: any) {
  const t = S.manifest!.kind(op.kind)?.schema?.targets;
  return featureModes(geometrySpec(t));
}

// The Select type a click in the features box takes for this toolpath: the
// one chosen on it, else the kind's first.
export function pickMode(op: any) {
  return currentMode(featureModesOf(op), S.pickType?.op === op.id ? S.pickType.value : null);
}

// With the Geometry tab open the view shows the bare part and what the
// toolpath has picked on it, whether or not a box takes clicks.
export function syncPicking() {
  const op = openOp();
  if ((S.valuePick?.pick === 'polylineStation' || S.valuePick?.pick === 'operationPoint')
      && S.valuePick.rev !== S.job?.rev) S.valuePick = null;
  const finish = finishPointPicking(op);
  if (S.valuePick?.pick === 'finishPoint' && !finish) S.valuePick = null;
  const box = pickBox(op);
  const direction = op && S.orientPick?.op === op.id;
  const shown = Boolean(finish || direction || box || op && S.geometryTab === op.id);
  const caps = shown && op.orientation ? geometryCaps(op) : null;
  const contour = Boolean(caps?.contourSide && caps.placement);
  if ((contour || box && op.orientation?.kind === 'rotary') && !op.readouts?.selectionFrame) previewPickAxis(op);
  const action = finish ? finish.key : direction ? 'direction' : box === 'cut' ? `cut-${pickMode(op)}` : box;
  const picker = action ? `${op.id}/${action}` : null;
  // A lens belongs to the picker that produced it. A different picker
  // must wait for a fresh hover, even if the cursor has not moved.
  if (viewport.activePicker && viewport.activePicker !== picker) hideLens();
  if (viewport.picking !== shown || (viewport.activePicker ?? null) !== picker) viewport.setPicking(shown, picker);
  // Drawn again only when what it shows can have changed, so the lines a
  // hover drew stay until the pointer moves.
  const key = shown ? JSON.stringify([op.id, box, finish?.key, S.job?.rev, targetsOf(op), S.geometryEditors.get(op.id)?.editor, S.geometrySaves.has(op.id), Boolean(S.valuePick), Boolean(S.orientPick),
    syncBoundary(op), contour ? pickAxes(op, true)?.work : null, S.features.get(S.doc.opSetup.get(op.id))?.length]) : S.orientPick ? 'direction' : null;
  if (key !== (S.pickShown ?? null)) { S.pickShown = key; showPicks(); }
}

// Opening Geometry lists what the toolpath has. An empty 2D Contour starts
// ready for a closed chain.
export function onPickStep(op: any) {
  const previous = S.geometryTab;
  S.geometryTab = op?.id ?? null;
  if (previous && previous !== S.geometryTab) leaveBoundary(previous);
  if (!op) S.geoHover = null;
  if (S.valuePick?.pick === 'axialPoint' && S.valuePick.op !== op?.id) cancelAxialPointPick(S.valuePick.op, false);
  if ((S.valuePick?.pick === 'polylineStation' || S.valuePick?.pick === 'operationPoint')
      && S.valuePick.op !== op?.id) S.valuePick = null;
  // Leaving the Geometry tab ends any picking; a draft waits for the tab.
  if (!op && (S.cutLive || S.chain || S.live && !S.live.slot)) { S.cutLive = null; S.chain = null; if (!S.live?.slot) S.live = null; }
  if (op && previous !== op.id) armDefaultContour(op);
  syncPicking();
}

// While features, stock contours or another pick list take clicks, a chip
// over the view says what a click takes and how many picks it has, with
// the one way out. The item drawn in the Geometry tab's list has its own
// actions there.
export interface PickChip {what: string, state: string, role?: 'area' | 'stock' | 'limit', done?: boolean}
export function pickChip(): PickChip | null {
  const op = viewport?.picking && openOp();
  const box = op && pickBox(op);
  if (!op || !box) return null;
  const picked = (count: number) => count ? `${count} picked` : 'Nothing picked';
  if (box === 'geometry') {
    const draft = geometryEditor(op).draft!;
    const what = draft.contourPick ? contourPickLabels[draft.contourPick]
      : draft.kind === 'chain' ? 'Picking edges' : draft.kind === 'faceContours' ? 'Picking face contours' : 'Picking faces';
    return {what, state:picked(draft.kind === 'chain' ? draft.chain?.edges.length ?? 0 : draft.faces.length), role:'area', done:false};
  }
  const t = targetsOf(op);
  const picker = activeChain(op);
  if (picker) {
    const what = picker.role === 'holeCenters' ? 'Picking hole boundaries' : 'Picking stock contours';
    const state = picker.message || (picker.saving ? 'Saving…' : picked(limitLoops(t, picker.role).length));
    return {what, state, role:picker.role === 'stockOutline' ? 'stock' : 'limit'};
  }
  if (box !== 'cut') {
    const parallel = parallelPick(op);
    if (parallel) return {what:'Between limits', state:parallel.first ? 'Pick the opposing face or edge' : 'Pick the first face or edge', role:'limit'};
    const live = liveField(op);
    if (!live) return null;
    const widget = widgetOf(live.field);
    const control = live.control;
    const chips = compoundChips(widget, live.state.value);
    if (control === compound.boundary || control === compound.containment) return {
      what:control === compound.boundary ? 'Pick boundary loop' : 'Fit boundary box',
      state:picked(chips.length),
      role:'limit',
    };
    return {what:`Picking for ${live.control.title ?? live.field.label}`, state:picked(chips.length)};
  }
  const scope = scopeSummary(S.manifest, op, t);
  if (axialPicking(op)) {
    const rims = pickingAxialRims(op);
    const count = rims ? (t.edges?.length ?? 0) + (t.chains?.length ?? 0) : (t.faces?.length ?? 0) + (t.features?.length ?? 0);
    return {what:rims ? 'Picking hole rims' : 'Picking hole faces', state:scope || picked(count)};
  }
  // A feature click can resolve to a floor face. Count it here even
  // though its removal control belongs to the face set in Geometry.
  const mode = pickMode(op);
  if (mode === 'pockets' && t.faces?.length && !scope) {
    const count = t.faces.length;
    const other = featurePicks(op).length;
    const faces = `${count} ${count === 1 ? 'face' : 'faces'}`;
    return {what:'Picking pockets', state:other ? `${faces} · ${other} more` : `${faces} picked`};
  }
  return {what:mode ? `Picking ${modeLabel(mode).toLowerCase()}` : 'Picking features', state:scope || picked(picksFor(op).length)};
}

// Done on the pick chip.
export function pickDone() {
  S.chain = null;
  S.cutLive = null;
  if (!S.live?.slot) S.live = null;
  update();
}

// ---------- the pick ladder ----------

// The pick ladder for a setup, built once per feature list.
export function ladderOf(setup: string | null) {
  const features = setup != null ? S.features.get(setup) : null;
  if (!features) return null;
  if (S.ladder?.features !== features) S.ladder = new Ladder(S.manifest, features);
  return S.ladder;
}

// What a click at the cursor would take: the current rung of the ladder at
// that spot, among the rungs the open toolpath takes. Near an edge its chain
// and the edge join the ladder; Alt goes straight to the smallest rung.
export function aimAtCursor(detail: any): any {
  const hit = viewport.pick(detail.x, detail.y);
  const ladder = ladderOf(viewport.active);
  if (!ladder) return {hit};
  const op = openOp();
  const axial = pickBox(op) === 'cut' && axialPicking(op);
  const axialRim = axial && pickingAxialRims(op);
  const edgesOnly = op && !S.live && (axialRim || pickMode(op) === 'edges' || ['features', 'faces'].every((k) => !S.manifest!.kind(op.kind)?.schema?.targets?.[k]?.length));
  const r = viewport.canvas.getBoundingClientRect();
  const preferRim = axialRim ? (edge: any, nearest: any) => {
    if (edge !== nearest && !axialRimsShareHole(ladder, nearest, edge, axial.conicalFaces)) return false;
    return axialSeed(op, edge)?.held || !axialRimProblem(op, ladder, edge);
  } : null;
  const edge = ladder.nearestEdge((p: any) => viewport.project(p), detail.x - r.left, detail.y - r.top, hit?.face,
    edgesOnly || activeChain(op) ? 12 : 6, (p: any) => viewport.seen(p), preferRim);
  if (activeChain(op)) {
    // Picking stock contours, the cursor names the whole loop a click would take.
    const rungs = loopOptions(op, edge, hit?.face, detail);
    const spot = `loop|${rungs.map((o) => o.face).join()}|${op.id}`;
    if (S.rung?.spot !== spot) S.rung = {spot, index:0};
    const index = Math.min(S.rung.index, Math.max(0, rungs.length - 1));
    const {path:loop, face:rim} = rungs[index] ?? {};
    return {hit, feature:edge, rung:'oneEdge', rungs, index, loop, rim};
  }
  if (axialRim) return edge ? {hit, feature:edge, rung:'oneEdge'} : {hit};
  const opening = ladder.openings.length && pickBox(op) === 'cut' && (axial || modeWidens(pickMode(op)) === 'dia')
    ? ladder.openingAt(viewport.viewRay(detail.x, detail.y), hit?.point.toArray()) : null;
  if (axial) {
    const wall = ladder.faceOf.get(hit?.face);
    const candidates = axialOwners(ladder, [hit?.face]);
    const owners = candidates.filter((feature) => takes(op, feature));
    // An explicit cylinder can name an outside thread even when the
    // hole recognizer has no owner. The server checks its actual side.
    if (axial.bossFaces && wall?.shape === 'cylinder' && axialSettings(targetsOf(op)).mode === 'faces') {
      return {hit, feature:wall, rung:'oneFace'};
    }
    const round = wall?.shape === 'cylinder' || axial.conicalFaces && wall?.shape === 'cone';
    if (round && owners.some((owner) => owner.faces.some((id: any) => faceKey(id) === faceKey(hit.face)))) {
      return {hit, feature:wall, rung:'oneFace'};
    }
    if (opening && takes(op, opening)) return {hit, feature:opening, rung:'feature'};
    if (wall?.shape === 'plane' && owners.length === 1) return {hit, feature:owners[0], rung:'feature'};
    // An identifiable bore at the wrong index still has a useful hover
    // reason. The same eligibility check guards the click.
    const blocked = opening ?? (candidates.length === 1 ? candidates[0] : null);
    if (blocked && !takes(op, blocked)) return {hit, feature:blocked, rung:'feature'};
    return {hit};
  }
  const pockets = op && !S.live && pickBox(op) === 'cut' && pickMode(op) === 'pockets';
  const all = ladder.rungs(hit?.face, edge, opening, Boolean(pockets));
  if (!all.length) return {hit};
  let {rungs, start} = op && !S.live ? ladder.options(all, op.kind, targetsOf(op), (f: any) => takes(op, f)) : {rungs:all, start:0};
  // Edges takes the tangent chain at the cursor; Tab steps to the one edge.
  if (op && !S.live && pickMode(op) === 'edges') { rungs = all.filter((r: any) => r.rung === 'chain' || r.rung === 'oneEdge'); start = 0; if (!rungs.length) return {hit}; }
  const spot = `${opening?.id}|${hit?.face}|${edge?.id}|${op?.id}|${op && pickMode(op)}`;
  if (S.rung?.spot !== spot) S.rung = {spot, index:start};
  if (detail.alt) S.rung.index = rungs.length - 1;
  const index = rungs.length ? Math.min(S.rung.index, rungs.length - 1) : -1;
  const at = rungs[index] ?? all[0];
  for (const r of all) if (r.feature.synthetic) S.made.set(r.feature.id, r.feature);
  return {hit, feature:at.feature, rung:at.rung, rungs, index};
}

// Tab steps the ladder at the cursor; Shift-Tab steps back.
export function stepRung(back: boolean) {
  if (S.orientPick) return false;
  const op = openOp();
  if (pickBox(op) === 'geometry') {
    if (!S.lastHover || !S.geoAim?.stack) return false;
    geometryAim(op, S.lastHover, back ? -1 : 1);
    return true;
  }
  const aim = S.lastHover && aimAtCursor(S.lastHover);
  if (!aim?.rungs || aim.rungs.length < 2) return false;
  S.rung.index = (aim.index + (back ? aim.rungs.length - 1 : 1)) % aim.rungs.length;
  S.hover = null;
  hover(S.lastHover);
  return true;
}

// The loops a click here could take, nearest first: the one at the cursor,
// then the outer rim of each level face further along the line of sight.
// Tab steps through them, so a floor seen past a rim can still be had.
import { loopPreview } from './chains.ts';
function loopOptions(op: any, edge: any, face: any, detail: any) {
  const out: any[] = [];
  const add = (option: any) => {
    if (option && !out.some((o) => o.path.edges.length === option.path.edges.length && o.path.edges.every((id: string) => option.path.edges.includes(id)))) out.push(option);
  };
  add(loopPreview(op, edge, face));
  for (const behind of viewport.facesAt(detail.x, detail.y)) if (behind !== face) add(loopPreview(op, null, behind));
  return out;
}

// Model references for pick lists and names for their geometry.
export function geoOf(setup: string | null) {
  const ladder = setup && ladderOf(setup);
  if (!ladder) return null;
  return {
    outline:(f: any) => ladder.outline(f), boundaryLoop:(f: any) => ladder.boundaryLoop(f),
    envelopeEdges:(f: any) => ladder.envelopeEdges(f), loopName:(ids: string[]) => ladder.loopName(ids),
    region:(face: any) => ladder.group(face), label:(f: any) => pickName(f), chainName:(chain: any) => chain.closed ? loopName(setup, chain) : null,
  };
}

export function operationPartBounds(op: any) {
  if (op.orientation) return S.job?.planning ? undefined : op.readouts?.selectionFrame?.partBounds;
  return S.job?.setups.find((s) => s.id === S.doc.opSetup.get(op.id))?.partBounds;
}

// A pick's name as the tag and chips show it.
export function pickName(feature: any) {
  const op = openOp();
  const label = op?.orientation && feature.normal && !S.live
    ? indexedPlane(op, feature, pickAxes(op)) : feature;
  const {name, dims} = featureLabel(S.manifest, label);
  return feature.count ? `${name} ×${feature.count}` : dims ? `${name} ${dims}` : name;
}

export function featureById(id: string) {
  if (S.made.has(id)) return S.made.get(id);
  for (const list of S.features.values()) {
    const f = list.find((x) => x.id === id);
    if (f) return f;
  }
  return null;
}

export function setupOfFeature(feature: any) {
  return [...S.features].find(([, list]) => list.includes(feature))?.[0] ?? viewport.active;
}

// The open toolpath's picks, one per thing clicked (contracts/picks.js).
export function picksFor(op: any) {
  const setup = S.doc.opSetup.get(op.id);
  return picksOf(S.manifest, S.features.get(setup), targetsOf(op), geoOf(setup));
}

// The picks the features box holds: all but faces, which are the Geometry
// list's face sets and are changed only there.
export function featurePicks(op: any) {
  const setup = S.doc.opSetup.get(op.id);
  return picksOf(S.manifest, S.features.get(setup), {...targetsOf(op), faces:[]}, geoOf(setup));
}

// Whether the Geometry tab shows the features box: for a kind that declares
// what a click in it takes, and wherever it still holds picks, so they stay
// listed and removable.
export function featuresBox(op: any) {
  return featureModesOf(op).length > 0 || featurePicks(op).length > 0;
}

// A rejected selection can leave an indexed operation without its frame.
// Ask the machine for the axis once for this job revision and request, including its table
// sign and mounting. Never guess the direction from the angle alone.
const pickAxisKey = (job: Job, op: any) => JSON.stringify([job.jobId, job.rev, op.orientation]);

function previewPickAxis(op: any) {
  const job = S.job;
  if (!job || job.planning) return;
  const rev = job.rev;
  const key = pickAxisKey(job, op);
  if (S.pickAxes.get(op.id)?.key === key) return;
  const entry: {key:string, axis?:number[]} = {key};
  S.pickAxes.set(op.id, entry);
  void api.axisPreview(job.jobId, op.id, {orientation:op.orientation}).then((preview) => {
    if (S.pickAxes.get(op.id) !== entry || preview.rev !== rev || !preview.inTravel) return;
    entry.axis = preview.axis;
    const opened = openOp();
    if (S.job && opened?.id === op.id && pickAxisKey(S.job, opened) === key) {
      if (S.lastHover) hover(S.lastHover);
      update();
    }
  }).catch(() => {
    // A later visit to the pick box can retry a failed preview.
    if (S.pickAxes.get(op.id) === entry) S.pickAxes.delete(op.id);
  });
}

// Holes and the resolved tool axis are in model coordinates. Face normals
// and viewport vertices are in the setup's zero-angle work coordinates.
export function pickAxes(op: any, resolved = false) {
  const job = S.job!;
  const setup = job.setups.find((s) => s.id === S.doc.opSetup.get(op.id));
  const rotation = setup?.frame?.rotation;
  if (!op.orientation) return {model:rotation?.[2] ?? [0, 0, 1], work:[0, 0, 1]};
  let axis = op.orientation.axis;
  if (resolved || op.orientation.kind === 'rotary') {
    // A planning snapshot can still carry the previous index.
    if (job.planning) return null;
    const preview = S.pickAxes.get(op.id);
    axis = op.readouts?.selectionFrame?.rotation?.[2] ?? (preview?.key === pickAxisKey(job, op) ? preview?.axis : null);
  }
  if (!axis || !rotation) return null;
  const length = Math.hypot(...axis);
  if (!(length > 0) || !Number.isFinite(length)) return null;
  const model = axis.map((v: number) => v / length);
  return {model, work:toWork({rotation}, model)};
}

const dot = (a: number[], b: number[]) => a[0]*b[0] + a[1]*b[1] + a[2]*b[2];

// A point picked in the setup view only acquires indexed coordinates
// once the resolved operation has supplied a datum as well as an axis.
export function selectionPoint(op: any, point: number[]) {
  if (!op.orientation) return point;
  const frame = op.readouts?.selectionFrame;
  const setup = S.job?.setups.find(s => s.id === S.doc.opSetup.get(op.id))?.frame;
  if (S.job?.planning || !frame?.originModel || !setup) return null;
  return toWork(frame, toModel(setup, point));
}

// Plane normals and points arrive in setup work coordinates. An index
// changes both the meaning of "wall" and the height of a level plane.
// Keep the setup feature intact for other operations sharing this ladder.
function indexedPlane(op: any, feature: any, axes: ReturnType<typeof pickAxes>) {
  if (!axes) return {...feature, name:'Planar face', z:null};
  const nz = dot(feature.normal, axes.work);
  const looks = nz >= .999999 ? 'up' : nz <= -.999999 ? 'down' : Math.abs(nz) < .001 ? 'upright' : 'sloped';
  const name = looks === 'upright' ? 'Wall face' : 'Planar face';
  const z = (looks === 'up' || looks === 'down') && feature.planePoint
    ? selectionPoint(op, feature.planePoint)?.[2] ?? null : null;
  return {...feature, looks, name, z};
}

export function floorContourProblem(op: any, ladder: Ladder, face: any, loops: string) {
  if (loops === 'inner' || !ladder.floorOwners.has(face.id) || targetsOf(op).stockChains?.length) return null;
  const targets = S.manifest!.kind(op.kind)?.schema?.targets;
  if (!targets?.faces?.length || !targets.faces.every((t: string) => ['floor','planarUp','boreWall'].includes(t))
      || !featureModesOf(op).includes('pockets')) return null;
  const axes = pickAxes(op);
  if (!axes) return S.job?.planning ? 'Waiting for the tool direction' : 'Tool direction unavailable';
  return ladder.floorOwners.get(face.id).some((p: any) => dot(p.floorNormal, axes.model) < .999999)
    ? 'Tool direction must face this pocket floor' : null;
}

// Why the open toolpath can't take this feature or face, or null.
export function pickProblem(op: any, feature: any) {
  if (pickBox(op) === 'cut' && pickingAxialRims(op) && S.manifest!.feature(feature.kind)?.address === 'edges') {
    return axialRimProblem(op, ladderOf(S.doc.opSetup.get(op.id)), feature);
  }
  const axes = pickAxes(op);
  if (!axes && (feature.normal || feature.axis || feature.floorNormal)) {
    return S.job?.planning ? 'Waiting for the tool direction' : 'Tool direction unavailable';
  }
  const candidate = op.orientation && feature.normal ? indexedPlane(op, feature, axes) : feature;
  if (feature.floorNormal && axes && pickMode(op) === 'pockets' && dot(feature.floorNormal, axes.model) < .999999)
    return 'Tool direction must face this pocket floor';
  if (!accepts(S.manifest, op.kind, candidate) && !canPickNominalHole(op, candidate)) {
    const kind = S.manifest!.kind(op.kind);
    const faces = kind?.schema?.targets?.faces;
    if (faces?.length && S.manifest!.feature(feature.kind)?.address === 'faces') {
      const reason = faceRefusal(faces, candidate, Boolean(S.job?.rotaryAxes?.length && indexes(kind)));
      if (reason) return reason;
    }
    return `Not for ${S.manifest!.kindLabel(op.kind)}`;
  }
  if (feature.dia != null && !alongAxis(feature, axes?.model)) return 'Not along the tool direction';
  if (feature.opening?.axis && !feature.opening.exit && axes && dot(feature.opening.axis, axes.work) > 0)
    return 'Blind hole opens away from the tool';
  return null;
}

function axialRimProblem(op: any, ladder: Ladder | null, edge: any) {
  const refusal = 'Pick a circular rim at the end of an eligible hole wall';
  if (!ladder || !edge.axialRim) return refusal;
  const axes = pickAxes(op);
  if (!axes) return S.job?.planning ? 'Waiting for the tool direction' : 'Tool direction unavailable';
  const eligible = axialRimWalls(ladder, edge, axialRoleOf(op)?.conicalFaces).some(({id, owners}) =>
    owners.some((owner) => takes(op, owner)) && axialRimAtWallEnd(edge.points, viewport.faceVertices(id), axes.work));
  return eligible ? null : refusal;
}

function takes(op: any, feature: any) { return pickProblem(op, feature) == null; }

function canPickNominalHole(op: any, feature: any) {
  if (!axialPicking(op) || feature.dia == null) return false;
  const t = S.manifest!.kind(op.kind)?.schema?.targets;
  const key = t?.nominalHoles?.pilotSetting;
  if (!key || !t.featureKinds?.includes(feature.kind)) return false;
  const pilot = stateOf(withPending(op).params?.[key]);
  return pilot.source === 'override' && Number.isFinite(pilot.value) && pilot.value > 0;
}

export function facesOf(setup: string, targets: any) {
  const byId = new Map((S.features.get(setup) ?? []).map((f) => [f.id, f]));
  const faces = new Set(targets.faces ?? []);
  for (const id of [...targets.features ?? [], ...targets.edges ?? [], ...(targets.chains ?? []).flatMap((c: any) => c.edges)]) for (const f of highlightedFaces(byId.get(id))) faces.add(f);
  return [...faces];
}

function highlightedFaces(feature: any) {
  return feature?.floorFaces?.length ? [...new Set([...feature.faces, ...feature.floorFaces])] : feature?.faces ?? [];
}

export function targetFaces(op: any) {
  return facesOf(S.doc.opSetup.get(op.id), op.targets ?? {});
}

// The faces lit as picked: the free selection, or while a toolpath's picks
// are shown, what it cuts (its chains are drawn as lines instead).
export function selectionFaces() {
  if (S.sel) return S.sel.ids.flatMap((id: string) => featureById(id)?.faces ?? []);
  const op = viewport.picking && openOp();
  return op ? savedFaces(op) : [];
}

// The open toolpath's picks on the part (geometry.ts partScene), with what
// the pointer is over: faces lit faintly, edges as lines.
export function showPicks(hoverFaces: any[] = [], hoverLines: any[] = [], groupFaces?: FaceId[], limitAim?: 'stock' | 'limit') {
  const op = viewport.picking && openOp();
  if (!op) { viewport.setHighlight(selectionFaces(), hoverFaces); viewport.setLines(hoverLines); return; }
  const scene = partScene(op, groupFaces);
  const t = targetsOf(op);
  const editor = geometryEditor(op);
  const rimLines = axialRoleOf(op)?.rimEdges ? edgeLines({edges:t.edges ?? []}) : [];
  const current = withPending(op);
  const pointed = S.geoHover?.op === op.id ? S.geoHover : null;
  const stock = pointed?.limit === 'stock' ? edgeLines(pointed.chain) :
    editor.hideSaved ? [] : limitLoops(t, 'stockOutline').flatMap(edgeLines);
  const boundary = pointed?.limit === 'limit' ? edgeLines(pointed.chain) :
    editor.hideSaved ? [] : [
      ...limitLoops(t, 'holeCenters').flatMap(edgeLines),
      ...S.manifest!.fields(op.kind).flatMap((field: any) => {
        const control = compound[widgetOf(field)];
        if (control !== compound.boundary && control !== compound.containment) return [];
        const value = stateOf(current.params?.[field.key]).value;
        const edges = control === compound.boundary ? value?.source?.edges : value?.edges;
        return edges?.length ? edgeLines({edges}) : [];
      }),
    ];
  viewport.setHighlight(scene.saved, [...scene.hover, ...hoverFaces], scene.draft);
  viewport.setLines([...scene.savedLines, ...rimLines, ...limitAim ? [] : hoverLines], scene.labels, scene.draftLines, scene.proposed, scene.boundary, scene.returns, {
    stock:limitAim === 'stock' ? [...stock, ...hoverLines] : stock,
    limit:limitAim === 'limit' ? [...boundary, ...hoverLines] : boundary,
  });
}

// ---------- the tag at the cursor ----------

// The words at the cursor: what a click takes (its name and rung), and
// whether the open toolpath can take it. State only, no instructions.
function tagFor(feature: any, rung: string, loop: any) {
  const op = openOp();
  if (loop) return {text:loopName(S.doc.opSetup.get(op.id), loop) ?? 'Loop', word:`${loop.edges.length} edge${loop.edges.length === 1 ? '' : 's'}`, light:true};
  if (activeChain(op)) return {text:pickName(feature), word:rung === 'chain' ? '' : RUNG_WORDS.oneEdge, light:true};
  const live = op && liveField(op);
  if (live?.control.pick) return {text:'', light:true};
  const word = RUNG_WORDS[rung] ?? '';
  const geo = op && geoOf(S.doc.opSetup.get(op.id));
  const off = live ? live.control.pickProblem?.(feature, geo) : op && pickProblem(op, feature);
  const picked = op && !live && pickBox(op) === 'cut' && axialPicking(op) ? axialSeed(op, feature)?.held
    : op && Boolean(pickAt(picksFor(op), feature));
  if (off && !picked) {
    return {text:pickName(feature), word, no:off, light:false};
  }
  const on = op ? (live ? live.control.has(live.state, feature, geo) : picked)
    : S.sel?.ids.includes(feature.id);
  return {text:pickName(feature), word, on, light:true};
}

export function canvasPoint(detail: any) {
  const r = viewport.canvas.getBoundingClientRect();
  return {x:detail.x - r.left, y:detail.y - r.top};
}

export function hideLens() { if (lensSig.value) lensSig.value = null; }

function showTag(detail: any, aim: any) {
  const {feature, hit} = aim;
  const op = openOp();
  const live = op && liveField(op);
  const tag: any = (feature || aim.loop) && !live?.control.pick ? tagFor(feature, aim.rung, aim.loop) : null;
  if (feature && tag?.light && !tag.on && S.cutLive?.expand && pickBox(op) === 'cut' && !axialPicking(op)) {
    tag.peers = otherPicks(op, feature, detail.alt);
    if (tag.peers.length) {
      const kind = S.manifest!.feature(feature.kind)?.address === 'faces' ? 'faces' : modeLabel(pickMode(op)!).toLowerCase();
      tag.word = `${tag.peers.length + 1} ${kind}`;
    }
  }
  // Where it sits on the ladder, when Tab has somewhere to go.
  const step = aim.rungs?.length > 1 ? `${aim.index + 1}/${aim.rungs.length}` : '';
  const left = hit && viewport.layers.lens && viewport.layers.stock && !viewport.picking ? viewport.stockLeft(hit.point, hit.normal) : null;
  if (!tag && left == null) { hideLens(); return feature ? {light:true} : null; }
  lensSig.value = {...canvasPoint(detail), kind:'tag', title:tag?.text || undefined, word:tag?.word || undefined, step, no:tag?.no, on:tag?.on, left};
  return tag;
}

function lensText(detail: any, text: string | null, kind: 'text' | 'why' = 'text', sub?: string) {
  if (!text) { hideLens(); return; }
  lensSig.value = {...canvasPoint(detail), kind, title:text, sub};
}

// The chip of whatever is under the cursor lights up too, and the other way round.
function lightChips(ids: string[]) {
  const now = litSig.value;
  if (now.length !== ids.length || now.some((id, i) => id !== ids[i])) litSig.value = ids;
}

// ---------- hover and click ----------

export function hover(detail: any) {
  S.lastHover = detail;
  if (inspectionHere()) {
    hideLens();
    viewport.canvas.style.cursor = detail ? 'crosshair' : 'grab';
    return;
  }
  if (!detail) {
    hideLens();
    const parallel = parallelPick(openOp());
    if (parallel) {
      parallel.hover = null;
      showPicks();
      syncPlanes();
      viewport.canvas.style.cursor = 'grab';
    }
    if (S.heightGhost) { S.heightGhost = null; syncPlanes(); }
    if (S.hover || S.geoAim) { S.hover = S.geoAim = null; showPicks(); lightChips([]); viewport.canvas.style.cursor = 'grab'; }
    return;
  }
  // Picking a value off the part: the edge or face it would come from
  // lights up, and the lens reads the value it gives.
  if (S.valuePick && S.valuePick.op === openOp()?.id) {
    S.hover = null;
    const at = valueAt(S.valuePick.pick, detail);
    viewport.setLines(at?.edge ? [at.edge.points] : at?.line ? [at.line] : []);
    viewport.setHighlight(selectionFaces(), !at?.edge && at?.face ? at.face.faces : []);
    lensText(detail, at?.why ?? at?.text ?? null, at?.why ? 'why' : 'text');
    viewport.canvas.style.cursor = 'crosshair';
    return;
  }
  if (activeDial()) {
    const face = viewport.pick(detail.x, detail.y)?.face;
    hideLens();
    viewport.setHighlight(selectionFaces(), face ? [face] : []);
    viewport.canvas.style.cursor = face ? 'crosshair' : 'grab';
    return;
  }
  if (S.orientPick) {
    hideLens();
    S.hover = null;
    const {edge, face} = directionAim(detail);
    showPicks(!edge && face != null ? [face] : [], edge ? [edge.points] : []);
    viewport.canvas.style.cursor = S.orientPick.phase !== 'ready' ? 'wait' : edge || face != null ? 'crosshair' : 'grab';
    return;
  }
  if (S.armed && S.panel?.kind === 'setup') { axisHover(detail); return; }
  if (stockHover(detail)) return;
  if (zeroPicking()) { zeroHover(detail); return; }
  const limitOp = openOp();
  const parallel = parallelPick(limitOp);
  if (parallel) { hoverParallel(limitOp, parallel, detail); return; }
  const open = S.live?.slot && openOp();
  if (open && S.live.op === open.id) {
    const hit = viewport.pick(detail.x, detail.y);
    const text = heightHover(open, hit, detail);
    lensText(detail, text);
    S.hover = null;
    viewport.canvas.style.cursor = text ? 'crosshair' : 'grab';
    return;
  }
  const idle = openOp();
  if (idle && !pickBox(idle) && surfaceAssignmentDraft(idle)) {
    const faces = pointSurfaceAssignmentFace(idle, detail);
    hideLens();
    const key = `surface-assignment:${idle.id}:${groupKey({faces})}`;
    if (S.hover?.key !== key) {
      S.hover = {key};
      showPicks(faces.map((face) => `face-${faceKey(face)}`));
    }
    viewport.canvas.style.cursor = faces.length ? 'crosshair' : 'grab';
    return;
  }
  if (idle && !pickBox(idle)) {
    const group = S.geometryTab === idle.id && geometryGroups(idle).length ? pointGeometryGroup(idle, detail) : null;
    lensText(detail, group ? `${group.label} · ${surfaceActions[surfaceAction(group)]}` : null);
    const key = group ? `group:${S.job?.rev}:${surfaceKey(group)}` : null;
    if (key !== (S.hover?.key ?? null) || S.geoAim) {
      S.hover = key ? {key} : null;
      S.geoAim = null;
      showPicks([], [], group?.selector.faces);
      lightChips([]);
    }
    viewport.canvas.style.cursor = group ? 'pointer' : 'grab';
    return;
  }
  if (idle && pickBox(idle) === 'geometry') { geometryAim(idle, detail); return; }
  const aim = aimAtCursor(detail);
  const {feature} = aim;
  const tag: any = showTag(detail, aim);
  const op = openOp();
  const chain = activeChain(op);
  const loop = aim.loop;
  const peers = tag?.peers ?? [];
  const key = `${feature?.id}:${tag?.light}:${viewport.activePicker ?? ''}:${loop?.edges.join() ?? ''}:${peers.map((f: any) => f.id).join()}`;
  if (key !== S.hover?.key) {
    S.hover = feature || loop ? {id:feature?.id, key} : null;
    const edge = feature && S.manifest!.feature(feature.kind).address === 'edges';
    const control = op && liveField(op)?.control;
    const geo = op && geoOf(S.doc.opSetup.get(op.id));
    const limitEdges = feature && tag?.light && (control === compound.boundary ? geo?.boundaryLoop(feature)
      : control === compound.containment ? geo?.envelopeEdges(feature) : null);
    const faces = feature && tag?.light && !edge && !chain && !limitEdges ? [feature, ...peers].flatMap(highlightedFaces) : [];
    const lines = loop ? edgeLines(loop) : limitEdges ? edgeLines({edges:limitEdges}) : tag?.light && edge ? edgeLines(feature) : [];
    showPicks(loop ? [aim.rim] : faces, lines, undefined,
      loop ? chain?.role === 'stockOutline' ? 'stock' : 'limit' : limitEdges ? 'limit' : undefined);
    viewport.canvas.style.cursor = tag?.light || loop ? 'crosshair' : feature ? 'not-allowed' : 'grab';
    lightChips(feature ? feature.edges ?? [feature.id] : []);
  }
}

export function click(detail: any) {
  const inspection = inspectionHere();
  if (inspection) {
    const picked = inspectionPoint(detail.x, detail.y);
    if (picked) setSection(picked);
    else toast(inspection.mode === 'surface' ? 'Pick a model surface.' : 'No model face or section at this point.');
    return;
  }
  // During a setup change a hit on the outgoing part belongs to neither
  // the edit nor a new free selection.
  if (editingOp() && !openOp()) return;
  if (S.armed && S.panel?.kind === 'setup') { pickSetupAxis(aimAtCursor(detail)); return; }
  if (S.valuePick && S.valuePick.op === openOp()?.id) { pickValue(S.valuePick, detail); return; }
  if (activeDial()) {
    const face = viewport.pick(detail.x, detail.y)?.face;
    if (face) pickDialFace(face);
    return;
  }
  if (S.orientPick?.op === S.selected) { pickOrientation(detail); return; }
  if (zeroPicking()) { pickZero(detail); return; }
  // When no pick box is armed, a click can inspect a feature's allowances.
  const open = openOp();
  const parallel = parallelPick(open);
  if (parallel) { pickParallel(open, parallel, detail); return; }
  if (open && !pickBox(open) && !S.live?.slot) {
    if (surfaceAssignmentDraft(open)) {
      const faces = pointSurfaceAssignmentFace(open, detail);
      if (faces.length) toggleSurfaceAssignmentFace(open, faces);
      return;
    }
    const group = S.geometryTab === open.id && geometryGroups(open).length ? pointGeometryGroup(open, detail) : null;
    if (group) selectGeometryGroup(open, group);
    return;
  }
  if (viewport.markAt(detail.x, detail.y)) return;
  const op = openOp();
  if (op && pickBox(op) === 'geometry') { geometryClick(op, detail); return; }
  const at = aimAtCursor(detail);
  const {hit, feature} = at;
  // The arrow on a picked open chain flips the side it cuts, as Fusion's red arrow does.
  const flip = op && pickBox(op) === 'cut' && !axialPicking(op) ? arrowAt(op, detail) : null;
  if (flip != null) { reverseSavedChain(op, flip); return; }
  if (activeChain(op)) { chainPick(op, feature, hit?.face, at.loop); return; }
  const live = op && liveField(op);
  const info = live?.control.pick && S.live?.slot && heightsOf(op);
  const aim = info?.readout?.chart ? heightSnapAt(op, info, detail) : null;
  if (aim) {
    if (aim.ref) pickFrom(op, live, aim.ref.value);
    else pickPoint(op, live, aim.snap.point);
    S.snapHot = null;
    return;
  }
  if (live?.control.pick && hit) {
    const snap = info?.readout?.chart ? snapHeight(info, hit) : null;
    const face = faceAt(hit);
    const name = [face ? pickName(face) : null, snap && snap.what !== 'Point' ? snap.what : null].filter(Boolean).join(' · ') || null;
    pickPoint(op, live, snap ? snap.point : hit.point.toArray(), name);
    return;
  }
  if (live && feature) { toggleLive(op, live, feature); return; }
  if (op) {
    if (!feature) return;
    // What the open toolpath can't cut closes it and is selected on the
    // part, unless its picks are being made: then the tag has said why not.
    const picked = axialPicking(op) ? axialSeed(op, feature)?.held : pickAt(picksFor(op), feature);
    if (!takes(op, feature) && !picked) {
      if (viewport.picking) return;
      select(null);
      pickFree(feature, false);
      return;
    }
    togglePick(op, feature, detail.alt);
    return;
  }
  if (feature) pickFree(feature, detail.shift);
  else if (S.sel && !detail.shift) setSelection(null);
  viewport.undive();
}

// A click on the open toolpath: the feature joins what it cuts, or leaves.
// Clicks made while an edit is waiting fold into it, so a run of clicks is
// one plan, not one per click.
function togglePick(op: any, feature: any, single = false) {
  const before = targetsOf(op);
  if (axialPicking(op)) {
    const seed = axialSeed(op, feature);
    if (!seed) return;
    const next = seed.held ? withoutEntries(before, [seed.entry]) : withNewFaces(before, withTarget(S.manifest, before, feature));
    setTargets(op, withAxialSettings(next, axialSettings(before)));
    return;
  }
  // A click on what the box holds takes that pick off, however it was picked.
  const picked = pickAt(featurePicks(op), feature);
  if (picked) { setTargets(op, withoutEntries(before, picked.entries)); return; }
  // Faces the list's face sets hold are neither taken off nor taken again here.
  const held = new Set((before.faces ?? []).map(faceKey));
  if (S.manifest!.feature(feature.kind)?.address === 'faces' && (feature.faces ?? []).every((f: any) => held.has(faceKey(f)))) return;
  let next = withTarget(S.manifest, before, feature);
  for (const other of otherPicks(op, feature, single)) next = withTarget(S.manifest, next, other);
  setTargets(op, withNewFaces(before, next));
}

const axialRoleOf = (op: any) => axialCapabilities(S.manifest!.kind(op.kind)?.schema?.targets?.geometry);
const pickingAxialRims = (op: any) => axialRoleOf(op)?.rimEdges && S.pickType?.op === op.id && S.pickType.value === axialRimPick;

function axialPicking(op: any) {
  const role = axialRoleOf(op);
  const mode = axialSettings(targetsOf(op)).mode;
  return role && axialSeedMode(mode) && role.modes.includes(mode) ? role : undefined;
}

function axialOwners(ladder: Ladder, faces: FaceId[]) {
  return [...new Set(faces.flatMap((id) => ladder.owners.get(id) ?? []))]
    .filter((feature) => feature.dia != null && feature.faces?.length);
}

function axialSeed(op: any, feature: any) {
  const address = S.manifest!.feature(feature.kind)?.address;
  if (address !== 'faces' && address !== 'edges' && address !== 'features') return undefined;
  const key = address === 'faces' ? faceKey : String;
  const id = address === 'faces' ? feature.faces[0] : feature.id;
  const held = targetsOf(op)[address]?.some((entry: any) => key(entry) === key(id));
  return {entry:[address, id], held};
}

// The operator can turn on Same diameter before or after picking. Use the
// same eligible peers as a click, including picks still waiting to be sent.
// The result is ordinary explicit geometry. Turning the option off changes
// future clicks, so a hand-edited selection is never implicitly undone.
export function expandDiameters(op: any) {
  const before = targetsOf(op);
  if (!before.features?.length || modeWidens(pickMode(op)) !== 'dia') return;
  const held = new Set(before.features);
  const seen = new Set<string>();
  const add: string[] = [];
  for (const seed of S.features.get(S.doc.opSetup.get(op.id)) ?? []) {
    if (!held.has(seed.id) || seed.dia == null || !takes(op, seed)) continue;
    const key = `${seed.kind}/${seed.dia}`;
    if (seen.has(key)) continue;
    seen.add(key);
    for (const peer of otherPicks(op, seed, false)) add.push(peer.id);
  }
  if (add.length) setTargets(op, {...before, features:[...before.features, ...add]});
}

// Hover and click use the same group. Alt keeps just the feature under the
// pointer. A different mode or a later picking session has no group.
function otherPicks(op: any, feature: any, single: boolean): any[] {
  const live = S.cutLive;
  if (single || !live?.expand || live.op !== op.id || live.expand !== modeWidens(pickMode(op))) return [];
  const setup = S.doc.opSetup.get(op.id);
  const before = targetsOf(op);
  if (live.expand === 'dia') {
    const offers = ladderOf(setup)?.grow(op.kind, before, feature) ?? [];
    return (offers[0]?.features ?? []).filter((f: any) => takes(op, f));
  }
  const extras: any[] = [];
  let next = withTarget(S.manifest, before, feature);
  for (const other of samePlane(op, feature)) {
    if (pickAt(picksOf(S.manifest, S.features.get(setup), next, geoOf(setup)), other)) continue;
    extras.push(other);
    next = withTarget(S.manifest, next, other);
  }
  return extras;
}

// Targets after a pick from outside the list: faces it adds, each once
// however it is spelled, make one new face set after those already held,
// and the sizes never go stale.
export function withNewFaces(before: any, next: any) {
  const seen = new Set<string>();
  const faces = (next.faces ?? []).filter((id: any) => !seen.has(faceKey(id)) && Boolean(seen.add(faceKey(id))));
  return keepFaceSets(before, faces.length ? {...next, faces} : next);
}

// The lowest height a feature reaches: a pocket's floor.
function floorZ(feature: any, axis: number[]) {
  const zs = (feature.faces ?? []).flatMap((f: any) => viewport.faceVertices(f).map((v: number[]) => dot(v, axis)));
  return zs.length ? Math.min(...zs) : null;
}

function samePlane(op: any, feature: any) {
  const axes = pickAxes(op);
  if (!axes) return [];
  const z = floorZ(feature, axes.work);
  if (z == null) return [];
  const list = S.features.get(S.doc.opSetup.get(op.id)) ?? [];
  return list.filter((f) => f !== feature && f.kind === feature.kind
    && takes(op, f) && Math.abs((floorZ(f, axes.work) ?? Infinity) - z) < 1e-2);
}

export function setTargets(op: any, next: any) {
  next = pickedTargets(S.manifest, {...op, targets:targetsOf(op)}, next);
  const entry = S.pending.get(op.id);
  if (entry && !entry.sent) { entry.targets = next; refreshPicks(op); return; }
  const pending = {targets:next, sent:false, accepted:false};
  S.pending.set(op.id, pending);
  refreshPicks(op);
  void previewEdit(`Change what ${op.name} cuts`, (id) => {
    pending.sent = true;
    return api.commands(id, [{action:'edit', target:op.id, body:{targets:pending.targets}}]);
  }).then((result) => {
    pending.accepted = Boolean(result);
    if (S.pending.get(op.id) === pending) S.pending.delete(op.id);
    const now = S.doc.ops.get(op.id);
    if (now) refreshPicks(now);
  });
}

// Backspace while picking takes the last pick off, so a wrong pick never
// leaves the toolpath stuck: its chip's × does the same for any pick. In
// the item being drawn in the Geometry tab, it takes back the last click.
export function removeLastPick() {
  const op = openOp();
  if (op && pickBox(op) === 'geometry') return undoGeometryPick(op);
  if (!op || pickBox(op) !== 'cut') return false;
  // Face sets are the list's own: the features box takes back features.
  const before = targetsOf(op);
  if (axialPicking(op)) {
    const entry = (pickingAxialRims(op) ? ['edges'] : ['faces', 'features']).find((key) => before[key]?.length);
    if (!entry) return false;
    setTargets(op, withoutEntries(before, [[entry, before[entry].at(-1)]]));
    return true;
  }
  const last = featurePicks(op).at(-1);
  if (!last) return false;
  setTargets(op, withoutEntries(targetsOf(op), last.entries));
  return true;
}

// Taking one pick off the open toolpath (the × on its chip).
export function untarget(op: any, entries: any) {
  setTargets(op, withoutEntries(targetsOf(op), entries));
}

// The camera stays where it is: what was clicked is already in view.
function refreshPicks(op: any) {
  showPicks(viewport.lit?.[1] ?? []);
  if (S.selected === op.id) update();
}

// ---------- pick lists other than Cuts ----------

function parallelPick(op: any) {
  return op && S.geometryTab === op.id && S.live?.op === op.id ? S.live.parallel : null;
}

function limitFrame(op: any) {
  const setup = S.job!.setups.find((s) => s.id === S.doc.opSetup.get(op.id));
  const chart = op.orientation ? !S.job?.planning && op.readouts?.selectionFrame : setup?.frame;
  return setup?.frame && chart ? {setup, chart, stock:op.orientation ? chart.stockBounds : setup.stockBounds} : null;
}

function limitFeature(id: string) {
  const ladder = ladderOf(viewport.active);
  return id.startsWith('face-') ? ladder?.faceOf.get(id) : ladder?.edges.find((edge: any) => edge.id === id);
}

function aimParallel(op: any, draft: any, detail: any) {
  const frame = limitFrame(op);
  if (!frame) return {why:'Waiting for the operation frame'};
  const ladder = ladderOf(viewport.active);
  const hit = viewport.pick(detail.x, detail.y);
  const face = hit && ladder?.faceOf.get(hit.face);
  const p = canvasPoint(detail);
  const edge = ladder?.nearestEdge((point: any) => viewport.project(point), p.x, p.y, hit?.face, 12, (point: any) => viewport.seen(point));
  const first = draft.first && limitLine(limitFeature(draft.first), frame.setup.frame, frame.chart);
  if (typeof first === 'string') return {why:first};
  let why: string | undefined;
  // An edge near the cursor can supply the limit when the visible face is a floor.
  for (const feature of detail.alt ? [edge, face] : [face, edge]) {
    if (!feature) continue;
    const line = limitLine(feature, frame.setup.frame, frame.chart);
    const pick = typeof line === 'string' ? line : first ? limitPair(first, line) : null;
    if (typeof pick !== 'string') return {feature};
    why ??= pick;
  }
  return {why};
}

function hoverParallel(op: any, draft: any, detail: any) {
  const {feature, why} = aimParallel(op, draft, detail);
  draft.hover = feature?.id ?? null;
  S.hover = null;
  showPicks(feature?.shape === 'plane' ? feature.faces : [], feature?.points ? [feature.points] : []);
  lensText(detail, why ?? (feature?.shape === 'plane' ? 'Limit face' : feature ? 'Limit edge' : null), why ? 'why' : 'text');
  viewport.canvas.style.cursor = feature ? 'crosshair' : why ? 'not-allowed' : 'grab';
  syncPlanes();
}

function pickParallel(op: any, draft: any, detail: any) {
  const {feature, why} = aimParallel(op, draft, detail);
  if (!feature) { if (why) toast(why, true); return; }
  if (!draft.first) {
    draft.first = feature.id;
    draft.hover = null;
    update();
    return;
  }
  const live = liveField(op);
  if (!live) return;
  const value = {...limitContainment(live.state.value), source:{kind:'parallelLimits', picks:[draft.first, feature.id]}};
  S.live = null;
  hideLens();
  showPicks();
  edit({type:'toolpath', op}, live.field, value);
  update();
}

function limitContainment(saved: any) {
  return saved?.source?.kind === 'parallelLimits' && ['inside', 'center', 'overhang'].includes(saved.mode)
    ? {mode:saved.mode, offset:saved.offset ?? 0} : {mode:'inside', offset:0};
}

// The open toolpath's live compound field, when it is not Cuts: its control,
// and its value including clicks not yet planned.
export function liveField(op: any) {
  if (S.live?.op !== op.id) return null;
  const field = S.manifest!.fields(op.kind).find((f: any) => f.key === S.live.key);
  const control = field && compound[widgetOf(field)];
  if (!control?.toggle && !control?.pick) return null;
  const key = `${op.id}:${field.key}`;
  const pending = S.pending.get(key);
  const shown = S.pendingFields.has(key) ? withPending(op) : op;
  return {field, control, state:pending ? {value:pending.value} : stateOf(shown.params?.[field.key])};
}

// A point picked for the heights set from the selection (work frame array), saved in the model frame.
function pickPoint(op: any, live: any, point: number[], name: string | null = null) {
  const setup = S.job!.setups.find((s) => s.id === S.doc.opSetup.get(op.id));
  const model = toModel(setup?.frame, point).map((v: number) => Math.round(v * 1e4) / 1e4);
  const draft = `${op.id}:${live.field.key}`;
  const ctx = {kind:S.manifest!.kind(op.kind), readouts:op.readouts};
  const parts = compoundParts(live.control, live.state, ctx, S.drafts.get(draft));
  const result = live.control.pick(parts, live.state, ctx, model, S.live?.slot);
  if (!result.value) { if (result.error) toast(result.error, true); return; }
  if (name) S.pointNames.set(`${op.id}:${S.live?.slot}`, {point:model, name});
  S.drafts.delete(draft);
  S.live = null;
  S.heightGhost = null;
  viewport.setHighlight(selectionFaces());
  update();
  void previewEdit(`Change ${live.field.label}`, (id) => api.editOp(id, op.id, compound.heights.editBody(live.field.key, result.value)));
}

// A height set from a named reference at the picked level, keeping its offset.
function pickFrom(op: any, live: any, from: string) {
  const draft = `${op.id}:${live.field.key}`;
  const ctx = {kind:S.manifest!.kind(op.kind), readouts:op.readouts};
  const parts = compoundParts(live.control, live.state, ctx, S.drafts.get(draft));
  const result = live.control.pickFrom(parts, live.state, ctx, from, S.live?.slot);
  S.drafts.delete(draft);
  S.live = null;
  S.heightGhost = null;
  update();
  if (result.same) return;
  if (!result.value) { if (result.error) toast(result.error, true); return; }
  void previewEdit(`Change ${live.field.label}`, (id) => api.editOp(id, op.id, compound.heights.editBody(live.field.key, result.value)));
}

function toggleLive(op: any, live: any, feature: any) {
  const value = live.control.toggle(live.state, feature, pickName(feature), geoOf(S.doc.opSetup.get(op.id)));
  // A pick the list can't use (a stay-inside pick with no closed outline).
  if (value === undefined) return;
  queueGeometryField(op, live.field, value);
}

// Keep the latest local selection visible through any intervening snapshots.
// An earlier response must never undo a newer click on the same control.
export function queueGeometryField(op: any, field: any, value: any) {
  const key = `${op.id}:${field.key}`;
  const entry = S.pending.get(key);
  if (entry && !entry.sent) { entry.value = value; redraw(); return; }
  const baseRev = field.pickList && !S.preview ? S.job?.rev : null;
  const pending = {value, sent:false, accepted:false, resetValue:field.type === 'bool' ? field.default : undefined};
  S.pending.set(key, pending);
  redraw();
  void previewEdit(`Change ${field.label}`, async (id) => {
    if (baseRev != null && S.preview?.baseRev !== baseRev) {
      throw new Error('The job changed while this geometry was being picked.');
    }
    pending.sent = true;
    const body = pending.value == null ? {reset:[field.key]} : {params:{[field.key]:pending.value}};
    const result = await api.editOp(id, op.id, body);
    if (result?.notice) toast(result.notice);
    return result;
  }).then((result) => {
    pending.accepted = Boolean(result);
    if (S.pending.get(key) === pending) S.pending.delete(key);
    redraw();
  });
}

// ---------- chains drawn on the part ----------

// The picked open chain whose direction arrow is under the cursor, by index.
function arrowAt(op: any, detail: any) {
  const edges = ladderOf(viewport.active)?.edges ?? [];
  if (targetsOf(op).openClosure === 'join') return null;
  const r = viewport.canvas.getBoundingClientRect();
  const chains = chainsFor(withPending(op));
  for (let i = 0; i < chains.length; i++) {
    if (chains[i].closed) continue;
    const arrow = chainPreview(edges, chains[i], false, false).lines.slice(chains[i].edges.length).find((l: any) => l.length === 3);
    if (!arrow) continue;
    const tip = viewport.project(arrow[1]);
    if (Math.hypot(tip.x - (detail.x - r.left), tip.y - (detail.y - r.top)) < 14) return i;
  }
  return null;
}

export function edgeLines(feature: any) {
  const edges = new Set(feature.edges ?? [feature.id]);
  const available = ladderOf(viewport.active)?.edges ?? [];
  return available.filter((edge: any) => edges.has(edge.id)).map((edge: any) => edge.points);
}

// ---------- values read off the part ----------

// The part edge nearest the cursor, its points in the setup frame.
function edgeAtCursor(detail: any) {
  const ladder = ladderOf(viewport.active);
  if (!ladder) return null;
  const r = viewport.canvas.getBoundingClientRect();
  return ladder.nearestEdge((p: any) => viewport.project(p), detail.x - r.left, detail.y - r.top, null, 12, (p: any) => viewport.seen(p));
}

// The point of an edge nearest the cursor and how far along the edge it is.
function pointOnEdge(points: any, detail: any) {
  const r = viewport.canvas.getBoundingClientRect();
  return nearestOnEdge(points, viewport.projectAll(points), detail.x - r.left, detail.y - r.top);
}

// The face feature a pick on the part landed on.
function faceAt(hit: any) {
  if (hit?.face == null) return null;
  const id = String(hit.face);
  return featureById(id.startsWith('face-') ? id : `face-${id}`);
}

// What a click would set a field to, read off the part under the cursor as
// Fusion's selections do: the value, the words the lens shows, and what to
// light. A pick that can't give one says why.
function valueAt(pick: string, detail: any): any {
  if (pick === 'polylineStation') {
    const active = S.valuePick;
    if (S.geometryTab !== active?.op || S.job?.rev !== active.rev) return null;
    const at = pointOnEdge(active.line, detail);
    const rect = viewport.canvas.getBoundingClientRect();
    const projected = at && viewport.project(at.point);
    if (!projected || Math.hypot(projected.x - detail.x + rect.left, projected.y - detail.y + rect.top) > 12) return null;
    return {line:active.line, value:at.at, text:`${num(100 * at.at, 2)}% along`};
  }
  if (pick === 'axialPoint') return axialPointAt(detail);
  if (pick === 'operationPoint') return operationPointAt(detail);
  if (pick === 'finishPoint') return finishPointAt(detail);
  if (pick === 'edgeAngle' || pick === 'startPoint') {
    const edge = edgeAtCursor(detail);
    if (!edge) return null;
    if (pick === 'edgeAngle') {
      const angle = edgeAngle(edge.points);
      return angle == null ? {edge, why:'That edge runs straight up the part. Pick one that runs across it.'}
        : {edge, value:angle, text:`${num(angle, 1)}°`};
    }
    // The start is kept as a place along the picked edge, so it follows the
    // part when the model or the setup changes.
    const place = pointOnEdge(edge.points, detail);
    return place && {edge, value:{edge:edge.id, at:Math.round(place.at * 1e4) / 1e4}, text:`${Math.round(place.at * 100)}% along`};
  }
  // Depth below a traced edge: an edge (a place along it) or a face, kept
  // linked so the planner reads its height on every plan.
  if (pick === 'depthBelow') {
    const edge = edgeAtCursor(detail);
    const place = edge && pointOnEdge(edge.points, detail);
    if (place) return {edge, value:{edge:edge.id, at:Math.round(place.at * 1e4) / 1e4}, text:pickName(edge)};
  }
  const hit = viewport.pick(detail.x, detail.y);
  const face = faceAt(hit);
  if (!hit || !face) return null;
  const name = pickName(face);
  if (pick === 'depthBelow') return {face, value:{face:face.id}, text:name};
  // The deepest place the tool reaches: a face (its lowest point), or with
  // Alt the point clicked. Kept linked, so the stickout follows the stock.
  if (pick === 'reachPoint') {
    if (detail.alt) {
      const setup = S.job!.setups.find((x) => x.id === S.doc.opSetup.get(openOp()?.id));
      const point = toModel(setup?.frame, hit.point.toArray()).map((v: number) => Math.round(v * 1e4) / 1e4);
      return {face, value:{point}, text:`Point on ${name}`};
    }
    return {face, value:{face:face.id}, text:name};
  }
  if (pick === 'faceRadius' || pick === 'faceDiameter') {
    if (!(face.radius > 0)) return {face, why:'Not a round face.'};
    const value = pick === 'faceRadius' ? face.radius : 2 * face.radius;
    return {face, value, text:pick === 'faceRadius' ? `R ${num(value, 3)} mm` : `Ø ${num(value, 3)} mm`};
  }
  if (pick === 'chamferFace') {
    const width = chamferWidth(hit.normal.toArray(), viewport.faceVertices(hit.face));
    return width ? {face, value:width, text:`Width ${num(width, 3)} mm`} : {face, why:'Not a chamfer face.'};
  }
  const slope = faceSlope(hit.normal.toArray());
  return {face, value:slope, text:`${num(slope, 1)}°`};
}

export function startAxialPointPick(op: any, target: 'start' | 'bottom', receive: (point: [number, number, number]) => void) {
  if (S.geometryTab !== op.id || op.orientation) return;
  pauseChain();
  S.cutLive = S.live = S.orientPick = null;
  S.valuePick = {op:op.id, pick:'axialPoint', target, receive};
  update();
}

export function cancelAxialPointPick(opId: string, redraw = true) {
  if (S.valuePick?.op !== opId || S.valuePick.pick !== 'axialPoint') return;
  S.valuePick = null;
  hideLens();
  if (redraw) update();
}

function axialPointAt(detail: any) {
  const op = openOp();
  if (!op || S.geometryTab !== op.id || op.orientation) return null;
  const setupId = S.doc.opSetup.get(op.id);
  const setup = S.job?.setups.find((record) => record.id === setupId);
  const frame = setup?.frame;
  if (!setup?.frame || !frame?.rotation) return {why:'Waiting for the operation frame'};
  const {start, face} = snappedPartPoint(setupId, detail);
  if (!start) return null;
  const value = toWork(frame, toModel(setup.frame, start));
  const text = value.map((coordinate, i) => `${'XYZ'[i]} ${num(coordinate, 3)}`).join(' · ');
  return {value, face, text};
}

// Share the axial point editor’s hole centres, even through an open rim.
// Earlier operation sites are snap candidates, never clearance evidence.
function snappedPartPoint(setupId: string, detail: any, sites: any[] = []) {
  const hit = viewport.pick(detail.x, detail.y);
  const point: number[] | undefined = hit?.point.toArray();
  const ladder = detail.alt ? null : ladderOf(setupId);
  const opening = ladder?.openings.length ? ladder.openingAt(viewport.viewRay(detail.x, detail.y), point) : null;
  const snaps = detail.alt ? [] : [...sites, ...partSnapsNear(partSnaps(setupId), hit?.face ?? null)];
  const rect = viewport.canvas.getBoundingClientRect();
  const cursor = {x:detail.x - rect.left, y:detail.y - rect.top};
  const index = snaps.length ? nearestSnap(snaps, viewport.projectAll(snaps.map((snap: any) => snap.point)), cursor) : null;
  const snap = index != null ? snaps[index] : null;
  return {start:opening?.opening.center ?? snap?.point ?? point, face:opening ?? faceAt(hit)};
}

function priorSites(setup: any, op: any) {
  const index = setup.ops.findIndex((row: any) => row.id === op.id);
  return setup.ops.slice(0, Math.max(0, index)).flatMap((row: any) => {
    const frame = row.orientation ? row.readouts?.selectionFrame : setup.frame;
    if (!pointFrame(frame) || row.status !== 'generated') return [];
    return (row.resolvedTargets?.axialSites ?? []).flatMap((site: any) => {
      const point = [...site.center, site.topZ];
      if (!point3(point)) return [];
      return [{kind:'boxCentre', ref:'model', point:toWork(setup.frame, toModel(frame, point))}];
    });
  });
}

export function startPolylineStationPick(op: any, key: string, points: number[][], receive: (fraction: number) => void) {
  if (S.geometryTab !== op.id || S.job?.planning) return;
  const setup = S.job?.setups.find((record) => record.id === S.doc.opSetup.get(op.id));
  if (!setup?.frame) return;
  const active = S.valuePick?.op === op.id && S.valuePick?.key === key;
  pauseChain();
  S.cutLive = S.live = S.orientPick = S.heightGhost = null;
  S.valuePick = active ? null : {op:op.id, pick:'polylineStation', key, rev:S.job?.rev,
    line:points.map((point) => toWork(setup.frame, point)), receive};
  if (active) showPicks();
  update();
}

function finishFields(op: any) {
  return op ? S.manifest!.fields(op.kind).filter((f: any) => f.pick === 'finishPoint') : [];
}

function finishPointPicking(op: any) {
  const pick = S.valuePick;
  return op && pick?.op === op.id && pick.pick === 'finishPoint' && pick.rev === S.job?.rev
    && finishFields(op).some((f: any) => f.key === pick.key && stepOpen(f.step)) && pick;
}

function finishPointAt(detail: any) {
  const op = openOp();
  const pick = finishPointPicking(op);
  if (!pick) return null;
  const setup = S.job?.setups.find(item => item.id === viewport.active);
  if (!setup || !pointFrame(setup.frame)) return null;
  const precise = finishFields(op).some((f: any) => f.key === pick.key && f.precisePoint);
  const hit = precise ? null : viewport.pick(detail.x, detail.y);
  const snapped = precise && snappedPartPoint(setup.id, detail, priorSites(setup, op));
  const work = snapped ? snapped.start : hit?.point?.toArray();
  if (!point3(work)) return null;
  // The viewport has already undone the displayed index in its hit test.
  const point = finishPoint(toModel(setup.frame, work));
  if (!point) return null;
  const saved = point.map(v => Math.round(v * 1e4) / 1e4) as [number, number, number];
  return {face:snapped ? snapped.face : faceAt(hit), value:{point:saved}, text:pointText(saved)};
}

function operationPointFrames(op: any) {
  if (!op || S.job?.planning || S.edits.size) return null;
  const setup = S.job?.setups.find((item) => item.id === S.doc.opSetup.get(op.id))?.frame;
  const chart = op.orientation ? op.readouts?.selectionFrame : setup;
  return pointFrame(setup) && pointFrame(chart) ? {setup, chart} : null;
}

export function startOperationPointPick(op: any, key: string, receive: (point: [number, number]) => void) {
  const active = S.valuePick?.op === op.id && S.valuePick?.key === key
    && S.valuePick.pick === 'operationPoint';
  if (S.geometryTab !== op.id) return;
  if (!active && !operationPointFrames(openOp())) {
    toast('Waiting for the operation frame. Use the X and Y entries or pick after planning.', true);
    return;
  }
  pauseChain();
  S.cutLive = S.live = S.orientPick = S.heightGhost = null;
  S.valuePick = active ? null : {op:op.id, pick:'operationPoint', key, rev:S.job?.rev, receive};
  if (active) showPicks();
  update();
}

function operationPointAt(detail: any) {
  const op = openOp();
  if (!op || S.geometryTab !== op.id || S.valuePick?.rev !== S.job?.rev) return null;
  const frames = operationPointFrames(op);
  if (!frames) return {why:'Waiting for the operation frame.'};
  const edge = edgeAtCursor(detail);
  const place = edge && pointOnEdge(edge.points, detail);
  const hit = place ? null : viewport.pick(detail.x, detail.y);
  const point = place?.point ?? hit?.point?.toArray();
  if (!point3(point)) return null;
  const [x, y] = toWork(frames.chart, toModel(frames.setup, point));
  if (!Number.isFinite(x) || !Number.isFinite(y)) return {why:'That point could not be placed in the operation frame.'};
  return {value:[x, y], edge:place && edge, face:faceAt(hit), text:`X ${num(x, 3)} · Y ${num(y, 3)}`};
}

function pickValue({op:opId, key, pick, receive}: any, detail: any) {
  const at = valueAt(pick, detail);
  if (!at) return;
  if (at.why) { toast(at.why, true); return; }
  S.valuePick = null;
  viewport.setLines();
  viewport.setHighlight(selectionFaces());
  hideLens();
  if (pick === 'axialPoint' || pick === 'polylineStation' || pick === 'operationPoint') { receive(at.value); update(); return; }
  const op = S.doc.ops.get(opId);
  const field = op && S.manifest!.fields(op.kind).find((f: any) => f.key === key);
  if (pick === 'finishPoint') edit({type:'toolpath', op}, field, at.value);
  else void previewEdit(`Change ${field?.label ?? key}`, (id) => api.editOp(id, opId, {params:{[key]:at.value}}));
  update();
}

// The tool axis takes the individual edge near the cursor or the face under
// it. The operation's geometry selection mode does not limit this pick.
function directionAim(detail: any) {
  const face = viewport.pick(detail.x, detail.y)?.face;
  const r = viewport.canvas.getBoundingClientRect();
  const edge = ladderOf(viewport.active)?.nearestEdge((p: any) => viewport.project(p), detail.x - r.left,
    detail.y - r.top, face, 6, (p: any) => viewport.seen(p));
  return {edge, face};
}

function pickOrientation(detail: any) {
  const pick = S.orientPick;
  if (!pick || pick.phase !== 'ready') return;
  const {edge, face} = directionAim(detail);
  const body = edge ? {edge:edge.id} : face != null ? {face:`face-${String(face).replace(/^face-/, '')}`} : null;
  if (!body) return;
  void orient(pick.op, body, 'Set the tool direction', pick);
}

// ---------- picking a zero ----------

// Whether a click in the view picks the open setup's zero.
export function zeroPicking() {
  return Boolean(S.zeroPick) && S.panel?.kind === 'setup' && viewport.active === S.zeroPick;
}

// The snaps of the setup being zeroed. Mid-height snaps only when the
// server's Z zero offers a middle.
function zeroSnaps() {
  const setup = S.job?.setups.find((x) => x.id === S.zeroPick);
  if (!setup) return [];
  const box = S.snapBox ?? 'stock';
  if (box === 'point') return S.partNear ?? [];
  const z = S.manifest!.entity('setup').fields.find((f: any) => f.write?.path === 'origin.z');
  return setupSnaps(setup, {middle:Boolean(z?.choices?.some((c: any) => c.value === 'center'))}).filter((x: any) => x.ref === box);
}

// The part's edge snaps for a setup (ends, middles, hole and arc centres),
// worked out once per set of features.
const partSnapCache = new WeakMap();
function partSnaps(setupId: string) {
  const features = S.features.get(setupId);
  if (!features) return [];
  if (!partSnapCache.has(features)) partSnapCache.set(features, edgeSnaps(features.filter((f) => Array.isArray(f.points))));
  return partSnapCache.get(features);
}

// The part snaps to offer with the cursor here: hole centres always, and
// those round the face under it. Kept, so the markers drawn are the ones
// picked from.
function nearPart(setupId: string, hit: any) {
  S.partNear = partSnapsNear(partSnaps(setupId), hit?.face ?? null);
  return S.partNear;
}

// While the Bodies panel is open, the bodies of the file the job does not
// machine are drawn as they are modelled: the stock and fixture bodies in
// their colours, the one under the pointer or just picked lit.
export function syncBodies() {
  const shown = S.panel?.kind === 'bodies' && (S.bodies?.bodies?.length ?? 0) > 1;
  const sel = S.bodies?.selection ?? {};
  viewport.setBodyLook({shown, stock:sel.stock, fixture:sel.fixture, hot:S.bodyHot});
  if (!shown) return;
  const id = S.jobId!, setup = viewport.active;
  const key = JSON.stringify([S.sceneKey, sel]);
  const s = viewport.setup(setup);
  if (s.bodiesKey === key) return;
  s.bodiesKey = key;
  api.mesh(id, 'bodies', setup || undefined)
    .then((bytes) => { if (S.jobId === id && s.bodiesKey === key) return viewport.setBodies(setup, bytes); })
    .catch(() => { if (s.bodiesKey === key) s.bodiesKey = null; });
}

export function syncSnaps() {
  syncBodies();
  if (S.panel?.kind === 'bodies') { viewport.setSnaps([], null, []); return; }
  const op = heightPicking();
  if (op) { viewport.setSnaps(heightSnaps(op), S.snapHot); return; }
  const finishing = openOp();
  const fields = finishFields(finishing).filter((f: any) => stepOpen(f.step));
  if (fields.length && !S.playing && !S.inspection) {
    const setup = S.job?.setups.find(item => item.id === viewport.active);
    const params = withPending(finishing).params;
    const marks = fields.flatMap(({key, pointRole}: any) => {
      const point = finishPoint(stateOf(params?.[key]).value);
      const start = pointRole === 'start';
      return setup?.frame && point ? [{
        point:toWork(setup.frame, point), kind:start ? 'faceCentre' : 'edgeMid', ref:start ? 'model' : 'fixture',
      }] : [];
    });
    if (setup && pointFrame(setup.frame) && fields.some((f: any) => f.precisePoint && S.valuePick?.key === f.key)) {
      marks.push(...priorSites(setup, finishing));
    }
    if (marks.length) { viewport.setSnaps(marks); return; }
  }
  if (!zeroPicking()) { viewport.setSnaps(stockHandles(), S.stockHot ?? null, stockBox()); return; }
  const setup = S.job!.setups.find((x) => x.id === S.zeroPick)!;
  const box = S.snapBox ?? 'stock';
  viewport.setSnaps(zeroSnaps(), S.snapHot, box === 'point' ? [] : [{box:box === 'stock' ? setup.stockBounds : setup.partBounds, ref:box}]);
}

// While the Stock tab is open, the stock is drawn round the part, as it
// will be after a handle drag still under way. Outside setup the stock
// envelope is an optional reference, separate from remaining material.
function stockBox() {
  const panel = S.panel?.kind === 'setup' && S.panel.tab === 'stock' ? setupOf() : null;
  const setup = panel || (S.panel?.kind === 'setup' || viewport.layers.guides) && S.job?.setups.find((x) => x.id === viewport.active);
  if (!setup?.stockBounds) return [];
  const stock = stockNow();
  if (panel && S.job?.setups[0]?.id === panel.id) {
    return [{...stockHandleGeometry(setup, stock), ref:'stock'}];
  }
  const axis = stock.mode === 'cylinder' ? axisMapOf(setup.frame?.rotation).findIndex(({k}: any) => k === 'xyz'.indexOf(stock.axis ?? 'z')) : null;
  return [{box:setup.stockBounds, ref:'stock', axis}];
}

// What is under the cursor while picking a zero: the nearest snap on screen,
// or else the point on the part.
function zeroAim(detail: any) {
  const point = (S.snapBox ?? 'stock') === 'point';
  const under = point ? viewport.pick(detail.x, detail.y) : null;
  if (point) nearPart(S.zeroPick, under);
  const snaps = zeroSnaps();
  const r = viewport.canvas.getBoundingClientRect();
  const at = nearestSnap(snaps, viewport.projectAll(snaps.map((s: any) => s.point)), {x:detail.x - r.left, y:detail.y - r.top});
  if (at != null) return {index:at, snap:snaps[at]};
  return under ? {hit:under} : {};
}

function zeroHover(detail: any) {
  const aim: any = zeroAim(detail);
  const hot = aim.index ?? null;
  const shown = (S.snapBox ?? 'stock') === 'point' ? S.partNear : null;
  if (hot !== S.snapHot || shown !== S.partShown) { S.snapHot = hot; S.partShown = shown; syncSnaps(); }
  viewport.setMarker(aim.hit && !aim.snap ? aim.hit.point : null);
  const text = aim.snap ? aim.snap.label : aim.hit ? 'Point on the part' : '';
  S.hover = null;
  viewport.canvas.style.cursor = text ? 'crosshair' : 'grab';
  lensText(detail, text || null, 'text', 'Click to put the zero here');
}

// Puts the zero where the click aims: a snap writes its box point, so the
// zero follows the box; a point on the part writes that model point.
function pickZero(detail: any) {
  const aim: any = zeroAim(detail);
  const setup = S.job!.setups.find((x) => x.id === S.zeroPick);
  if (!setup || !aim.snap && !aim.hit) return;
  const at = aim.snap?.origin ? null : aim.snap ? aim.snap.point : aim.hit.point.toArray();
  const origin = at ? {custom:toModel(setup.frame, at).map((v: number) => Math.round(v * 1e4) / 1e4)} : snapOrigin(aim.snap);
  S.zeroPick = null;
  S.snapHot = null;
  viewport.setMarker(null);
  hideLens();
  const n = S.job!.setups.indexOf(setup) + 1;
  void enqueue(`Set Setup ${n}'s zero`, (id) => api.commands(id, [{action:'setupSettings', target:setup.id, body:{origin}}]));
  update();
}

// ---------- the setup's axes and stock handles ----------

// Over a stock handle the cursor says it drags, and the handle lights.
function stockHover(detail: any) {
  const handles = stockHandles();
  if (!handles.length) return false;
  const r = viewport.canvas.getBoundingClientRect();
  const hot = nearestSnap(handles, viewport.projectAll(handles.map((hnd: any) => hnd.point)), {x:detail.x - r.left, y:detail.y - r.top}) ?? null;
  if (hot !== S.stockHot) { S.stockHot = hot; syncSnaps(); }
  if (hot == null) return false;
  hideLens();
  viewport.canvas.style.cursor = 'grab';
  return true;
}

// A press on a stock handle starts sizing the stock with it.
export function grabAt(x: number, y: number) {
  const handles = stockHandles();
  if (!handles.length) return null;
  const r = viewport.canvas.getBoundingClientRect();
  const at = nearestSnap(handles, viewport.projectAll(handles.map((hnd: any) => hnd.point)), {x:x - r.left, y:y - r.top});
  if (at == null) return null;
  const hnd = handles[at];
  const [p0, p1] = viewport.projectAll([hnd.point, hnd.next]);
  return {...hnd, x, y, px:[(p1.x - p0.x) / 10, (p1.y - p0.y) / 10]};
}

export function onGrab({grab, x, y, done}: any) {
  const [px, py] = grab.px, len = px * px + py * py;
  if (len < 1e-6) return;
  const travel = ((x - grab.x) * px + (y - grab.y) * py) / len;
  const {box, value} = resizeStockPreview(grab, travel);
  S.stockDrag = done ? null : {box, key:grab.key, value};
  if (done && value !== grab.value) panelNumber(grab.key, value);
  syncSnaps();
  redraw();
}

// A face or edge clicked while an axis is armed sets that axis. In X + Y
// the X waits for the Y, since together they make Z.
const AXIS_NEXT: Record<string, Record<string, string>> = {zx:{z:'x'}, zy:{z:'y'}, xy:{x:'y'}};
function pickSetupAxis(aim: any) {
  const edge = aim.feature && S.manifest!.feature(aim.feature.kind).address === 'edges' ? String(aim.feature.id) : null;
  const face = aim.hit?.face != null ? String(aim.hit.face) : null;
  const pick = edge ? (edge.startsWith('edge-') ? edge : `edge-${edge}`) : face ? (face.startsWith('face-') ? face : `face-${face}`) : null;
  const setup = setupOf();
  if (!pick || !setup) return;
  if (S.armed === 'a') {
    pickSetupAxisDone();
    void aFromPick(setup, pick);
    return;
  }
  const mode = S.orient.get(setup.id) ?? 'zx';
  const axis = S.armed!;
  const next = AXIS_NEXT[mode]?.[axis] ?? null;
  if (mode === 'xy' && axis === 'x') { S.pendingX = pick; S.armed = 'y'; update(); return; }
  const body = mode === 'xy' && axis === 'y' && S.pendingX ? {x:{pick:S.pendingX}, y:{pick}} : {[axis]:{pick}};
  pickSetupAxisDone();
  S.armed = next;
  void editSetup(`${axis.toUpperCase()} from the part`, body);
  update();
}

// While an axis is armed, the edge near the cursor or else the face under
// it lights up: what a click would aim the axis along.
function axisHover(detail: any) {
  hideLens();
  S.hover = null;
  const aim = aimAtCursor(detail);
  const edge = aim.feature && S.manifest!.feature(aim.feature.kind).address === 'edges';
  viewport.setLines(edge ? edgeLines(aim.feature) : []);
  viewport.setHighlight(selectionFaces(), !edge && aim.hit?.face != null ? [aim.hit.face] : []);
  viewport.canvas.style.cursor = aim.hit || edge ? 'crosshair' : 'grab';
}

// ---------- height planes ----------

// The open toolpath's heights: its control, its value, its readout and the
// frame of the setup it belongs to. Null when it takes no heights.
export function heightsOf(op: any) {
  const field = S.manifest!.fields(op.kind).find((f: any) => compound[widgetOf(f)] === compound.heights);
  if (!field) return null;
  const setup = S.job!.setups.find((s) => s.id === S.doc.opSetup.get(op.id));
  return {field, block:S.manifest!.kind(op.kind)?.schema?.heights, value:stateOf(op.params?.[field.key]).value,
    readout:op.readouts?.[field.key], frame:setup?.frame};
}

function limitPlanes(op: any) {
  if (!op || S.doc.opSetup.get(op.id) !== viewport.active || !stepOpen(opPickStep())) return [];
  const current = withPending(op);
  const fields = S.manifest!.fields(op.kind).filter((field: any) => {
    const control = compound[widgetOf(field)];
    return field.editable && (control === compound.boundary || control === compound.containment);
  });
  const value = (field: any) => stateOf(current.params?.[field?.key]).value;
  const draft = parallelPick(op);
  const saved = draft ? value(fields.find((field: any) => field.key === S.live.key))
    : fields.map(value).find((entry: any) => entry?.source?.kind === 'parallelLimits'
      || entry?.source?.kind === 'rectangle' || Number.isFinite(entry?.minX));
  if (!saved && !draft) return [];
  const frame = limitFrame(op);
  if (!frame) return [];
  const {setup, chart, stock} = frame;
  const work = (points: any[]) => points.map(point => toWork(setup.frame, toModel(chart, point)));
  const source = saved?.source;
  if (draft || source?.kind === 'parallelLimits') {
    if (!stock) return [];
    const first = draft ? draft.first ?? draft.hover : source.picks?.[0];
    const next = draft ? draft.first && draft.hover : source.picks?.[1];
    if (!first) return [];
    const a = limitLine(limitFeature(first), setup.frame, chart);
    const b = next ? limitLine(limitFeature(next), setup.frame, chart) : null;
    if (typeof a === 'string' || typeof b === 'string') return [];
    const tool = S.job!.toolLibrary?.find((entry: any) => entry.id === current.toolId);
    const {mode, offset} = limitContainment(saved);
    const overlay = limitOverlay(a, b, stock, mode, offset, tool?.diameter / 2);
    if (!overlay) return [];
    const {lines, centers, corners} = overlay;
    return [
      {corners:work(lines.flat()), triangles:[], loops:[], lines:lines.map(work),
        color:'#f6be6c', label:'Picked limits', strong:true},
      ...(corners.length ? [{corners:work(corners), loops:[], lines:centers.map(work),
        color:'#8fd6ff', label:'Cutter-center limits'}] : []),
    ];
  }
  const rect = source?.kind === 'rectangle' ? source : saved;
  if (!rect || ![rect.minX, rect.maxX, rect.minY, rect.maxY].every(Number.isFinite)) return [];
  const z = stock?.max?.[2] ?? setup.partBounds?.max?.[2];
  if (!Number.isFinite(z)) return [];
  const corners = work([[rect.minX, rect.minY, z], [rect.maxX, rect.minY, z], [rect.maxX, rect.maxY, z], [rect.minX, rect.maxY, z]]);
  return [{corners, triangles:[], color:'#8fd6ff', label:source ? 'Machining boundary' : 'Cutter-center limits'}];
}

// While the step holding the open toolpath's heights is open, its planes cross
// the part: one per height, the hovered or picked one stronger, plus the
// level under the cursor while picking.
export function syncPlanes() {
  const op = editingOp();
  const info = op && S.doc.opSetup.get(op.id) === viewport.active && heightsOf(withPending(op));
  const limits = limitPlanes(op);
  if (syncDial()) {
    viewport.setPlanes([]);
    S.planeTags = [];
    placeTags();
    return;
  }
  const chart = info && stepOpen(info.field.step) && info.readout?.chart;
  if (!chart) {
    viewport.setPlanes(limits);
    viewport.setTurn(null);
    S.planeTags = limits;
    placeTags();
    return;
  }
  // A toolpath at a rotary index shows the part turned the way the rotary
  // presents it, so its heights sit above the part as they do on the machine.
  const setup = S.job!.setups.find((x) => x.id === S.doc.opSetup.get(op.id));
  const line = setup?.rotaryAxis;
  const angle = line?.direction && indexTurn(chart, info.frame?.rotation, line.direction);
  if (angle) {
    const point = toWork(info.frame, line.point);
    const tip = toWork(info.frame, line.point.map((v: number, i: number) => v + line.direction[i]));
    viewport.setTurn({point, direction:tip.map((v: number, i: number) => v - point[i]), angle});
  } else viewport.setTurn(null);
  const live = S.live?.op === op.id ? S.live.slot : null;
  const work = (points: any[]) => points.map((c) => toWork(info.frame, c));
  // A surface in the setup's work frame: planes, cylinders about the rotary
  // or a sphere about the pivot.
  const surface = (row: any, z: number) => {
    const s = heightSurface(chart, row, z, info.readout.levels);
    return {corners:work(s.corners), triangles:work(s.triangles), loops:s.loops.map(work), lines:s.lines.map(work)};
  };
  const rows = heightLevels(info.block, info.value, info.readout);
  const bottom = rows.find((row: any) => row.key === 'bottom');
  if (line && !radial(chart) && bottom?.z != null && info.field.editable !== false
      && !S.live && Number.isFinite(info.readout.levels?.stockTop)) {
    bottom.draggable = true;
    if (S.bottomDrag?.op === op.id) bottom.z = S.bottomDrag.z;
  }
  const planes = rows.filter((row: any) => row.z != null).map((row: any) => ({
    ...surface(row, row.z), draggable:row.draggable, key:row.key, color:row.color, label:row.label, text:levelText(row),
    strong:S.heightHover === row.key || live === row.key,
  }));
  const ghost = S.heightGhost?.op === op.id && rows.find((row: any) => row.key === S.heightGhost.key);
  if (ghost) planes.push({...surface({...ghost, surface:null}, S.heightGhost.z), color:ghost.color, ghost:true, strong:true,
    label:ghost.label, text:levelText({z:S.heightGhost.z, radial:radial(chart)})});
  planes.push(...limits);
  viewport.setPlanes(planes);
  S.planeTags = planes;
  placeTags();
}

// A pointer drag previews the bottom locally. Only release edits the job.
export function dragBottom(e: PointerEvent) {
  const op = openOp();
  const info = op && heightsOf(withPending(op));
  if (!info || e.button !== 0 || S.bottomDrag) return;
  const {field, value, block, readout, frame} = info;
  const start = heightLevels(block, value, readout).find((row: any) => row.key === 'bottom')?.z;
  if (start == null || !readout?.chart) return;
  const axis = viewport.projectAll([start, start + 1].map((z) =>
    toWork(frame, chartToModel(readout.chart, [0, 0, z]))));
  const at = (p: PointerEvent) => dragLevel(start, axis, p.clientX - e.clientX, p.clientY - e.clientY);
  if (at(e) == null) return;
  const job = S.jobId, rev = S.job?.rev;
  // Rows reorder as the plane crosses other heights. Keep capture on
  // their stationary container, even when a row moves in the DOM.
  const overlay = (e.currentTarget as HTMLElement).parentElement!;
  e.preventDefault();
  overlay.setPointerCapture(e.pointerId);
  const move = (p: PointerEvent) => {
    if (p.pointerId !== e.pointerId) return;
    S.bottomDrag = {op:op.id, z:at(p)};
    syncPlanes();
  };
  const finish = (p: PointerEvent) => {
    if (p.pointerId !== e.pointerId) return;
    window.removeEventListener('pointermove', move);
    window.removeEventListener('pointerup', finish);
    window.removeEventListener('pointercancel', finish);
    window.removeEventListener('lostpointercapture', finish);
    S.bottomDrag = null;
    syncPlanes();
    const z = at(p);
    if (p.type !== 'pointerup' || Math.hypot(p.clientX - e.clientX, p.clientY - e.clientY) < 2 || z === start || z == null || S.jobId !== job ||
        S.job?.rev !== rev || openOp()?.id !== op.id || !stepOpen(field.step)) return;
    const heights = movedBottom(value, readout.levels.stockTop, start, z, heightSlots(block, readout).find((slot: any) => slot.key === 'bottom'));
    S.drafts.delete(`${op.id}:${field.key}`);
    // The queue sends it to the job dragged on, or to the preview made of it.
    void previewEdit('Move bottom height', (id) => api.editOp(id, op.id, compound.heights.editBody(field.key, heights)));
  };
  window.addEventListener('pointermove', move);
  window.addEventListener('pointerup', finish);
  window.addEventListener('pointercancel', finish);
  window.addEventListener('lostpointercapture', finish);
  move(e);
}

// Stack the labels near the plane edges. If the nearest column crosses the
// camera controls, choose the nearer of a column below and one to their left.
export function placeTags() {
  const tags = S.planeTags ?? [];
  if (!tags.length) { if (tagsSig.value) tagsSig.value = null; return; }
  const r = viewport.canvas.getBoundingClientRect();
  const [right, bottom] = viewport.editorInset ?? [0, 0];
  const margin = 10, clearance = 8;
  const width = S.tagWidth ?? 150;
  const half = (S.tagHeight ?? 24) / 2;
  const gap = 2 * half + 4;
  const order = tags.map((tag: any) => ({tag, at:viewport.projectAll(tag.corners)
    .filter((p: any) => !p.behind)
    .reduce((best: any, p: any) => !best || p.x > best.x ? p : best, null)}))
    .filter((row: any) => row.at).sort((a: any, b: any) => a.at.y - b.at.y);
  if (!order.length) { tagsSig.value = null; return; }

  const top = margin + half;
  const stack = gap * (order.length - 1);
  const floor = Math.max(top + stack, r.height - bottom - margin - half);
  const x = Math.max(margin, Math.min(Math.max(...order.map((row: any) => row.at.x)) + 28,
    r.width - right - margin - width));
  const pack = (start: number) => {
    let last = start - gap;
    return order.map(({tag, at}: any, i: number) => {
      const y = last = Math.max(last + gap, Math.min(at.y, floor - (order.length - 1 - i) * gap));
      return {key:tag.key, draggable:tag.draggable, label:tag.label, text:tag.text, color:tag.color,
        strong:Boolean(tag.strong), ghost:Boolean(tag.ghost), ax:Math.min(at.x, r.width - margin), ay:at.y, y};
    });
  };
  let column = x, rows = pack(top);
  const nav = viewport.canvas.parentElement?.querySelector('.navstack')?.getBoundingClientRect();
  if (nav && x < nav.right - r.left + clearance && x + width > nav.left - r.left - clearance) {
    const navTop = nav.top - r.top - clearance, navBottom = nav.bottom - r.top + clearance;
    if (rows.some((row: any) => row.y + half > navTop && row.y - half < navBottom)) {
      const start = navBottom + half;
      const left = nav.left - r.left - clearance - width;
      const below = start + stack <= floor ? pack(start) : null;
      const displacement = below ? below.reduce((sum: number, row: any, i: number) => sum + row.y - rows[i].y, 0) / rows.length : Infinity;
      if (below && (left < margin || displacement <= x - left)) rows = below;
      else if (left >= margin) column = left;
    }
  }
  const next = {w:r.width, h:r.height, x:column, rows};
  const before = tagsSig.value;
  if (JSON.stringify(before) !== JSON.stringify(next)) tagsSig.value = next;
}

// While a height is being picked, the level under the cursor with the
// height's offset, and what the lens says about it.
function heightHover(op: any, hit: any, detail: any) {
  const info = heightsOf(op);
  const chart = info?.readout?.chart;
  const aim = chart && detail ? heightSnapAt(op, info, detail) : null;
  const hot = aim?.index ?? null;
  if (hot !== S.snapHot || S.partNear !== S.partShown) { S.snapHot = hot; S.partShown = S.partNear; syncSnaps(); }
  if (!chart || !hit && !aim) {
    S.heightGhost = null;
    syncPlanes();
    // Before the plan gives levels, the face under the cursor still lights.
    viewport.setHighlight(selectionFaces(), hit?.face != null ? [hit.face] : []);
    const face = faceAt(hit);
    return face ? pickName(face) : null;
  }
  const key = S.live.slot;
  const ctx = {kind:{schema:{heights:info.block}}, readouts:{heights:info.readout}};
  const parts = compoundParts(compound.heights, {value:info.value}, ctx, S.drafts.get(`${op.id}:${info.field.key}`));
  const patch = compound.heights.referencePatch(parts, ctx, key, aim?.ref?.value ?? 'selection');
  const offset = Number(patch[`${key}.offset`] ?? parts[`${key}.offset`]) || 0;
  const {at, what} = aim ?? snapHeight(info, hit);
  viewport.setHighlight(selectionFaces(), !aim && hit?.face != null ? [hit.face] : []);
  S.heightGhost = {op:op.id, key, z:at + offset};
  syncPlanes();
  const row = heightLevels(info.block, info.value, info.readout).find((r: any) => r.key === key);
  const name = radial(info.readout.chart) ? 'R' : 'Z';
  return `${row?.label ?? 'Height'} · ${what} · ${name} ${levelText({z:at})}${offset ? ` ${offset > 0 ? '+' : '−'} ${levelText({z:Math.abs(offset)})} → ${levelText({z:at + offset})}` : ''} · Click to use`;
}

// While a height is being picked, the corners, top and bottom centres and
// middles of the stock and model boxes snap too.
function heightPicking() {
  const op = S.live?.slot && openOp();
  return op && S.live.op === op.id && heightsOf(op)?.readout?.chart ? op : null;
}

function heightSnaps(op: any) {
  const setup = S.job!.setups.find((x) => x.id === S.doc.opSetup.get(op.id));
  return [...setupSnaps(setup).filter((x: any) => x.kind === 'corner' || x.kind === 'boxCentre' || x.kind === 'faceCentre' && x.origin.z !== 'center'),
    ...S.partNear ?? []];
}

// The box snap under the cursor, with the level it gives and the named
// reference at that level, when the height can come from one (stock top,
// model bottom...), so the height follows the box.
function heightSnapAt(op: any, info: any, detail: any) {
  nearPart(S.doc.opSetup.get(op.id), viewport.pick(detail.x, detail.y));
  const snaps = heightSnaps(op);
  const r = viewport.canvas.getBoundingClientRect();
  const index = nearestSnap(snaps, viewport.projectAll(snaps.map((x: any) => x.point)), {x:detail.x - r.left, y:detail.y - r.top});
  if (index == null) return null;
  const snap = snaps[index];
  const model = toModel(info.frame, snap.point);
  const at = levelAt(info.readout.chart, model);
  const slot = info.block?.heights?.find((x: any) => x.key === S.live.slot);
  const levels = info.readout.levels ?? {};
  const ref = slot?.references.find((x: any) => levels[x.value] != null && Math.abs(levels[x.value] - at) < 1e-3) ?? null;
  return {index, snap, model, at, ref, what:ref ? ref.label : `${snap.label} (a fixed point)`};
}

// The level a click on the part sets. A flat face gives its own level. A
// sloped or upright face spans many levels, so the pick snaps to its top or
// bottom edge, whichever the cursor is nearer.
function snapHeight(info: any, hit: any) {
  const chart = info.readout.chart;
  const level = (p: number[]) => levelAt(chart, toModel(info.frame, p));
  const raw = hit.point.toArray();
  const at = level(raw);
  const vertices = hit.face == null ? [] : viewport.faceVertices(hit.face);
  if (!vertices.length) return {point:raw, at, what:'Point'};
  const levels = vertices.map(level);
  const lo = Math.min(...levels), hi = Math.max(...levels);
  if (hi - lo < 1e-4) return {point:raw, at:lo, what:'Flat face'};
  const top = hi - at <= at - lo;
  const z = top ? hi : lo;
  return {point:vertices[levels.indexOf(z)], at:z, what:top ? 'Top edge of this face' : 'Bottom edge of this face'};
}
