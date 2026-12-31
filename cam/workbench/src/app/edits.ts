// Edits from the settings pane: a field's new value, and the actions on a
// toolpath or setup (switch off, duplicate, change kind, tool direction...).
import { compound } from '../../contracts/compound.js';
import { geometryRole } from '../../contracts/geometry.js';
import { limitLoops, withLimitLoops } from '../lib/loopTargets.ts';
import { api, toolpathsOnly } from '../api.ts';
import { setupSettingsBody } from '../../contracts/setup.js';
import { geometryInput, stateOf, widgetOf } from '../../contracts/fields.js';
import { setupValueProblem } from '../../contracts/setuppanel.js';
import { S, redraw, toast, viewport } from './state.ts';
import type { DirectionPick } from './state.ts';
import { enqueue } from './session.ts';
import { previewEdit } from './preview.ts';
import { collisionStops, seek, showCollision, stockAfterSpan } from './plan.ts';
import { expandDiameters, queueGeometryField, selectionFaces, setTargets, syncPlanes, syncSnaps, targetsOf } from './picking.ts';
import { pauseChain } from './chains.ts';
import { enqueueAdded, select } from './select.ts';
import { openDrawer, showShop } from './shop.ts';
import { set } from '../lib/format.ts';
import { update } from './view.ts';
import { activeDial, angleInputs, closeDial, dialAvailable, directionIndex, openDial } from './angle.ts';

export interface Target {type: string, op?: any, entity?: any, id?: string}

// Refusals describe the operation's setup, even if another setup is active.
export function refusalLocation(refusal: any, setup: string | undefined) {
  const local = (event: any) => event?.frame === 'setup' && (!event.setup || event.setup === setup);
  const attempt = local(refusal?.entryAttempt) ? refusal.entryAttempt : null;
  const xyz = (local(refusal?.at) ? refusal.at.xyz : null) ?? attempt?.tip;
  const contact = local(refusal?.contactAt) ? refusal.contactAt.xyz : null;
  return {setup, xyz, attempt, contact};
}

// The op as the pane shows it, including inputs still in the edit queue.
export function withPending(op: any) {
  // Made in the plan still being made: its new notes, or why it was refused,
  // ahead of the plan. A made path without notes has none.
  let out = op;
  const made = S.gen?.paths.get(op.id)?.result;
  if (made) {
    const refused = Boolean(made.refused);
    out = {...op, errors:[], refusal:null, ...made,
      status:refused ? 'refused' : op.status === 'refused' ? 'generated' : op.status};
  }
  if (S.pending.has(op.id)) out = {...out, targets:targetsOf(op), resolvedTargets:null};
  for (const [key, entry] of S.pending) {
    const [id, field] = key.split(':');
    if (id === op.id && field) {
      const reset = entry.value == null && typeof entry.resetValue === 'boolean';
      out = {...out, params:{...out.params,
        [field]:{...stateOf(out.params?.[field]), value:reset ? entry.resetValue : entry.value,
          source:reset ? 'default' : 'override'}}};
    }
  }
  for (const [key, entry] of S.pendingFields) {
    const [id, field] = key.split(':');
    if (id !== op.id || !field) continue;
    if (entry.tool && !entry.clear) {
      const tool = S.job?.toolLibrary?.find((tool: any) => tool.id === entry.value);
      out = {...out, toolId:entry.value, toolSource:'override', toolNumber:tool?.number, toolDescription:tool?.description ?? tool?.name};
      continue;
    }
    const state = stateOf(out.params?.[field]);
    const value = entry.clear ? state.calc ?? entry.value : entry.value;
    out = {...out, params:{...out.params, [field]:{...state, value, source:entry.clear ? 'calc' : 'override'}}};
  }
  return out;
}

// A value typed into a job or setup field shows as typed while the edit
// waits its turn behind a plan, until a settled snapshot after the answer.
function typed(field: any, clear: boolean, value: any, sent: Promise<any>) {
  if (clear) { S.typed.delete(field.key); return; }
  const entry = {value, done:false};
  S.typed.set(field.key, entry);
  void sent.then(() => { entry.done = true; });
}

