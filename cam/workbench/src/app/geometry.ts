// The Geometry tab's face sets and edge chains on the real part: the
// operation's draft (drawn by ui/GeometryEditor.tsx from lib/geometryEdit.ts),
// what a click on the part does to it, saving it, and what the part shows.
// The draft is the only copy of an item being picked: the toolpath's
// targets change only when it is added or saved, and a save the server
// refuses leaves the draft as it was, with why.
import { api } from '../api.ts';
import { explicitTargets, scopeOf, scopeTargets, selectedScope, selectionReset } from '../../contracts/construct.js';
import { chainEnds, chainPreview, chainSources } from '../../contracts/chains.js';
import { RUNG_WORDS, type Ladder } from '../../contracts/ladder.js';
import { closingChoices, fitWallRun, floorEdges, openWallRuns, planClosedContourPick, planContourLoopPick, planEdgePick, type Closure, type EdgePick } from '../lib/chainRoute.ts';
import { applyDraft, asModel, capsOf, coplanarWith, emptyContourPick, faceContourEdges, faceKey, flipChainSide, hasOtherContourTargets, heldEdges, heldFaces, idleEditor, itemsOf, pickChain, pickFaces, pickWallRun, proposeFloor, ready, redoPick, replacesGeometry, reverseDraft, reverseRow, sceneOf, seatCompletion, sectorAngle, startDraft, undoPick, wrappedEnds,
  type Caps, type Chain, type ContourPick, type Draft, type Editor, type FaceId, type ItemKind, type Items, type Known, type LoopFilter, type TargetEdit } from '../lib/geometryEdit.ts';
import type { GeometryHover } from '../ui/GeometryEditor.tsx';
import { S, lensSig, viewport } from './state.ts';
import { previewEdit } from './preview.ts';
import { activeChain, pauseChain } from './chains.ts';
import { opAction, withPending, writeDirection } from './edits.ts';
import { indexes } from './inspect.ts';
import { canvasPoint, facesOf, floorContourProblem, hideLens, ladderOf, pickAxes, pickName, pickProblem, setTargets, showPicks, targetsOf } from './picking.ts';
import { addChoices, featureModes, geometrySpec, selectionMeaning, selectionWord, type GeometryRole } from '../lib/geometryFlow.ts';
import { chainRole, geometryRole, guideRoles, primaryRole } from '../../contracts/geometry.js';
import { ADDITIONAL_AXIAL_STOCK, changeGroupOverride, groupAtFace, groupKey, hasDuplicateGroup, selectableFaces, surfaceActions, surfaceKey,
  type GeometryGroup, type GroupOverride, type GroupParam, type SurfaceAction } from '../lib/geometryGroups.ts';
import { update } from './view.ts';
import type { Job } from '../types.ts';

export function geometryEditor(op: any): Editor {
  return S.geometryEditors.get(op.id)?.editor ?? idleEditor;
}

export const geometrySaving = (op: any) => S.geometrySaves.has(op.id);

// Ordinary planning snapshots replace the operation objects. A draft is
// tied to its authored selection, setup and model, across those snapshots
// and across a preview fork. Attaching another job resets the editor map.
function geometryContext(op: any): string {
  const setupId = S.doc.opSetup.get(op.id);
  const setup = S.job?.setups.find(({id}) => id === setupId);
  const file = S.job?.file;
  const role = primaryRole(S.manifest?.kind(op.kind)?.schema?.targets) as GeometryRole | undefined;
  return JSON.stringify([file?.sha256, file?.modelBounds, setupId, setup?.frame,
    op.kind, op.orientation, selectionMeaning(role, op.params), op.targets, targetsOf(op)]);
}

export function reconcileGeometryEditors() {
  for (const [id, entry] of S.geometryEditors) {
    const op = S.doc.ops.get(id);
    if (op && geometryContext(op) === entry.context) continue;
    S.geometryEditors.delete(id);
    if (S.geoHover?.op === id) S.geoHover = null;
    if (S.geometryTab === id) S.geoAim = null;
  }
}

// Read the same replacement that Apply submits, including borrowed chains.
// A snapshot can replace the job while a pick survives. A result is visible
// only to its own draft, source geometry, job and published revision.
type Position = [number, number, number];
interface Boundary {
  pending?: boolean, error?: string,
  components?: {outer:Position[], holes:Position[][]}[],
  returns?: {chainIndex:number, points:Position[], end:number}[],
}
type BoundaryObservation = {key:string, abort:AbortController, result?:Boundary};
const boundaries = new WeakMap<Draft, BoundaryObservation>();
let boundaryVisit = 0;

// A different pane or operation can take the view before Preact disposes
// of the old observer. Retire its result synchronously.
export function leaveBoundary(opId: string) {
  boundaryVisit++;
  const draft = S.geometryEditors.get(opId)?.editor.draft;
  if (!draft) return;
  boundaries.get(draft)?.abort.abort();
  boundaries.delete(draft);
}

export function boundaryRequest(op: any) {
  const {draft} = geometryEditor(op);
  const job = S.job;
  if (!job || !draft?.chain || !geometryCaps(op).closures.length) return null;
  const items = geometryItems(op);
  // The method applies to every open chain in the resulting operation.
  // A closed row can still alter the area bounded by a different open row.
  if (draft.chain.closed && !items.chains.some((chain, i) => i !== draft.index && !chain.closed)) return null;
  const edit = applyDraft(targetsOf(op), items, draft);
  const visible = S.geometryTab === op.id && viewport.active === S.doc.opSetup.get(op.id);
  const waiting = Boolean(job.planning || Math.max(S.phase?.rev ?? -1, S.progress?.rev ?? -1,
    S.gen?.rev ?? -1, S.targetRevision?.rev ?? -1, S.ready ?? -1) > job.rev);
  const key = JSON.stringify([boundaryVisit, visible, job.jobId, job.rev, waiting, geometryContext(op), items.chains, edit]);
  return {draft, key, edit, job, visible, waiting, id:op.id};
}

// The viewport also sees snapshot changes that can be batched into a
// single render. Once retired, a result cannot reappear on that revision.
export function syncBoundary(op: any) {
  const request = boundaryRequest(op);
  if (!request) return;
  const entry = boundaries.get(request.draft);
  if (entry && entry.key !== request.key) {
    entry.abort.abort();
    boundaries.delete(request.draft);
    boundaryVisit++;
    return boundaryRequest(op)?.key;
  }
  return request.key;
}

export function boundaryOf(op: any): Boundary | null {
  const request = boundaryRequest(op);
  if (!request) return null;
  const {draft, key, edit, visible, waiting} = request;
  if ('error' in edit) return {error:edit.error};
  const entry = boundaries.get(draft);
  if (visible && !waiting && entry?.key === key && entry.result) return entry.result;
  return {pending:true};
}

