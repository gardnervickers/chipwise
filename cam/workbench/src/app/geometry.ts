// The Geometry tab's face sets and edge chains on the real part: the one
// draft (S.geo, drawn by ui/GeometryEditor.tsx from lib/geometryEdit.ts),
// what a click on the part does to it, saving it, and what the part shows.
// The draft is the only copy of an item being picked: the toolpath's
// targets change only when it is added or saved, and a save the server
// refuses leaves the draft as it was, with why.
import { api } from '../api.ts';
import { featureScope, scopeOf, selectionReset } from '../../contracts/construct.js';
import { hasPlan } from '../../contracts/status.js';
import { chainEnds, chainPreview, chainSources } from '../../contracts/chains.js';
import { RUNG_WORDS } from '../../contracts/ladder.js';
import { closingChoices, planContourLoopPick, planEdgePick, type Closure, type EdgePick } from '../lib/chainRoute.ts';
import { asModel, capsOf, coplanarWith, faceContourEdges, faceKey, flipChainSide, heldEdges, heldFaces, idleEditor, itemsOf, pickChain, pickFaces, redoPick, reverseRow, sceneOf, seatCompletion, sectorAngle, startDraft, undoPick,
  type Caps, type Chain, type Draft, type Editor, type FaceId, type ItemKind, type Items, type Known, type TargetEdit } from '../lib/geometryEdit.ts';
import type { GeometryHover } from '../ui/GeometryEditor.tsx';
import { S, lensSig, viewport } from './state.ts';
import { previewEdit } from './preview.ts';
import { activeChain, pauseChain } from './chains.ts';
import { opAction, withPending } from './edits.ts';
import { chooseWhole } from './construct.ts';
import { canvasPoint, facesOf, hideLens, ladderOf, pickAxes, pickName, pickProblem, setTargets, showPicks, targetsOf } from './picking.ts';
import { editorOf, flowOf, geometrySpec, takesPicks } from '../lib/geometryFlow.ts';
import { ADDITIONAL_AXIAL_STOCK, changeGroupOverride, groupAtFace, groupKey, type GeometryGroup, type GroupOverride, type GroupSelector } from '../lib/geometryGroups.ts';
import { update } from './view.ts';
import type { Job } from '../types.ts';

export function geometryEditor(op: any): Editor {
  return S.geo?.op === op.id ? S.geo.editor : idleEditor;
}

export const geometrySaving = (op: any) => S.geoSave?.op === op.id;

// An indexed toolpath (its own tool direction) takes no side or offset.
export function geometryCaps(op: any): Caps {
  const targets = S.manifest!.kind(op.kind)?.schema?.targets;
  const caps = capsOf(targets, withPending(op).orientation != null);
  return {...caps, contourSide:flowOf(editorOf(geometrySpec(targets)))?.contourSide};
}

// What the Geometry tab selects for this toolpath, as its kind declares it.
// `editor` is null for a spec this workbench has no editor for.
export function geometryWorkflow(op: any) {
  const t = S.manifest!.kind(op.kind)?.schema?.targets;
  const spec = geometrySpec(t);
  return {t, spec, editor:editorOf(spec), takes:takesPicks(t)};
}

// Picking chosen for the main selection: a draft's scope is unchosen, then
// the features box, or a new item of `kind`, takes clicks.
export function choosePicking(op: any, kind?: ItemKind) {
  chooseWhole(op, false);
  if (!kind) { opAction(op, 'live-field', {key:''}); return; }
  const current = geometryEditor(op);
  if (!current.draft && !geometrySaving(op)) setGeometryEditor(op, {...current, draft:startDraft(geometryItems(op), kind)});
}

// The kind's no-pick scope chosen: whatever was being picked stops, so an
// item half picked is never read as the scope.
export function chooseScope(op: any) {
  const all = featureScope(scopeOf(S.manifest, op.kind), targetsOf(op));
  cancelGeometry(op);
  if (S.cutLive?.op === op.id) S.cutLive = null;
  if (all) setTargets(op, all);
  else chooseWhole(op, true);
  update();
}