// A field's new value. `reset` hands it back to the plan.
export function edit(target: Target, field: any, value: any, reset = false) {
  if (!field) return;
  if (target.type === 'toolpath') {
    const op = target.op;
    if (geometryInput(field)) {
      queueGeometryField(op, field, reset || value?.source === 'calc' ? null : value);
      return;
    }
    const clear = reset || value?.source === 'calc';
    const widget = widgetOf(field);
    const tool = widget === 'tool';
    const key = `${op.id}:${field.key}`;
    const pending = S.pendingFields, previous = pending.get(key);
    if (previous && !clear && !previous.clear && Object.is(previous.value, value)) return;
    const entry = {value:clear ? field.default : value, clear, tool};
    pending.set(key, entry);
    const body = compound[widget] === compound.heights ? compound.heights.editBody(field.key, clear ? null : value)
      : clear ? {reset:[field.key]} : tool ? {toolId:value} : {params:{[field.key]:value}};
    void previewEdit(`Change ${field.label}`, async (id) => {
      const result = await api.editOp(id, op.id, body);
      if (result?.notice && S.jobId === id) toast(result.notice);
      return result;
    }).then(() => {
      if (pending !== S.pendingFields || pending.get(key) !== entry) return;
      pending.delete(key);
      if (field.pick === 'finishPoint') syncSnaps();
      redraw();
    });
    if (field.pick === 'finishPoint') syncSnaps();
    redraw();
    return;
  }
  const write = field.write;
  if (!write) return;
  const clear = reset || value?.source === 'calc';
  if (write.route === 'command' && (target.type === 'setup' || target.type === 'fixture')) {
    // The latest record: a plan may have landed since the card was drawn.
    // A setup's workholding writes that setup's own settings.
    const id = target.type === 'fixture' ? target.entity.id.split(':')[1] : target.entity.record.id;
    const setup = S.job!.setups.find((x) => x.id === id) ?? target.entity.record;
    // A workholding size out of range stays in its box, marked, and is not sent.
    const bad = !clear && setupValueProblem(setup, write.path, value);
    if (bad) { S.typed.set(field.key, {value, ...bad, done:false}); redraw(); return; }
    typed(field, clear, value, enqueue(`Change ${field.label}`, (id) => api.commands(id, [{action:write.action, target:setup.id,
      body:setupSettingsBody(setup, write.path, clear ? null : value)}])));
    redraw();
    return;
  }
  if (write.route === 'settings') {
    typed(field, clear, value, enqueue(`Change ${field.label}`, (id) => api.settings(id, set({}, write.path, clear ? null : value))));
    redraw();
  } else if (write.route === 'fixtures') {
    const body = structuredClone(S.job!.fixtures ?? {items:[]});
    if (clear) {
      const keys = write.path.split('.');
      const parent = keys.slice(0, -1).reduce((o: any, k: string) => o?.[k], body);
      if (parent) delete parent[keys.at(-1)];
    } else set(body, write.path, value);
    void enqueue(`Change ${field.label}`, (id) => api.fixtures(id, body));
  }
}

// A toolpath's kind changes in the change card (app/construct.ts): Replace
// or Add after, carrying only what the operator ticks.

// A direction given as an axis reads as the rotary angles it turns to.
// Before the plan says, ask the machine once, outside the edit queue.
export function lookUpAngles(op: any) {
  if (op.orientation?.kind !== 'tool_axis' || !S.job?.rotaryAxes?.length || S.job.planning) return;
  if (!op.orientation.from && directionIndex(op)) return;
  if (S.axisAngles.get(op.id)?.rev === S.job.rev) return;
  const pending = {rev:S.job.rev};
  S.axisAngles.set(op.id, pending);
  const job = S.jobId;
  api.axisPreview(job!, op.id, {orientation:op.orientation}).then((preview) => {
    if (S.jobId !== job || S.axisAngles.get(op.id) !== pending || !preview?.inTravel || preview.rev !== pending.rev) return;
    S.axisAngles.set(op.id, {rev:preview.rev, angles:preview.angles, pickPoint:preview.pickPoint});
    if (S.selected === op.id) update();
  }).catch(() => {});
}