export function observeBoundary(request: ReturnType<typeof boundaryRequest>) {
  if (!request?.visible) return;
  // Some planning events redraw the pane before the next snapshot reaches
  // the viewport. Clear any invalidated overlay in the same layout pass.
  showPicks();
  if (request.waiting || 'error' in request.edit) return;
  const {draft, key, job, id} = request;
  const {targets} = request.edit;
  const abort = new AbortController();
  const observation: BoundaryObservation = {key, abort};
  boundaries.get(draft)?.abort.abort();
  boundaries.set(draft, observation);
  const publish = (result:Boundary) => {
    const current = S.doc?.ops.get(id);
    if (abort.signal.aborted || boundaries.get(draft) !== observation || !current
        || draft !== geometryEditor(current).draft || boundaryRequest(current)?.key !== key) return;
    observation.result = result;
    showPicks();
    update();
  };
  const timer = setTimeout(() => {
    if (abort.signal.aborted) return;
    void api.boundaryPreview(job.jobId, id, targets, job.rev, abort.signal).then((reply) => {
      if (reply.rev === job.rev && reply.components?.length) publish({components:reply.components, returns:reply.returns});
      else publish({error:'Boundary unavailable. Check the current geometry.'});
    }, (e) => {
      const tie = e.details?.closestTie;
      publish({error:Number.isInteger(tie) ? `Chain ${tie + 1} · ${e.message}` : e.message});
    });
  }, 80);
  return () => {
    clearTimeout(timer);
    abort.abort();
    if (boundaries.get(draft) === observation) boundaries.delete(draft);
  };
}

export function geometryDraftOperations() {
  return [...S.geometryEditors].flatMap(([id, {editor}]) => {
    const op = editor.draft && !emptyContourPick(editor.draft) && S.doc?.ops.get(id);
    return op ? [op] : [];
  });
}

export function geometryCaps(op: any): Caps {
  const {primary, chain} = geometryWorkflow(op);
  return capsOf(primary, chain);
}

export function geometryWorkflow(op: any) {
  const targets = S.manifest!.kind(op.kind)?.schema?.targets;
  const spec = geometrySpec(targets);
  const guides = guideRoles(targets) as GeometryRole[];
  const wallsWithGuides = spec?.alternatives?.some((roles) => roles.includes('primary') && guides.every(({id}) => roles.includes(id))) ?? false;
  return {
    spec,
    primary:primaryRole(targets) as GeometryRole | undefined,
    chain:chainRole(targets) as GeometryRole | undefined,
    guides, wallsWithGuides,
    stockOutline:geometryRole(targets, 'stockOutline') as GeometryRole | undefined,
    rotaryBoundary:geometryRole(targets, 'rotaryBoundary') as GeometryRole | undefined,
    axial:geometryRole(targets, 'axial') as GeometryRole | undefined,
    holeCenters:geometryRole(targets, 'holeCenters') as GeometryRole | undefined,
  };
}

function canLimit(op: any) {
  const {primary, rotaryBoundary} = geometryWorkflow(op);
  if (!rotaryBoundary) return true;
  if (selectionMeaning(primary, op.params).boundaryProblem) return false;
  return !rotaryBoundary.requires?.includes('primary') || geometryItems(op).faceSets.length > 0
    || selectedScope(scopeOf(S.manifest, op.kind), targetsOf(op));
}

// Called on entry to Geometry before the viewport is synchronized. An empty
// profile can take the first click, but an authored scope or pick owns its row.
export function armDefaultContour(op: any) {
  const {primary, chain} = geometryWorkflow(op);
  const targets = targetsOf(op);
  const editor = geometryEditor(op);
  if (primary?.purpose !== 'profile' || !chain?.planarRims || !chain.chainKinds?.includes('closed')
    || explicitTargets(targets) || targets.whole || targets.filter || editor.draft || geometrySaving(op)
    || S.cutLive || S.live || S.valuePick || S.orientPick || activeChain(op)) return;
  const draft = {...startDraft(geometryItems(op), 'chain'), contourPick:'closed' as const};
  S.geometryEditors.set(op.id, {editor:{...editor, draft, paused:false}, context:geometryContext(op)});
}

export function chooseContourPick(op: any, mode: ContourPick) {
  const editor = geometryEditor(op);
  const draft = editor.draft;
  if (!draft || !emptyContourPick(draft) || geometrySaving(op) || mode === draft.contourPick) return;
  takeClicks();
  setGeometryEditor(op, {...editor, paused:false, draft:{...draft,
    contourPick:mode, wallPicking:false, message:undefined}});
}

export function choosePicking(op: any, kind?: ItemKind) {
  const {spec, primary, chain, guides, rotaryBoundary, wallsWithGuides} = geometryWorkflow(op);
  if (!kind) {
    if (featureModes(spec).length) opAction(op, 'live-field', {key:''});
    return;
  }
  const allowed = addChoices(kind === 'chain' ? chain : primary);
  const current = geometryEditor(op);
  const items = geometryItems(op);
  if (rotaryBoundary && kind === 'chain' && !canLimit(op)) return;
  if (!allowed.includes(kind) || (current.draft && !emptyContourPick(current.draft)) || geometrySaving(op)) return;
  if (guides.length && kind === 'chain' && items.chains.length >= guides.length) return;
  if (guides.length && !wallsWithGuides && (kind === 'chain' ? items.faceSets.length : items.chains.length)) return;
  if (kind === 'chain' && items.link) return;
  const draft = startDraft(items, kind);
  if (kind === 'chain' && primary?.purpose === 'profile' && chain?.planarRims) {
    if (current.draft?.contourPick) { resumeGeometry(op); return; }
    draft.contourPick = 'closed';
  }
  if (current.draft) takeClicks();
  setGeometryEditor(op, {...current, draft, paused:false});
}

export function chooseScope(op: any) {
  if (geometrySaving(op)) return;
  const next = scopeTargets(S.manifest, op.kind, targetsOf(op));
  if (!next) return;
  cancelGeometry(op);
  takeClicks();
  setTargets(op, next);
  update();
}

// The items as the host holds them, with edits still on their way.
export function geometryItems(op: any): Items {
  const shown = withPending(op);
  const role = primaryRole(S.manifest!.kind(op.kind)?.schema?.targets);
  return itemsOf(shown.targets, shown.resolvedTargets?.chains, role?.maxFacesWithChains);
}

// The model's faces, as its features and the view spell them.
function modelFaces(op: any): FaceId[] {
  return (S.features.get(S.doc.opSetup.get(op.id)) ?? []).flatMap((f: any) => f.faces ?? []);
}

// What the model has, so lost faces and edges can be named. Nothing is
// known lost before the setup's features arrive.
export function geometryKnown(op: any): Known {
  const features = S.features.get(S.doc.opSetup.get(op.id));
  if (!features) return {};
  return {
    faces:new Set(modelFaces(op).map(faceKey)),
    edges:new Set(features.filter((f: any) => f.id?.startsWith('edge-')).map((f: any) => f.id)),
  };
}

export function geometrySources(op: any) {
  if (!canLimit(op)) return [];
  const caps = geometryCaps(op);
  return caps.chains.length ? chainSources(S.job, op, caps.chains) : [];
}

// Clicks on the part go to the draft while the Geometry tab is open and no
// other selection box or pick has them.
export function geometryLive(op: any) {
  const editor = op && geometryEditor(op);
  return Boolean(editor?.draft && !editor.paused && S.geometryTab === op.id
    && !S.cutLive && !S.live && !S.valuePick && !S.orientPick && !activeChain(op));
}

// The draft takes the clicks: every other pick on the part stops.
function takeClicks() {
  pauseChain();
  S.cutLive = S.live = S.valuePick = S.orientPick = S.heightGhost = null;
}