// The items as the host holds them, with edits still on their way.
export function geometryItems(op: any): Items {
  const shown = withPending(op);
  return itemsOf(shown.targets, shown.resolvedTargets?.chains);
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
  const caps = geometryCaps(op);
  return caps.chains.length ? chainSources(S.job, op, caps.chains) : [];
}

// Clicks on the part go to the draft while the Geometry tab is open and no
// other selection box or pick has them.
export function geometryLive(op: any) {
  return Boolean(op && S.geo?.op === op.id && S.geo.editor.draft && S.geometryTab === op.id
    && !S.cutLive && !S.live && !S.valuePick && !S.orientPick && !activeChain(op));
}

// The draft takes the clicks: every other pick on the part stops.
function takeClicks() {
  pauseChain();
  S.cutLive = S.live = S.valuePick = S.orientPick = S.heightGhost = null;
}

export function setGeometryEditor(op: any, next: Editor) {
  if (next.draft && !geometryEditor(op).draft) takeClicks();
  if (!next.draft || next.draft !== geometryEditor(op).draft) S.geoHover = null;
  S.geo = {op:op.id, editor:next};
  S.geoAim = null;
  showPicks();
  update();
}

export function resumeGeometry(op: any) {
  if (!geometryEditor(op).draft) return;
  takeClicks();
  update();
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

export function geometryGroups(op: any): GeometryGroup[] {
  return op.geometryGroups ?? [];
}

export function selectedGeometryGroup(op: any) {
  return S.geoGroup && S.geoGroup.op === op.id ? S.geoGroup.key : null;
}

export function selectGeometryGroup(op: any, selector: GroupSelector | null) {
  S.geoGroup = selector && {op:op.id, key:groupKey(selector)};
  S.geoHover = null;
  showPicks();
  update();
}

export function pointGeometryGroup(op: any, detail: {x:number, y:number}) {
  return groupAtFace(geometryGroups(op), viewport.pick(detail.x, detail.y)?.face);
}

let surfaceAssignment: {
  jobId: string, rev: number, op: string, entry?: GroupOverride, faces: number[],
} | null = null;

export function surfaceAssignmentDraft(op: any) {
  if (surfaceAssignment && S.job && surfaceAssignment.jobId === S.job.jobId &&
      surfaceAssignment.rev === S.job.rev && surfaceAssignment.op === op.id &&
      S.geometryTab === op.id && !S.job.planning) return surfaceAssignment;
  return null;
}

export function startSurfaceAssignment(op: any, entry?: GroupOverride) {
  const job = S.job;
  if (!job || job.planning) return;
  const eligible = new Set(geometryGroups(op).flatMap((group) => group.selector.faces));
  const faces = entry?.selector.faces.filter((id) => eligible.has(id)) ?? [];
  surfaceAssignment = {jobId:job.jobId, rev:job.rev, op:op.id, entry, faces};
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
  if (face == null) return null;
  const key = faceKey(face);
  for (const group of geometryGroups(op)) {
    const id = group.selector.faces.find((id) => faceKey(id) === key);
    if (id != null) return id;
  }
  return null;
}

export function toggleSurfaceAssignmentFace(op: any, face: number) {
  const draft = surfaceAssignmentDraft(op);
  if (!draft) return;
  draft.faces = draft.faces.includes(face) ? draft.faces.filter((id) => id !== face) : [...draft.faces, face];
  showPicks();
  update();
}

export function saveSurfaceAssignment(op: any, job: Job) {
  const draft = surfaceAssignmentDraft(op);
  if (!draft?.faces.length) return;
  const stored: GroupOverride[] = op.groupOverrides ?? [];
  const selector = {faces:draft.faces};
  const key = groupKey(selector);
  if (stored.some((entry) => entry !== draft.entry && groupKey(entry.selector) === key)) return;
  const entry = {selector, params:draft.entry?.params ?? {[ADDITIONAL_AXIAL_STOCK]:0}};
  const rows = draft.entry ? stored.map((saved) => saved === draft.entry ? entry : saved) : [...stored, entry];
  cancelSurfaceAssignment();
  selectGeometryGroup(op, selector);
  writeGeometryGroups(op, rows, 'Edit Machine group', job);
}

export function editGeometryGroup(op: any, selector: GroupSelector, field: string, value: number | null, label: string, shown: Job) {
  const stored: GroupOverride[] = op.groupOverrides ?? [];
  const groupOverrides = changeGroupOverride(stored, selector, field, value);
  writeGeometryGroups(op, groupOverrides, label, shown);
}

export function moveSurfaceAssignment(op: any, entry: GroupOverride, direction: -1 | 1, shown: Job) {
  const rows: GroupOverride[] = [...op.groupOverrides];
  const index = rows.indexOf(entry);
  const adjacent = index + direction;
  if (index < 0 || adjacent < 0 || adjacent >= rows.length) return;
  [rows[index], rows[adjacent]] = [rows[adjacent], rows[index]];
  writeGeometryGroups(op, rows, 'Reorder surface assignment', shown);
}

export function clearGeometryGroup(op: any, entry: GroupOverride, shown: Job) {
  writeGeometryGroups(op, op.groupOverrides.filter((saved: GroupOverride) => saved !== entry), 'Remove surface assignment', shown);
}

function writeGeometryGroups(op: any, groupOverrides: GroupOverride[], label: string, shown: Job) {
  if (S.jobId !== shown.jobId || S.job?.rev !== shown.rev || S.job.planning || S.edits.size || S.preview?.applying) return;
  // The preview fork preserves revision IDs. Using the revision that was
  // rendered prevents the list patch from replacing newer assignments.
  const labels = geometryGroups(op).map(({selector, label}) => ({selector, label}));
  void previewEdit(label, async (id) => {
    const result = await api.editOp(id, op.id, {groupOverrides}, shown.rev);
    const rev = result?.rev;
    if (rev === shown.rev + 1 && S.job?.jobId === id
      && (S.job.rev < rev || S.job.rev === rev && S.job.planning)) {
      // Preserve the previous group labels for this pending revision.
      S.geoGroupPending = {jobId:id, rev, op:op.id, labels};
    }
    return result;
  });
}

// ---------- on the part ----------

const plural = (n: number, one: string) => `${n} ${one}${n === 1 ? '' : 's'}`;
// The chain picker's form of a draft chain: its direction always stated.
const directedChain = (c: Chain | null) => c && {...c, reversed:Boolean(c.reversed)};

function edgesOf(op: any) {
  return ladderOf(S.doc.opSetup.get(op.id))?.edges ?? [];
}

export function seatPicks(op: any) {
  const draft = geometryEditor(op).draft;
  const {editor, spec} = geometryWorkflow(op);
  const field = spec?.completeCylinders ? 'cylinder' : flowOf(editor)?.seats ? 'seat' : null;
  if (!field || draft && draft.kind !== 'faces' || !geometryCaps(op).faces) return;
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
  const draft = geometryEditor(op).draft;
  if (!draft || draft.kind === 'chain' || !draft.faces.length) return [];
  const caps = geometryCaps(op);
  if (draft.kind === 'faceContours' ? !caps.faceContours : !caps.faces) return [];
  const faces = ladderOf(S.doc.opSetup.get(op.id))?.faceOf;
  if (!faces) return [];
  const accepts = (face: any) => draft.kind === 'faceContours'
    ? faceContourEdges(face, draft.loops ?? 'all') !== null
    : !pickProblem(op, face);
  const selected = asModel(draft.faces, faces.keys()).map((id) => faces.get(id))
    .filter((face) => face?.shape === 'plane' && accepts(face));
  if (!selected.length) return [];
  const matches = coplanarWith(selected);
  const taken = heldFaces(geometryItems(op), draft);
  for (const id of draft.faces) taken.add(faceKey(id));
  const extra: FaceId[] = [];
  for (const [id, face] of faces) {
    if (!taken.has(faceKey(id)) && matches(face) && accepts(face)) extra.push(id);
  }
  return extra;
}

// Area boundaries project into the cutter plane. Contours and chamfer
// guides also use that plane (DirectedCurve.planar_profile). A free trace,
// swarf guide or wrapped path still closes by shortest 3D travel.
export function closingRoutes(op: any): Closure[] {
  const draft = geometryEditor(op).draft;
  const caps = geometryCaps(op);
  if (!draft?.chain || draft.chain.closed || !caps.chains.includes('closed')) return [];
  const ladder = ladderOf(S.doc.opSetup.get(op.id));
  if (!ladder) return [];
  const {editor} = geometryWorkflow(op);
  const axis = flowOf(editor)?.planarRims ? pickAxes(op)?.work : undefined;
  return closingChoices(ladder.edges, directedChain(draft.chain)!, [...heldEdges(geometryItems(op), draft)], ladder.faceOf.values(), axis);
}

// What a click here would do to the draft: the face it would take or give
// back, or the route to the one visible edge nearest the cursor, from
// either end of the chain. `no` says why a click would do nothing.
interface Aim {key: string, title: string, word: string, on: boolean, no: string | null, faces?: FaceId[], plan?: EdgePick | null}
function aimAt(op: any, detail: any): Aim | null {
  const draft = geometryEditor(op).draft;
  const ladder = ladderOf(S.doc.opSetup.get(op.id));
  if (!draft || !ladder) return null;
  const hit = viewport.pick(detail.x, detail.y);
  const items = geometryItems(op);
  if (draft.kind !== 'chain') {
    const face = hit?.face != null ? ladder.faceOf.get(hit.face) : null;
    if (!face) return null;
    const ids: FaceId[] = face.faces;
    const have = new Set(draft.faces.map(faceKey));
    const on = ids.every((id) => have.has(faceKey(id)));
    const held = heldFaces(items, draft);
    let no: string | null = null;
    if (!on && draft.kind === 'faceContours') {
      if (faceContourEdges(face, draft.loops ?? 'all') == null) no = 'Unresolved trimming loops';
    } else if (!on) {
      no = pickProblem(op, face) ?? (ids.some((id) => held.has(faceKey(id))) ? 'In another face set' : null);
    }
    const sector = face.cylinder ?? face.seat;
    const word = sector ? `${sectorAngle(sector.degrees)} face` : RUNG_WORDS.oneFace;
    return {key:`f${face.id}:${on}:${no}`, title:pickName(face), word, on, no, faces:ids};
  }
  const r = viewport.canvas.getBoundingClientRect();
  const edge = ladder.nearestEdge((p: any) => viewport.project(p), detail.x - r.left, detail.y - r.top, hit?.face, 12, (p: any) => viewport.seen(p));
  if (!edge) return null;
  const reserved = [...heldEdges(items, draft)];
  const chain = directedChain(draft.chain);
  const contour = geometryCaps(op).contourSide;
  const axis = contour && chain?.closed && !detail.alt ? pickAxes(op)?.work : undefined;
  const plan = axis && chain ? planContourLoopPick(ladder.edges, chain, reserved, edge.id, ladder.faceOf.values(), axis)
    : planEdgePick(ladder.edges, chain, reserved, edge.id, contour);
  const no = plan ? null : reserved.includes(edge.id) ? 'In another chain' : 'Not joined to this chain';
  const word = !plan ? RUNG_WORDS.oneEdge : plan.pin === 'add' ? 'Pin edge' : plan.pin === 'remove' ? 'Unpin edge'
    : plan.remove ? 'in this chain' : plan.chain?.closed ? 'closes the chain' : `+${plural(plan.path.length, 'edge')}`;
  return {key:`e${edge.id}:${plan?.path.join() ?? ''}:${plan?.remove}:${plan?.pin ?? ''}`, title:pickName(edge), word,
    on:Boolean(plan?.remove || plan?.pin === 'remove'), no, plan};
}

export function geometryAim(op: any, detail: any) {
  const aim = aimAt(op, detail);
  if (aim) lensSig.value = {...canvasPoint(detail), kind:'tag', title:aim.title, word:aim.word, no:aim.no ?? undefined, on:aim.on};
  else hideLens();
  viewport.canvas.style.cursor = !aim ? 'grab' : aim.no ? 'not-allowed' : 'pointer';
  if (aim?.key === S.geoAim?.key) return;
  S.geoAim = aim;
  showPicks();
}

export function geometryClick(op: any, detail: any) {
  const editor = geometryEditor(op);
  const draft = editor.draft;
  if (!draft || geometrySaving(op)) return;
  const aim = aimAt(op, detail);
  if (!aim) return;
  let next: Draft;
  if (aim.no) next = {...draft, message:aim.no};
  else if (draft.kind !== 'chain') {
    next = pickFaces(draft, aim.faces!, heldFaces(geometryItems(op), draft)) ?? {...draft, message:'In another face set'};
  }
  else next = pickChain(draft, aim.plan!.chain);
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

export function partScene(op: any, groupFaces?: number[]) {
  const editor = geometryEditor(op);
  const items = geometryItems(op);
  const scene = sceneOf(items, editor);
  const edges = edgesOf(op);
  const targets = targetsOf(op);
  const spec = S.manifest!.kind(op.kind)?.schema?.targets;
  // An area loop has no direction; the planner owns which side an open area chain's stock is on.
  const area = Boolean(spec?.chainClosures?.length);
  const joined = targets.openClosure === 'join';
  const ends = (chain: any) => joined && !chain.closed ? [chainEnds(edges, chain)].filter(Boolean) : [];
  const drawn = (chain: any) => [...chainPreview(edges, chain, false, false).lines, ...ends(chain)];
  // A chain shown with its start, end and direction.
  const named = (chain: any) => {
    const {lines, labels} = chainPreview(edges, chain, !op.orientation && area && !joined, !area, geometryCaps(op).contourSide);
    return {lines:[...lines, ...ends(chain)], labels:joined && !chain.closed ? [] : labels};
  };
  const hover = S.geoHover?.op === op.id ? S.geoHover : null;
  const aim = geometryLive(op) ? S.geoAim : null;
  const draft = scene.draft;
  const assignment = surfaceAssignmentDraft(op);
  const draftChain = draft?.chain ? named(draft.chain) : null;
  // A row pointed at in the list is shown alone, hidden or not, a chain
  // with its start, end and direction.
  const row = hover && !hover.closing ? hover : null;
  const pointed = row?.chain ? named(row.chain) : null;
  const group = !draft && !assignment && !S.cutLive && !S.live && !activeChain(op)
    ? geometryGroups(op).find(({selector}) => groupKey(selector) === selectedGeometryGroup(op)) : null;
  const route = (ids: string[]) => edges.filter((e: any) => ids.includes(e.id)).map((e: any) => e.points);
  const closing = hover?.closing && hover.chain && draft?.chain ? hover.chain.edges.filter((id) => !draft.chain!.edges.includes(id)) : [];
  const model = modelFaces(op);
  const recipe = editor.draft?.kind === 'faceContours' ? editor.draft : null;
  const faces = recipe ? ladderOf(S.doc.opSetup.get(op.id))?.faceOf : null;
  const contourEdges = (ids: FaceId[]) => asModel(ids, model).flatMap((id) => {
    const face = faces?.get(id);
    return face ? faceContourEdges(face, recipe?.loops ?? 'all') ?? [] : [];
  });
  const rowLines = row?.faceContours ? items.chains.flatMap(drawn) : pointed?.lines ?? [];
  const contourAim = recipe && aim && !aim.no && !aim.on ? contourEdges(aim.faces ?? []) : [];
  const coplanarContours = recipe && row?.faces ? contourEdges(row.faces) : [];
  return {
    saved:assignment ? [] : groupFaces ? asModel(groupFaces, model) : row ? asModel(row.faces ?? [], model)
      : group ? asModel(group.selector.faces, model) : savedFaces(op),
    hover:aim && !aim.no ? asModel(aim.faces ?? [], model) : [],
    draft:asModel(assignment?.faces ?? draft?.faces ?? [], model),
    savedLines:row ? rowLines : [...scene.saved.chains, ...editor.hideSaved ? [] : targets.stockChains ?? []].flatMap(drawn),
    labels:[...pointed?.labels ?? [], ...draftChain?.labels ?? []],
    draftLines:recipe ? route(contourEdges(recipe.faces)) : draftChain?.lines ?? [],
    proposed:route([...closing, ...aim?.plan?.path ?? [], ...contourAim, ...coplanarContours]),
  };
}

// ---------- saving ----------

// A change from the list. One that applies the draft waits for the server;
// the rest go as any other edit to what the toolpath cuts.
export function geometryTargets(op: any, edit: TargetEdit & {applied?: Draft}) {
  S.geoHover = null;
  if (edit.applied) { saveDraft(op, edit, edit.applied); return; }
  if (edit.targets == null) {
    const {label, targets} = selectionReset(S.manifest, op.kind);
    void previewEdit(label, (id) => api.commands(id, [{action:'edit', target:op.id, body:{targets}}]));
    update();
    return;
  }
  setTargets(op, edit.targets);
}

// The saved contour's arrow switches cutter side. Other directed chains reverse their route.
export function reverseSavedChain(op: any, index: number) {
  if (geometryEditor(op).draft || geometrySaving(op)) return;
  const caps = geometryCaps(op);
  if (caps.contourSide && !caps.placement) return;
  const edit = reverseRow(targetsOf(op), geometryItems(op), index, caps.contourSide ? flipChainSide : undefined);
  if (edit) geometryTargets(op, edit);
}

function saveDraft(op: any, edit: TargetEdit, draft: Draft) {
  const save = {op:op.id};
  S.geoSave = save;
  // Where the item lands, so a plan that refuses it can bring it back.
  const saved = itemsOf(edit.targets, null);
  const index = draft.index ?? (draft.kind === 'faceContours' ? 0 : (draft.kind === 'faces' ? saved.faceSets : saved.chains).length - 1);
  let message = '';
  update();
  void previewEdit(draft.index == null ? 'Add geometry' : 'Change geometry', async (id) => {
    try { return await api.commands(id, [{action:'edit', target:op.id, body:{targets:edit.targets}}]); }
    catch (error: any) { message = error.message; throw error; }
  }).then((result) => {
    if (S.geoSave !== save) return;
    S.geoSave = null;
    const editor = geometryEditor(op);
    if (result) {
      if (editor.draft === draft) S.geo = {op:op.id, editor:{...editor, draft:null}};
      S.geoReview = {op:op.id, rev:result.rev, kind:draft.kind, index};
      checkGeometryReview(S.job!);
    } else if (editor.draft === draft) {
      S.geo = {op:op.id, editor:{...editor, draft:{...draft, message:message || 'Not saved.'}}};
    }
    S.geoAim = null;
    showPicks();
    update();
  });
}

// A plan may refuse an edit the server took. While that revision is in
// view, the refused item comes back as a draft with the reason, so it can be
// fixed or cancelled.
export function checkGeometryReview(job: Job) {
  const review = S.geoReview;
  if (!review) return;
  // Not yet the saved revision, or its plan not yet made.
  if (job.rev < review.rev || job.rev === review.rev && !hasPlan(job) && !job.planError) return;
  S.geoReview = null;
  const op = S.doc.ops.get(review.op);
  if (job.rev !== review.rev || !op?.refusal || S.selected !== op.id || geometryEditor(op).draft) return;
  const items = geometryItems(op);
  const roles = geometryWorkflow(op).spec?.guideRoles;
  if (review.kind === 'chain' && roles && items.chains.length < roles.length) return;
  const saved = review.kind === 'faceContours' ? items.faceContours : (review.kind === 'faces' ? items.faceSets : items.chains)[review.index];
  if (!saved) return;
  const draft = startDraft(items, review.kind, review.index, geometryKnown(op));
  S.geo = {op:op.id, editor:{...geometryEditor(op), draft:{...draft, message:op.refusal.title || op.reason || 'The planner refused this edit.'}}};
}