function rememberDirection(id: string, op: string, axis: any) {
  const p = S.preview;
  if (p?.jobId === id && p.state === 'open') (p.directionHistory ??= new Map()).set(op, axis);
  else if (axis) S.lastAxis.set(op, axis);
  else S.lastAxis.delete(op);
}

// Checks a tool direction against the machine's reach, then keeps it. A
// request is a pick ({face} or {edge}) or a whole orientation.
export function orient(opId: string, request: any, label: string, pick?: DirectionPick) {
  if (pick) pick.phase = 'checking';
  let committed = false;
  const active = () => !pick || S.orientPick === pick || committed;
  const edit = previewEdit(label, async (id) => {
    return writeDirection(id, opId, request, {active, committed:() => { committed = true; }, pick});
  }, active);
  update();
  return edit.then((result) => {
    if (pick && S.orientPick === pick) pick.phase = 'ready';
    update();
    return result;
  });
}

// An aligned floor pick is one edit. The proposed tool direction and
// the selected floor either both reach the same revision or neither does.
export async function writeDirection(id: string, opId: string, request: any,
  options: {active: () => boolean, committed?: () => void, pick?: DirectionPick, also?: {targets: any}}) {
  const {active, pick, also} = options;
  const body = request.kind ? {orientation:request} : request;
  const current = () => S.jobId === id && active();
  if (!current()) return;
  const previous = S.doc.ops.get(opId)?.orientation;
  const preview = await api.axisPreview(id, opId, body);
  if (!current()) return;
  if (also && preview.rev !== S.job?.rev) throw new Error('The job changed. Pick the floor again.');
  if (preview.rev < (S.job?.rev ?? 0)) {
    toast('The job changed. Pick the direction again.');
    return;
  }
  if (!preview.inTravel) {
    const angles = Object.entries(preview.angles ?? {}).map(([axis, v]) => `${axis} ${Math.round((v as number) * 10) / 10}°`).join(', ');
    toast(preview.codes?.includes('rotary_required') ? 'Out of reach: this machine has no rotary axis.'
      : `Out of reach: the nearest is ${Number(preview.errorDeg.toPrecision(3))}° off, at ${angles}.`, true, 8000);
    return;
  }
  if (pick) { pick.phase = 'saving'; redraw(); }
  try {
    // The reachability check and write must address the same job revision.
    const result = await api.editOp(id, opId, {orientation:preview.orientation, ...also}, preview.rev);
    options.committed?.();
    if (S.jobId !== id) return;
    if (result?.job) S.axisAngles.set(opId, {rev:result.job.rev, angles:preview.angles, pickPoint:preview.pickPoint});
    const axis = preview.orientation?.kind === 'tool_axis' ? preview.orientation : previous;
    if (axis?.kind === 'tool_axis') rememberDirection(id, opId, axis);
    if (pick && S.orientPick === pick) S.orientPick = null;
    return result;
  } finally {
    if (pick) pick.phase = 'checking';
  }
}