export function setGeometryEditor(op: any, next: Editor) {
  const previous = S.geometryEditors.get(op.id);
  if (next.draft && !previous?.editor.draft) {
    takeClicks();
    next = {...next, paused:false};
  }
  if (!next.draft || next.draft !== previous?.editor.draft) S.geoHover = null;
  if (next.draft || next.hideSaved) {
    const context = next.draft && previous?.editor.draft ? previous.context : geometryContext(op);
    S.geometryEditors.set(op.id, {editor:next, context});
  } else S.geometryEditors.delete(op.id);
  S.geoAim = null;
  showPicks();
  update();
}

// A viewport click may have advanced the picks since the select rendered.
// The loop filter owns only the choice of wires on the live selection.
export function setContourLoops(op: any, loops: LoopFilter) {
  const editor = geometryEditor(op);
  const draft = editor.draft;
  if (draft?.kind !== 'faceContours' || geometrySaving(op) || draft.loops === loops) return;
  setGeometryEditor(op, {...editor, draft:{...draft, loops, message:undefined}});
}

export function resumeGeometry(op: any) {
  const editor = geometryEditor(op);
  if (!editor.draft) return;
  takeClicks();
  setGeometryEditor(op, {...editor, paused:false});
}

export function pauseGeometry(op: any) {
  if (!geometryLive(op)) return;
  setGeometryEditor(op, {...geometryEditor(op), paused:true});
}

// Closing the editor abandons an empty capture. Real selections wait
// with their pick history intact and require an explicit resume.
export function dismissGeometry(op: any) {
  const entry = S.geometryEditors.get(op.id);
  if (!entry?.editor.draft || geometrySaving(op)) return;
  const draft = entry.editor.draft;
  const retained = draft.index != null || draft.chain || draft.faces.length || draft.wallFloor
    || draft.alignment || draft.steps.length || draft.redo.length;
  if (retained) entry.editor = {...entry.editor, paused:true};
  else if (entry.editor.hideSaved) entry.editor = {...entry.editor, draft:null};
  else S.geometryEditors.delete(op.id);
}

// Esc: the draft goes, saved geometry as it was. Not while it is saving.
export function cancelGeometry(op: any) {
  const editor = geometryEditor(op);
  if (!editor.draft || geometrySaving(op)) return false;
  setGeometryEditor(op, {...editor, draft:null});
  return true;
}

function stepDraft(op: any, forward: boolean) {
  const editor = geometryEditor(op);
  const next = (forward ? redoPick : undoPick)(editor.draft!);
  if (next !== editor.draft && !geometrySaving(op)) setGeometryEditor(op, {...editor, draft:next});
}

// Backspace while picking: the last pick back.
export function undoGeometryPick(op: any) {
  if (!geometryLive(op)) return false;
  stepDraft(op, false);
  return true;
}

// Cmd/Ctrl+Z, with Shift to redo, while the draft is in view: its own
// picks back or forward, even with nothing left to step, so the keys never
// reach the job's history until the draft is added or cancelled.
export function geometryHistory(op: any, forward: boolean) {
  if (!op || S.geometryTab !== op.id || !geometryEditor(op).draft) return false;
  stepDraft(op, forward);
  return true;
}

export function geometryListHover(op: any, hover: GeometryHover | null) {
  S.geoHover = hover && {op:op.id, ...hover};
  showPicks();
}

// The editor keeps its last resolved layout while the host replaces its plan.
// Consumers of geometry for picking and writes still use the current snapshot.
export function editorGeometry(op: any, updating: boolean) {
  const previous = updating && S.planned.get(op.id);
  return previous && previous.kind === op.kind ? previous : op;
}

export function geometryGroups(op: any): GeometryGroup[] {
  return S.job?.planning ? [] : op.geometryGroups ?? [];
}

export function surfaceGroupRole(op: any) {
  return geometrySpec(S.manifest?.kind(op.kind)?.schema?.targets)?.roles.find((role) => role.id === 'surfaceGroups');
}

export function surfaceGroupsWaiting(op: any) {
  return Boolean(S.job?.planning && surfaceGroupRole(op)?.membership !== 'modelFaces');
}

export function surfaceGroupActions(op: any): SurfaceAction[] {
  return surfaceGroupRole(op)?.actions?.filter((role): role is SurfaceAction => Object.hasOwn(surfaceActions, role)) ?? [];
}

export function surfaceGroupFaces(op: any): FaceId[] {
  switch (surfaceGroupRole(op)?.membership) {
    case 'modelFaces': return S.job?.surfaceFaces ?? [];
    case 'resolvedFaces':
    case 'resolvedGroups': return geometryGroups(op).flatMap((group) => group.selector.faces);
    default: return [];
  }
}

// The Wall role accepts one complete band. The other selectors accept a
// set of eligible faces, including subsets and disjoint patches.
export function surfaceMembership(op: any, faces: FaceId[]) {
  const selected = selectableFaces(faces, surfaceGroupFaces(op));
  if (!selected?.length || new Set(selected.map(faceKey)).size !== selected.length) return null;
  if (surfaceGroupRole(op)?.membership === 'resolvedGroups' &&
      !geometryGroups(op).some((group) => groupKey(group.selector) === groupKey({faces:selected}))) return null;
  // The authored GroupSelector accepts numeric STEP face IDs.
  const ids = selected.map((face) => Number(faceKey(face)));
  return ids.every((id) => Number.isSafeInteger(id) && id >= 0 && id <= 0xffffffff) ? ids : null;
}

export function selectedGeometryGroup(op: any) {
  return S.geoGroup && S.geoGroup.op === op.id ? S.geoGroup.key : null;
}

export function selectGeometryGroup(op: any, group: Pick<GeometryGroup, 'selector' | 'role'> | null) {
  S.geoGroup = group && {op:op.id, key:surfaceKey(group)};
  S.geoHover = null;
  showPicks();
  update();
}

export function pointGeometryGroup(op: any, detail: {x:number, y:number}) {
  return groupAtFace(geometryGroups(op), viewport.pick(detail.x, detail.y)?.face);
}

let surfaceAssignment: {
  jobId: string, rev: number, op: string, role: SurfaceAction, entry?: GroupOverride, faces: FaceId[],
} | null = null;

export function currentSurfaceAssignment() {
  const op = surfaceAssignment && S.doc?.ops.get(surfaceAssignment.op);
  if (surfaceAssignment && op && S.job &&
      (surfaceAssignment.jobId === S.job.jobId || surfaceAssignment.jobId === S.preview?.baseId && S.job.jobId === S.preview.jobId) &&
      surfaceAssignment.rev === S.job.rev && !surfaceGroupsWaiting(op)) return surfaceAssignment;
  return null;
}

export function surfaceAssignmentDraft(op: any) {
  const draft = currentSurfaceAssignment();
  return draft?.op === op.id && S.geometryTab === op.id ? draft : null;
}

export function startSurfaceAssignment(op: any, role: SurfaceAction, entry?: GroupOverride) {
  const job = S.job;
  if (!job || surfaceGroupsWaiting(op) || !surfaceGroupActions(op).includes(role) || !surfaceGroupFaces(op).length) return;
  const faces = entry ? surfaceMembership(op, entry.selector.faces) ?? [] : [];
  takeClicks();
  surfaceAssignment = {jobId:job.jobId, rev:job.rev, op:op.id, role, entry, faces};
  S.geoHover = null;
  showPicks();
  update();
}

export function cancelSurfaceAssignment() {
  surfaceAssignment = null;
  showPicks();
  update();
}

export function pointSurfaceAssignmentFace(op: any, detail: {x:number, y:number}) {
  const face = viewport.pick(detail.x, detail.y)?.face;
  if (face == null) return [];
  if (surfaceGroupRole(op)?.membership === 'resolvedGroups') return groupAtFace(geometryGroups(op), face)?.selector.faces ?? [];
  return selectableFaces([face], surfaceGroupFaces(op)) ?? [];
}

export function toggleSurfaceAssignmentFace(op: any, faces: FaceId[]) {
  const draft = surfaceAssignmentDraft(op);
  if (!draft || S.edits.size || !surfaceMembership(op, faces)) return;
  const keys = new Set(faces.map(faceKey));
  const held = new Set(draft.faces.map(faceKey));
  draft.faces = faces.every((face) => held.has(faceKey(face)))
    ? draft.faces.filter((face) => !keys.has(faceKey(face)))
    : surfaceGroupRole(op)?.membership === 'resolvedGroups' ? faces : [...draft.faces, ...faces.filter((face) => !held.has(faceKey(face)))];
  showPicks();
  update();
}

export function reuseSurfaceAssignmentFaces(op: any, faces: FaceId[]) {
  const draft = surfaceAssignmentDraft(op);
  const next = surfaceMembership(op, faces);
  if (!draft || S.edits.size || !next) return;
  draft.faces = next;
  showPicks();
  update();
}

export function saveSurfaceAssignment(op: any, job: Job) {
  const draft = surfaceAssignmentDraft(op);
  if (!draft || geometrySaving(op)) return;
  const faces = surfaceMembership(op, draft.faces);
  if (!faces) return;
  const stored: GroupOverride[] = op.groupOverrides ?? [];
  const selector = {faces};
  const selection = {selector, role:draft.role};
  if (hasDuplicateGroup(stored, selection, draft.entry)) return;
  let params = draft.entry?.params ?? {};
  const required = surfaceGroupRole(op)?.adjustment;
  if (required && !Object.keys(params).length) {
    const group = geometryGroups(op).find((group) => groupKey(group.selector) === groupKey(selector));
    const value = required === ADDITIONAL_AXIAL_STOCK ? 0 : group?.inherited[required];
    if (value == null) return;
    params = {[required]:value};
  }
  const entry = {...selection, params};
  const rows = [...stored];
  if (draft.entry) {
    const index = rows.findIndex((saved) => surfaceKey(saved) === surfaceKey(draft.entry!));
    if (index < 0) return;
    rows[index] = entry;
  } else rows.push(entry);
  const write = writeGeometryGroups(op, rows, `Edit ${surfaceActions[draft.role]} group`, job);
  if (!write) return;
  const save = {accepted:false};
  S.geometrySaves.set(op.id, save);
  update();
  void write.then((result) => {
    save.accepted = Boolean(result);
    if (S.geometrySaves.get(op.id) !== save) return;
    S.geometrySaves.delete(op.id);
    if (result && surfaceAssignment === draft) {
      surfaceAssignment = null;
      selectGeometryGroup(op, entry);
    } else update();
  });
}

export function editGeometryGroup(op: any, group: Pick<GeometryGroup, 'selector' | 'role'>, index: number | null, field: string, value: GroupParam | null, label: string, shown: Job) {
  const stored: GroupOverride[] = op.groupOverrides ?? [];
  const groupOverrides = changeGroupOverride(stored, group, index, field, value, !surfaceGroupRole(op)?.adjustment);
  if (groupOverrides) void writeGeometryGroups(op, groupOverrides, label, shown);
}

export function moveSurfaceAssignment(op: any, entry: GroupOverride, direction: -1 | 1, shown: Job) {
  const rows: GroupOverride[] = [...op.groupOverrides];
  const index = rows.indexOf(entry);
  const adjacent = index + direction;
  if (index < 0 || adjacent < 0 || adjacent >= rows.length) return;
  [rows[index], rows[adjacent]] = [rows[adjacent], rows[index]];
  void writeGeometryGroups(op, rows, 'Reorder surface assignment', shown);
}

export function clearGeometryGroup(op: any, entry: GroupOverride, shown: Job) {
  void writeGeometryGroups(op, op.groupOverrides.filter((saved: GroupOverride) => saved !== entry), 'Remove surface assignment', shown);
}

function writeGeometryGroups(op: any, groupOverrides: GroupOverride[], label: string, shown: Job) {
  if (S.jobId !== shown.jobId || S.job?.rev !== shown.rev || surfaceGroupsWaiting(op) || S.edits.size || S.preview?.applying) return;
  // The preview fork preserves revision IDs. Using the revision that was
  // rendered prevents the list patch from replacing newer assignments.
  return previewEdit(label, (id) => api.editOp(id, op.id, {groupOverrides}, shown.rev));
}

// ---------- on the part ----------

const plural = (n: number, one: string) => `${n} ${one}${n === 1 ? '' : 's'}`;
// The chain picker's form of a draft chain: its direction always stated.
const directedChain = (c: Chain | null) => c && {...c, reversed:Boolean(c.reversed)};

function edgesOf(op: any) {
  return ladderOf(S.doc.opSetup.get(op.id))?.edges ?? [];
}

export function wrappedEndPicks(op: any, draft = geometryEditor(op).draft) {
  if (geometryWorkflow(op).primary?.faceCompletion !== 'wrappedEnds' || !geometryCaps(op).faces) return;
  const targets = targetsOf(op);
  if (targets.edges?.length || targets.features?.length || targets.filter) return;
  const faces = ladderOf(S.doc.opSetup.get(op.id))?.faceOf;
  if (faces) return wrappedEnds(geometryItems(op), draft, faces, (face) => !pickProblem(op, face));
}

export function seatPicks(op: any) {
  const draft = geometryEditor(op).draft;
  const field = geometryWorkflow(op).primary?.faceCompletion;
  if (!field || field === 'wrappedEnds' || draft && draft.kind !== 'faces' || !geometryCaps(op).faces) return;
  // The feature rows describe the setup axis. An operation-specific
  // index has a different chart and must qualify its own stages.
  if (field === 'cylinder' && withPending(op).orientation != null) return;
  const items = geometryItems(op);
  const selected = draft ? draft.faces : items.faceSets.flat();
  if (!selected.length) return;
  const faces = ladderOf(S.doc.opSetup.get(op.id))?.faceOf;
  if (faces) return seatCompletion(selected, heldFaces(items, draft), faces, (face) => !pickProblem(op, face), field);
}

// A face draft can grow from any selected plane. Use the same generic
// faces and tool-relative acceptance checks as a single click.
export function coplanarPicks(op: any): FaceId[] {
  const items = geometryItems(op);
  // A single saved set also has an unambiguous destination. Don't offer
  // to extend it if reopening it would silently drop a missing face.
  const draft = geometryEditor(op).draft ?? (!items.faceContours && items.faceSets.length === 1
    ? startDraft(items, 'faces', 0) : null);
  if (!draft || draft.kind === 'chain' || !draft.faces.length) return [];
  const caps = geometryCaps(op);
  if (draft.kind === 'faceContours' ? !caps.faceContours : !caps.faces) return [];
  const ladder = ladderOf(S.doc.opSetup.get(op.id));
  if (!ladder) return [];
  const faces = ladder.faceOf;
  const accepts = (face: any) => draft.kind === 'faceContours'
    ? faceContourEdges(face, draft.loops ?? 'all') !== null && !floorContourProblem(op, ladder, face, draft.loops ?? 'all')
    : !pickProblem(op, face);
  const present = asModel(draft.faces, faces.keys());
  if (present.some((id) => !faces.has(id))) return [];
  const selected = present.map((id) => faces.get(id))
    .filter((face) => face?.shape === 'plane' && accepts(face));
  if (!selected.length) return [];
  const matches = coplanarWith(selected);
  const taken = heldFaces(items, draft);
  for (const id of draft.faces) taken.add(faceKey(id));
  const extra: FaceId[] = [];
  for (const [id, face] of faces) {
    if (!taken.has(faceKey(id)) && matches(face) && accepts(face)) extra.push(id);
  }
  return extra;
}