// An action on the open toolpath.
export function opAction(op: any, name: string, data: any = {}) {
  if (name === 'stock-after') {
    const span = stockAfterSpan(op.id);
    if (!span) return;
    select(op.id);
    viewport.setLayer('stock', true);
    viewport.setHeat(true);
    viewport.undive();
    viewport.reveal();
    S.anchor = {op:op.id, t:span.t1, f:1};
    seek(span.t1, true, false);
    syncSnaps();
    redraw();
    return;
  }
  if (name === 'value-pick') {
    pauseChain();
    S.live = S.orientPick = S.heightGhost = null;
    S.valuePick = data.key ? {op:op.id, key:data.key, pick:data.pick, rev:S.job?.rev} : null;
    if (!S.valuePick) { viewport.setLines(); viewport.setHighlight(selectionFaces()); }
    update();
    return;
  }
  if (name === 'pick-loop') {
    const {role} = data;
    if (role !== 'stockOutline' && role !== 'holeCenters') return;
    if (!geometryRole(S.manifest?.kind(op.kind)?.schema?.targets, role) || S.chain?.op === op.id && S.chain.role === role) return;
    S.valuePick = S.orientPick = S.live = null;
    S.cutLive = null;
    S.chain = {op:op.id, role, message:''};
    update();
    return;
  }
  if (name === 'loop-remove') {
    if (!geometryRole(S.manifest?.kind(op.kind)?.schema?.targets, data.role)) return;
    const t = targetsOf(op);
    const loops = limitLoops(t, data.role).filter((_, i) => i !== Number(data.index));
    setTargets(op, withLimitLoops(t, data.role, loops));
    return;
  }
  if (name === 'live-field') {
    // A click on a selection box switches its picking on. As in Fusion, a
    // click on the box already live leaves it live: Esc, Done or another
    // box ends it. `stop` ends it from a button that started it.
    const was = data.key ? S.live?.op === op.id && S.live.key === data.key && (S.live.slot ?? '') === (data.slot ?? '') && Boolean(S.live.parallel) === Boolean(data.parallel) : S.cutLive?.op === op.id && !S.chain;
    if (was && !data.stop) return;
    pauseChain();
    S.valuePick = S.orientPick = null;
    S.cutLive = !data.key && !data.stop ? {op:op.id} : null;
    S.live = data.key && !data.stop ? {op:op.id, key:data.key, ...(data.slot ? {slot:data.slot} : {}), ...(data.parallel ? {parallel:{}} : {})} : null;
    S.heightGhost = null;
    update();
    return;
  }
  if (name === 'pick-type') {
    // The features box's selection type; choosing one switches the box on.
    S.valuePick = S.orientPick = S.live = null;
    S.cutLive = {op:op.id};
    S.pickType = {op:op.id, value:data.value};
    pauseChain();
    update();
    return;
  }
  if (name === 'same-plane' || name === 'same-dia') {
    if (S.cutLive?.op !== op.id) return;
    const expand = name === 'same-dia' ? 'dia' : 'plane';
    S.cutLive = data.value ? {op:op.id, expand} : {op:op.id};
    if (data.value && expand === 'dia') expandDiameters(op);
    redraw();
    return;
  }
  if (name === 'height-hover') { S.heightHover = data.key || null; syncPlanes(); return; }
  if (name === 'toggle') void enqueue('Switch', (id) => api.editOp(id, op.id, {enabled:op.enabled === false}));
  else if (name === 'duplicate') void enqueueAdded('Duplicate', (id) => api.duplicateOp(id, op.id));
  else if (name === 'duplicate-angle' && dialAvailable(op)) {
    const shown = activeDial();
    let physical = shown && shown.op === op.id ? shown.physical : null;
    void enqueueAdded('Duplicate at angle', async (id) => {
      // The source's preview can draw the new copy while its plan is pending.
      if (!physical) physical = (await api.axisPreview(id, op.id, {orientation:op.orientation ?? null}).catch(() => null))?.dial ?? null;
      if (S.jobId === id) return api.duplicateOp(id, op.id);
    }, (copy) => openDial(copy, physical));
  } else if (name === 'direction-cancel') {
    const pick = S.orientPick;
    if (!pick || pick.op !== op.id || pick.phase === 'saving') return;
    S.orientPick = null;
    update();
  } else if (name === 'direction' || name === 'direction-repick' || name === 'direction-clear') {
    const pick = S.orientPick;
    if (pick && pick.op === op.id && pick.phase === 'saving') return;
    const mode = name === 'direction' ? data.value : name === 'direction-clear' ? 'setup' : 'part';
    if (mode === 'angles' && dialAvailable(op)) { openDial(op); return; }
    closeDial();
    pauseChain();
    S.valuePick = S.live = S.heightGhost = S.cutLive = null;
    const o = op.orientation;
    const history = S.preview?.directionHistory;
    const kept = history?.has(op.id) ? history.get(op.id) : S.lastAxis.get(op.id);
    // Opening the fields is local. Changing an angle commits the orientation.
    S.anglesPending = mode === 'angles' ? op.id : null;
    if (mode === 'part' && name === 'direction' && (o?.kind === 'tool_axis' || S.orientPick?.op === op.id)) { update(); return; }
    const restore = mode === 'part' && name === 'direction' && kept;
    S.orientPick = mode === 'part' && !restore ? {op:op.id, phase:'ready'} : null;
    if (restore) { void orient(op.id, restore, 'Use the picked direction'); return; }
    if (mode === 'setup' && o) void previewEdit('Use setup Z', async (id) => {
      const previous = S.doc.ops.get(op.id)?.orientation;
      const result = await api.editOp(id, op.id, {orientation:null});
      if (S.jobId === id) {
        S.axisAngles.delete(op.id);
        if (name === 'direction-clear') rememberDirection(id, op.id, null);
        else if (previous?.kind === 'tool_axis') rememberDirection(id, op.id, previous);
      }
      return result;
    });
    update();
  } else if (name === 'direction-flip' && op.orientation?.axis && !S.orientPick) {
    orient(op.id, {...op.orientation, axis:op.orientation.axis.map((v: number) => -v + 0)}, 'Flip the tool direction');
  } else if (name === 'direction-angle') {
    const value = Number(String(data.value).replace(',', '.').trim() || 0);
    if (!Number.isFinite(value)) { update(); return; }
    const angles = angleInputs(op);
    if (!angles) { toast('Waiting for the other rotary angles.'); return; }
    const was = op.orientation?.kind === 'rotary' ? op.orientation : {kind:'rotary', ...angles};
    orient(op.id, {...was, [data.axis.toLowerCase()]:value}, `Set ${data.axis}`);
  } else if (name === 'delete') {
    if (S.selected === op.id) S.selected = null;
    update();
    void enqueue('Delete', (id) => api.deleteOp(id, op.id));
  } else if (name === 'tool-drawer') {
    openDrawer(op);
  } else if (name === 'shop-tool') {
    showShop(S.manifest!.data.shop?.find((s: any) => s.rack)?.id, op.toolId);
  } else if (name === 'patch') {
    const action = op.refusal?.actions?.[Number(data.index)];
    // A fix is an edit to the toolpath, or to its setup (such as the chuck).
    // One to toolpaths alone is previewed.
    if (action?.commands) void (toolpathsOnly(action.commands) ? previewEdit : enqueue)(action.label, (id) => api.commands(id, action.commands));
    else if (action?.patch) void previewEdit(action.label, (id) => api.editOp(id, op.id, action.patch));
    else if (action?.setup) void enqueue(action.label, (id) => api.editSetup(id, action.setup.id, action.setup.patch));
  } else if (name === 'collision') {
    const stop = collisionStops().find((c) => c.op === op.id && c.index === Number(data.index));
    if (stop) { S.playing = false; showCollision(stop); }
  } else if (name === 'refusal-where') {
    const {setup, xyz, attempt, contact} = refusalLocation(op.refusal, S.doc.opSetup.get(op.id));
    const points = [xyz, attempt?.tip, ...(attempt?.points ?? []), contact].filter(Boolean);
    if (!points.length) return;
    S.mark = null;
    viewport.setMarker(null);
    if (setup && setup !== viewport.active) viewport.activate(setup, true);
    viewport.dive([], points);
  }
}

// Switch off, Duplicate and Delete from the tree's right-click menu or the
// pane's head; all undo.
export function opAct(name: string, id = S.selected) {
  const op = id && S.doc?.ops.get(id);
  if (op) opAction(op, name, {});
}