// This choice turns one selected outer trim into an editable edge
// chain. Never discard a second selected loop, face, or other target.
export function canPickWallRun(op: any) {
  const draft = geometryEditor(op).draft;
  const caps = geometryCaps(op);
  return Boolean(draft?.kind === 'chain' && draft.index == null && !draft.fromFaceContours && !draft.chain?.closed
    && (!draft.contourPick || draft.contourPick === 'open')
    && !geometryItems(op).link && caps.contourSide && caps.placement && caps.chains.includes('open'));
}

export function setWallPicking(op: any, enabled: boolean) {
  const editor = geometryEditor(op);
  if (!editor.draft || geometrySaving(op) || enabled && !canPickWallRun(op)) return;
  if (enabled) takeClicks();
  setGeometryEditor(op, {...editor, draft:{...editor.draft, wallPicking:enabled, wallFloor:undefined, message:undefined}});
}

function edgeWallRuns(op: any, ladder: NonNullable<ReturnType<typeof ladderOf>>, floorIds: string[]): Chain[] {
  const axis = pickAxes(op, true)?.work;
  const draft = geometryEditor(op).draft;
  if (!axis || !draft || !canPickWallRun(op)) return [];
  const current = directedChain(draft.chain);
  const reserved = heldEdges(geometryItems(op), draft);
  return floorIds.flatMap(id => openWallRuns(ladder.edges, ladder.faceOf, id, axis).flatMap(run => {
    const fitted = fitWallRun(ladder.edges, run, current, reserved);
    return fitted ? [fitted] : [];
  }));
}

export function wallRuns(op: any): Chain[] {
  const draft = geometryEditor(op).draft;
  if (draft?.kind === 'chain' && draft.wallPicking && draft.wallFloor) {
    const ladder = ladderOf(S.doc.opSetup.get(op.id));
    return ladder ? edgeWallRuns(op, ladder, [draft.wallFloor]) : [];
  }
  if (draft?.kind !== 'faceContours' || draft.faces.length !== 1 || draft.loops === 'inner') return [];
  const caps = geometryCaps(op);
  if (!caps.contourSide || !caps.placement || !caps.chains.includes('open') || hasOtherContourTargets(targetsOf(op))) return [];
  const ladder = ladderOf(S.doc.opSetup.get(op.id));
  const axis = pickAxes(op, true)?.work;
  if (!ladder || !axis) return [];
  const [id] = asModel(draft.faces, ladder.faceOf.keys());
  const face = ladder.faceOf.get(id);
  if (!face || draft.loops !== 'outer' && face.wires?.length !== 1) return [];
  return openWallRuns(ladder.edges, ladder.faceOf, face.id, axis);
}

// Recheck a list choice in case the operation's frame or the draft has changed.
export function chooseWallRun(opId: string, shown: Chain) {
  const op = S.doc.ops.get(opId);
  if (!op) return;
  const editor = geometryEditor(op);
  if (!editor.draft || geometrySaving(op)) return;
  const run = wallRuns(op).find(run => run.edges.join() === shown.edges.join()
    && run.reversed === shown.reversed && run.side === shown.side);
  if (run) setGeometryEditor(op, {...editor, draft:pickWallRun(editor.draft, run)});
}

// A boundary projected onto a selected face need not share its radius.
// When the chain itself defines the floor, constrain both joining picks
// and closing the loop, including other rims on the same floor.
function routeEdges(op: any, ladder: Ladder, draft: Draft, reserved: string[]) {
  const tolerance = geometryWorkflow(op).chain?.floorRadiusToleranceMm;
  if (tolerance == null || (draft.boundary?.retained && draft.boundary.retained <= draft.boundary.max)) return ladder.edges;
  const setup = S.job?.setups.find(s => s.id === S.doc.opSetup.get(op.id));
  if (!setup?.rotaryAxis) return ladder.edges;
  return floorEdges(ladder.edges, [...reserved, ...(draft.chain?.edges ?? [])],
    {rotaryAxis:setup.rotaryAxis, frame:setup.frame}, tolerance);
}

export function closingRoutes(op: any): Closure[] {
  const draft = geometryEditor(op).draft;
  const caps = geometryCaps(op);
  if (!draft?.chain || draft.chain.closed || !caps.chains.includes('closed')) return [];
  const ladder = ladderOf(S.doc.opSetup.get(op.id));
  if (!ladder) return [];
  const chain = geometryWorkflow(op).chain;
  const axis = chain?.planarRims ? pickAxes(op, chain.chainPlacement === true)?.work : undefined;
  if (chain?.planarRims && chain.chainPlacement === true && !axis) return [];
  const reserved = [...heldEdges(geometryItems(op), draft)];
  return closingChoices(routeEdges(op, ladder, draft, reserved), directedChain(draft.chain)!, reserved, ladder.faceOf.values(), axis);
}

// What a click here would do to the draft: the face it would take or give
// back, or the route to the one visible edge nearest the cursor, from
// either end of the chain. `no` says why a click would do nothing.
interface Aim {key: string, pointer?: {x:number, y:number}, stack?: {ids:string[], index:number}, title: string, word: string, on: boolean, no: string | null,
  faces?: FaceId[], plan?: EdgePick | null, wallRun?: Chain, wallFloor?: string}
// A plane has one slope relative to the operation axis. Do not infer a
// slope for an entire curved face from one picked point.
function planeSlope(face: any, axis: number[]) {
  if (face?.shape !== 'plane' || !face.normal) return null;
  const [x, y, z] = face.normal;
  const cosine = (axis[0]*x + axis[1]*y + axis[2]*z) / Math.hypot(x, y, z);
  if (!Number.isFinite(cosine)) return null;
  if (cosine < -1e-6) return 'away';
  if (cosine > .999999) return 0;
  if (Math.abs(cosine) < .001) return 90;
  return Number((Math.acos(cosine) * 180 / Math.PI).toFixed(1));
}

// A projected border is useful even on a back-facing face. Only contact
// selections use the normal, for the hover, draft and saved selection.
export function geometryFaceTitle(op: any, face: any, role = geometryWorkflow(op).primary) {
  const name = pickName(face);
  const axis = role?.purpose === 'surface' && pickAxes(op)?.work;
  if (!axis) return name;
  const slope = planeSlope(face, axis);
  if (slope === 'away') return name + ' · Faces away from tool';
  return slope == null || slope === 0 || slope === 90 ? name : name + ' · ' + slope + '° slope';
}

export function geometryFaceDetail(op: any, ids: readonly FaceId[]) {
  if (!ids.length) return null;
  const role = geometryWorkflow(op).primary;
  if (ids.length > 1 && role?.purpose !== 'surface') return null;
  const faces = ladderOf(S.doc.opSetup.get(op.id))?.faceOf;
  if (!faces) return null;
  const selected = ids.every(id => faces.has(id)) ? ids : asModel(ids, faces.keys());
  if (selected.length === 1) {
    const face = faces.get(selected[0]);
    return face ? geometryFaceTitle(op, face, role) : null;
  }
  const axis = pickAxes(op)?.work;
  if (!axis) return null;
  let away = 0, counted = 0, low = 90, high = 0;
  for (const id of selected) {
    const slope = planeSlope(faces.get(id), axis);
    if (slope === 'away') away++;
    else if (slope != null) {
      counted++;
      low = Math.min(low, slope);
      high = Math.max(high, slope);
    }
  }
  if (away) return `${away} facing away from tool`;
  if (counted !== ids.length) return null;
  return low === high ? `${low}° slope` : `${low}–${high}° slopes`;
}

function aimAt(op: any, detail: any, advance = 0): Aim | null {
  const draft = geometryEditor(op).draft;
  const ladder = ladderOf(S.doc.opSetup.get(op.id));
  if (!draft || !ladder) return null;
  const hit = viewport.pick(detail.x, detail.y);
  const items = geometryItems(op);
  if (draft.kind !== 'chain') {
    const face = hit?.face != null ? ladder.faceOf.get(hit.face) : null;
    if (!face) return null;
    const role = geometryWorkflow(op).primary;
    const choices = draft.kind === 'faces' && !detail.shift
      ? ladder.faceChoices(hit.face, (candidate: any) => !pickProblem(op, candidate)) : [];
    const keys = choices.map(({rung}: any) => `face:${hit.face}:${rung}`);
    const before = S.geoAim?.stack;
    const previous = before && before.ids.every((id: string, i: number) => id === keys[i]) && before.ids.length === keys.length
      ? before.index : 0;
    const index = choices.length ? (previous + advance + choices.length) % choices.length : 0;
    const stack = choices.length > 1 ? {ids:keys, index} : undefined;
    const ids: FaceId[] = choices[index]?.faces ?? face.faces;
    const have = new Set(draft.faces.map(faceKey));
    const on = ids.every((id) => have.has(faceKey(id)));
    const held = heldFaces(items, draft);
    let no: string | null = null;
    if (!on && draft.kind === 'faceContours') {
      if (faceContourEdges(face, draft.loops ?? 'all') == null) no = 'Unresolved trimming loops';
      else no = floorContourProblem(op, ladder, face, draft.loops ?? 'all');
    } else if (!on) {
      no = pickProblem(op, face) ?? (ids.some((id) => held.has(faceKey(id))) ? 'In another face set' : null);
    }
    const sector = face.cylinder ?? face.seat;
    const description = index ? `${ids.length} ${choices[index].rung === 'group' ? 'tangent faces' : 'on same surface'}`
      : sector ? `${sectorAngle(sector.degrees)} face` : RUNG_WORDS.oneFace;
    const word = selectionWord(role, op.params, draft.kind, description);
    const name = draft.kind === 'faces' && !index ? geometryFaceTitle(op, face, role) : pickName(face);
    const title = index || sector && word !== description ? `${name} · ${description}` : name;
    return {stack, key:`f${face.id}:${index}:${on}:${no}`, title, word, on, no, faces:ids};
  }
  const caps = geometryCaps(op);
  const contourAxis = caps.contourSide ? pickAxes(op, caps.placement)?.work : undefined;
  const noAxis = S.job?.planning ? 'Waiting for the tool direction' : 'Tool direction unavailable';
  const r = viewport.canvas.getBoundingClientRect();
  const edges = ladder.edgeStack((p: any) => viewport.project(p), detail.x - r.left, detail.y - r.top, 12, (p: any) => viewport.seen(p));
  if (!edges.length) {
    const face = draft.wallPicking && hit?.face != null ? ladder.faceOf.get(hit.face) : null;
    if (!face) return null;
    const runs = edgeWallRuns(op, ladder, [face.id]);
    const no = !contourAxis ? noAxis : runs.length ? null : 'No available open wall chain on this floor';
    return {key:`floor${face.id}:${no}`, title:pickName(face), word:RUNG_WORDS.oneFace,
      on:face.id === draft.wallFloor, no, faces:face.faces, wallFloor:face.id};
  }
  // A top view settling by a fraction of a pixel can swap the two
  // nearest lips. Keep the order shown on hover through Tab and click.
  const before = S.geoAim?.stack as Aim['stack'];
  const same = before && before.ids.length === edges.length && before.ids.every(id => edges.some((e: any) => e.id === id));
  // In wall mode prefer an actionable lower lip when several edges
  // coincide in projection. Keep all candidates for deliberate Tab picks.
  const runs = new Map<string, Chain[]>();
  if (draft.wallPicking) {
    for (const edge of edges) {
      runs.set(edge.id, edgeWallRuns(op, ladder, edge.faces ?? []).filter(run => run.edges.includes(edge.id)));
    }
  }
  const ids = same ? before.ids : edges.map((e: any) => e.id);
  if (!same && draft.wallPicking) {
    ids.sort((a:string, b:string) => Number(runs.get(b)?.length === 1) - Number(runs.get(a)?.length === 1));
  }
  const index = ((same ? before.index : 0) + advance + ids.length) % ids.length;
  const stack = ids.length > 1 ? {ids, index} : undefined;
  const edge = edges.find((e: any) => e.id === ids[index]);
  const reserved = [...heldEdges(items, draft)];
  const chain = directedChain(draft.chain);
  const contour = caps.contourSide;
  if (draft.wallPicking) {
    const candidates = runs.get(edge.id)!;
    const wallRun = candidates.length === 1 ? candidates[0] : undefined;
    const no = !contourAxis ? noAxis : wallRun ? null : candidates.length ? 'Pick the floor to choose a wall chain'
      : reserved.includes(edge.id) ? 'In another chain' : 'Pick the lower wall edge or the floor';
    const path = wallRun?.edges ?? [];
    return {stack, key:`wall${ids.join()}:${edge.id}:${path.join()}`, title:pickName(edge),
      word:wallRun ? plural(path.length, 'edge') : RUNG_WORDS.oneEdge, on:false, no, wallRun};
  }
  if (draft.contourPick === 'closed' || draft.contourPick === 'single') {
    const closed = draft.contourPick === 'closed';
    let plan: EdgePick | null = null;
    let no: string | null = null;
    if (chain) {
      if (chain.edges.includes(edge.id)) plan = {path:chain.edges, chain:null, remove:true};
      else no = closed ? 'Add this chain before picking another' : 'Add this edge before picking another';
    } else if (reserved.includes(edge.id)) no = 'In another chain';
    else if (!closed) {
      plan = planEdgePick(ladder.edges, null, reserved, edge.id);
      if (!plan) no = 'Edge unavailable';
    } else if (!contourAxis) no = noAxis;
    else {
      const pick = planClosedContourPick(ladder.edges, reserved, edge.id, ladder.faceOf.values(), contourAxis);
      if ('plan' in pick) plan = pick.plan;
      else if (pick.reason === 'reserved') no = 'Part of this loop is in another chain';
      else if (pick.reason === 'ambiguous') no = 'Multiple possible loops. Try another edge.';
      else no = 'No closed chain here. Choose Open chain or Single edge.';
    }
    const path = plan?.path ?? [];
    const word = plan?.remove ? closed ? 'Remove closed chain' : 'Remove edge'
      : plan ? closed ? `Closed chain · ${plural(path.length, 'edge')}` : 'Single edge' : RUNG_WORDS.oneEdge;
    return {stack, key:`pick-${draft.contourPick}:${ids.join()}:${edge.id}:${path.join()}:${plan?.remove}`,
      title:pickName(edge), word, on:Boolean(plan?.remove), no, plan};
  }
  const useRim = contour && chain?.closed && chain.waypoints?.length && !detail.alt;
  const routes = routeEdges(op, ladder, draft, reserved);
  const plan = useRim ? (contourAxis ? planContourLoopPick(ladder.edges, chain, reserved, edge.id, ladder.faceOf.values(), contourAxis) : null)
    : planEdgePick(routes, chain, reserved, edge.id, contour);
  const no = plan ? null : useRim && !contourAxis ? noAxis : reserved.includes(edge.id) ? 'In another chain'
    : routes !== ladder.edges && !routes.some(e => e.id === edge.id) ? 'Pick a floor edge at the same radius from the rotary axis'
    : 'Not joined to this chain';
  const word = !plan ? RUNG_WORDS.oneEdge : plan.pin === 'add' ? 'Pin edge' : plan.pin === 'remove' ? 'Unpin edge'
    : plan.remove ? 'in this chain' : plan.chain?.closed ? 'closes the chain' : `+${plural(plan.path.length, 'edge')}`;
  return {stack, key:`e${ids.join()}:${edge.id}:${plan?.path.join() ?? ''}:${plan?.remove}:${plan?.pin ?? ''}:${plan?.chain?.edges.join()}:${plan?.chain?.reversed}`, title:pickName(edge), word,
    on:Boolean(plan?.remove || plan?.pin === 'remove'), no, plan};
}

export function geometryAim(op: any, detail: any, advance = 0) {
  const aim = aimAt(op, detail, advance);
  const step = aim?.stack && `${aim.stack.index+1}/${aim.stack.ids.length} · Tab`;
  if (aim) lensSig.value = {...canvasPoint(detail), kind:'tag', title:aim.title, word:aim.word, step, no:aim.no ?? undefined, on:aim.on};
  else hideLens();
  viewport.canvas.style.cursor = aim?.no ? 'not-allowed' : 'crosshair';
  const changed = aim?.key !== S.geoAim?.key;
  S.geoAim = aim && {...aim, pointer:{x:detail.x, y:detail.y}};
  if (!changed) return;
  showPicks();
}

// Offer a paired edit only for a lone plane and a floor operation. No
// pending picks, multi-face choices, groups or boundaries can disappear
// as a side effect of changing direction.
function proposedAlignment(op: any, draft: Draft, aim: Aim): Draft['alignment'] {
  if (draft.kind !== 'faces' || (draft.steps.length && !draft.alignment) || draft.fromFaceContours
      || aim.faces?.length !== 1 || !S.job?.rotaryAxes?.length || !indexes(S.manifest?.kind(op.kind))
      || geometryWorkflow(op).primary?.purpose !== 'floor' || !pickAxes(op)
      || op.groupOverrides?.length || S.pending.has(op.id)) return;
  const t = targetsOf(op);
  if (t.faces?.length > 1 || Object.keys(t).some(k => !['faces','faceSetSizes','whole','empty'].includes(k))) return;
  const face = aim.faces[0];
  const plane = ladderOf(S.doc.opSetup.get(op.id))?.faceOf.get(face);
  if (plane?.shape !== 'plane' || !plane.normal || !pickProblem(op, plane)) return;
  return {face, revision:S.job.rev, replace:Boolean(t.faces?.length || t.whole)};
}

export function acceptAlignment(op: any) {
  const draft = geometryEditor(op).draft;
  const choice = draft?.alignment;
  if (!draft || !choice || geometrySaving(op) || !geometryLive(op) || choice.revision !== S.job?.rev) return;
  saveDraft(op, {targets:{faces:[choice.face]}}, draft, choice);
}

export function geometryClick(op: any, detail: any) {
  const editor = geometryEditor(op);
  const draft = editor.draft;
  if (!draft || geometrySaving(op)) return;
  const aim = aimAt(op, detail);
  const shown: Aim | null = S.geoAim;
  // A view or model update between hover and click may replace a
  // multi-edge route with another valid route. Never apply it unseen.
  if ((draft.kind === 'chain' || shown?.stack) && shown?.pointer && shown.pointer.x === detail.x && shown.pointer.y === detail.y &&
      (shown.key !== aim?.key || shown.no !== aim?.no ||
       shown.wallRun?.reversed !== aim?.wallRun?.reversed || shown.wallRun?.side !== aim?.wallRun?.side)) {
    geometryAim(op, detail);
    return;
  }
  if (!aim) return;
  let next: Draft;
  if (aim.no) {
    const alignment = proposedAlignment(op, draft, aim);
    next = alignment ? proposeFloor(draft, alignment) : {...draft, message:aim.no};
  }
  else if (draft.kind !== 'chain') {
    next = pickFaces(draft, aim.faces!, heldFaces(geometryItems(op), draft)) ?? {...draft, message:'In another face set'};
  }
  else if (aim.wallRun) next = pickWallRun(draft, aim.wallRun);
  else if (aim.wallFloor) next = {...draft, wallFloor:aim.wallFloor, message:undefined};
  else next = pickChain(draft, aim.plan!.chain, geometryCaps(op));
  setGeometryEditor(op, {...editor, draft:next});
  geometryAim(op, detail);
}

// The open toolpath's geometry on the part: what it has (blue; none while
// hidden, and not the item being edited), what is pointed at, the draft
// (orange) and the route a click or Auto close would add (purple).
export function savedFaces(op: any) {
  const editor = geometryEditor(op);
  if (editor.hideSaved) return [];
  const scene = sceneOf(geometryItems(op), editor);
  return facesOf(S.doc.opSetup.get(op.id), {...targetsOf(op), faces:asModel(scene.saved.faces, modelFaces(op)), chains:[]});
}

export function partScene(op: any, groupFaces?: FaceId[]) {
  const editor = geometryEditor(op);
  const items = geometryItems(op);
  const scene = sceneOf(items, editor);
  const edges = edgesOf(op);
  const targets = targetsOf(op);
  // An area loop has no direction; the planner owns which side an open area chain's stock is on.
  const area = Boolean(geometryWorkflow(op).chain?.chainClosures?.length);
  const caps = geometryCaps(op);
  const showCutterSide = Boolean(caps.contourSide && caps.placement);
  const cutterAxis = showCutterSide ? pickAxes(op, true)?.work ?? null : null;
  const joined = targets.openClosure === 'join';
  const ends = (chain: any) => joined && !chain.closed ? [chainEnds(edges, chain)].filter(Boolean) : [];
  const drawn = (chain: any) => [...chainPreview(edges, chain, false, false).lines, ...ends(chain)];
  // A chain shown with its start, end and direction.
  const named = (chain: any) => {
    const {lines, labels} = chainPreview(edges, chain, !op.orientation && area && !joined, !area, showCutterSide, cutterAxis);
    return {lines:[...lines, ...ends(chain)], labels:joined && !chain.closed ? [] : labels};
  };
  const hover = S.geoHover?.op === op.id && !S.geoHover.limit ? S.geoHover : null;
  const aim = geometryLive(op) ? S.geoAim : null;
  const draft = scene.draft;
  const assignment = !draft && !S.cutLive && !S.live && !S.orientPick && !S.valuePick && !activeChain(op)
    ? surfaceAssignmentDraft(op) : null;
  const boundary = boundaryOf(op);
  const draftChain = draft?.chain ? boundary
    ? chainPreview(edges, draft.chain, false, false)
    : named(draft.chain) : null;
  // A row pointed at in the list is shown alone, hidden or not, a chain
  // with its start, end and direction.
  const row = hover && !hover.closing ? hover : null;
  const pointed = row?.chain ? named(row.chain) : null;
  const group = !draft && !assignment && !S.cutLive && !S.live && !activeChain(op)
    ? geometryGroups(op).find((group) => surfaceKey(group) === selectedGeometryGroup(op)) : null;
  const route = (ids: string[]) => edges.filter((e: any) => ids.includes(e.id)).map((e: any) => e.points);
  const closing = hover?.closing && hover.chain && draft?.chain ? hover.chain.edges.filter((id) => !draft.chain!.edges.includes(id)) : [];
  const model = modelFaces(op);
  const recipe = editor.draft?.kind === 'faceContours' ? editor.draft : null;
  const wallFloor = editor.draft?.wallPicking ? editor.draft.wallFloor : null;
  const faces = recipe ? ladderOf(S.doc.opSetup.get(op.id))?.faceOf : null;
  const contourEdges = (ids: FaceId[]) => asModel(ids, model).flatMap((id) => {
    const face = faces?.get(id);
    return face ? faceContourEdges(face, recipe?.loops ?? 'all') ?? [] : [];
  });
  const rowLines = row?.faceContours ? items.chains.flatMap(drawn) : pointed?.lines ?? [];
  const contourAim = recipe && aim && !aim.no ? contourEdges(aim.faces ?? []) : [];
  const coplanarContours = recipe && row?.faces ? contourEdges(row.faces) : [];
  return {
    saved:assignment || row?.faceContours || coplanarContours.length ? [] : groupFaces ? asModel(groupFaces, model) : row ? asModel(row.faces ?? [], model)
      : group ? asModel(group.selector.faces, model) : savedFaces(op),
    hover:!recipe && aim && !aim.no ? asModel(aim.faces ?? [], model) : [],
    draft:recipe ? [] : asModel(assignment?.faces ?? (wallFloor && !row ? [wallFloor] : draft?.faces) ?? [], model),
    boundary:boundary?.components,
    returns:boundary?.returns?.map(r => r.points.slice(r.end)),
    savedLines:row ? rowLines : scene.saved.chains.flatMap(drawn),
    labels:[...pointed?.labels ?? [], ...draftChain?.labels ?? []],
    draftLines:recipe && !pointed ? route(contourEdges(recipe.faces)) : draftChain?.lines ?? [],
    proposed:route([...closing, ...aim?.plan?.path ?? aim?.wallRun?.edges ?? [], ...contourAim, ...coplanarContours]),
  };
}

// ---------- saving ----------

// Apply can submit one draft directly while its operation is selected.
// Additional drafts and choices such as replacing geometry require confirmation.
export function geometryForApply() {
  const drafts = geometryDraftOperations();
  const op = drafts.length === 1 && drafts[0].id === S.selected ? drafts[0] : null;
  const draft = op && geometryEditor(op).draft;
  if (!draft || S.geometrySaves.size || S.orientPick || !ready(draft, geometryCaps(op))) return null;
  const targets = targetsOf(op);
  const boundary = boundaryOf(op);
  if (boundary && !boundary.components || replacesGeometry(draft, targets) || seatPicks(op)) return null;
  const edit = applyDraft(targets, geometryItems(op), draft);
  return 'error' in edit ? null : {op, draft, edit};
}

// A change from the list. One that applies the draft waits for the server;
// the rest go as any other edit to what the toolpath cuts.
export function geometryTargets(op: any, edit: TargetEdit & {applied?: Draft}) {
  S.geoHover = null;
  if (edit.applied) { saveDraft(op, edit, edit.applied); return; }
  if (edit.targets == null) {
    setTargets(op, selectionReset(targetsOf(op)));
    return;
  }
  setTargets(op, edit.targets);
}

// The saved contour's arrow switches cutter side. Other directed chains reverse their route.
export function reverseSavedChain(op: any, index: number) {
  if (geometryEditor(op).draft || geometrySaving(op)) return;
  const caps = geometryCaps(op);
  if (caps.contourSide && !caps.placement) return;
  if (caps.closures.length) {
    const draft = startDraft(geometryItems(op), 'chain', index, geometryKnown(op));
    setGeometryEditor(op, {...geometryEditor(op), draft:reverseDraft(draft)});
    return;
  }
  const edit = reverseRow(targetsOf(op), geometryItems(op), index, caps.contourSide ? flipChainSide : undefined);
  if (edit) geometryTargets(op, edit);
}

export function saveDraft(op: any, edit: TargetEdit, draft: Draft, alignment?: Draft['alignment']) {
  if (geometrySaving(op) || geometryEditor(op).draft !== draft) return;
  const boundary = boundaryRequest(op);
  if (boundary && !boundaryOf(op)?.components) return;
  const baseRev = S.preview ? null : S.job?.rev;
  const save = {accepted:false};
  S.geometrySaves.set(op.id, save);
  const active = () => S.geometrySaves.get(op.id) === save && geometryEditor(op).draft === draft;
  const currentGeometry = () => {
    const current = S.doc?.ops.get(op.id);
    return active() && current && geometryContext(current) === S.geometryEditors.get(op.id)?.context;
  };
  let message = '';
  update();
  const label = alignment ? 'Align tool and select floor' : draft.index == null ? 'Add geometry' : 'Change geometry';
  void previewEdit(label, async (id) => {
    try {
      if (baseRev != null && S.preview?.baseRev !== baseRev) throw new Error('The job changed while this geometry was being picked.');
      if (!currentGeometry()) throw new Error('The job changed. Pick the geometry again.');
      if (boundary) {
        const current = S.job;
        const sameFork = baseRev != null && S.preview?.baseId === boundary.job.jobId
          && S.preview.baseRev === boundary.job.rev && current?.jobId === S.preview.jobId;
        if (!current || current.planning || !sameFork && (current.jobId !== boundary.job.jobId || current.rev !== boundary.job.rev)) {
          throw new Error('The job changed. Review the new boundary before saving.');
        }
      }
      if (alignment) {
        if (baseRev == null && S.job?.rev !== alignment.revision) throw new Error('The job changed. Pick the floor again.');
        return await writeDirection(id, op.id, {face:`face-${faceKey(alignment.face)}`}, {active:currentGeometry, also:edit});
      }
      return await api.commands(id, [{action:'edit', target:op.id, body:{targets:edit.targets}}], S.job?.rev);
    }
    catch (error: any) { message = error.message; throw error; }
  }).then((result) => {
    save.accepted = Boolean(result);
    if (S.geometrySaves.get(op.id) !== save) return;
    S.geometrySaves.delete(op.id);
    const entry = S.geometryEditors.get(op.id);
    if (entry?.editor.draft === draft) {
      if (!result) entry.editor = {...entry.editor, draft:{...draft, message:message || 'Not saved.'}};
      else if (entry.editor.hideSaved) entry.editor = {...entry.editor, draft:null};
      else S.geometryEditors.delete(op.id);
    }
    if (S.geometryTab === op.id) S.geoAim = null;
    showPicks();
    update();
  });
}
