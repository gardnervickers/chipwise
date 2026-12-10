// Edits from the settings pane: a field's new value, and the actions on a
// toolpath or setup (switch off, duplicate, change kind, tool direction...).
import { api } from '../api.ts';
import { changeKind, kindChoice, withoutCarriedTargets } from '../../contracts/proposals.js';
import { chainsFor } from '../../contracts/chains.js';
import { setupSettingsBody } from '../../contracts/setup.js';
import { stateOf, widgetOf } from '../../contracts/fields.js';
import { setupValueProblem } from '../../contracts/setuppanel.js';
import { S, redraw, toast, viewport } from './state.ts';
import { enqueue } from './session.ts';
import { collisionStops, showCollision } from './plan.ts';
import { facesOf, selectionFaces, setTargets, syncPlanes, targetsOf } from './picking.ts';
import { chainAction, pauseChain } from './chains.ts';
import { openAdder, select, setFocus } from './select.ts';
import { openDrawer, showShop } from './shop.ts';
import { list, set } from '../lib/format.ts';
import { update } from './view.ts';

export interface Target {type: string, op?: any, entity?: any, id?: string}

// The op as the pane shows it: with clicks on the part that are not planned yet.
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
    if (id === op.id && field) out = {...out, params:{...out.params, [field]:{...stateOf(out.params?.[field]), value:entry.value, source:'override'}}};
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
    let body;
    if (widgetOf(field) === 'tool') body = {toolId:value};
    else if (reset || value?.source === 'calc') body = {reset:[field.key]};
    else body = {params:{[field.key]:value}};
    void enqueue(`Change ${field.label}`, (id) => api.editOp(id, op.id, body));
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

// A toolpath becomes another kind, carrying over its tool, what it cuts and
// every setting the new kind takes.
export function switchKind(op: any, kind: string) {
  const manifest = S.manifest!;
  if (!kind || kind === kindChoice(manifest, op)) return;
  const from = manifest.kind(kindChoice(manifest, op));
  const to = manifest.kind(kind);
  const schema = to?.schema?.targets ?? manifest.kind(to?.create?.kind)?.schema?.targets;
  if (chainsFor(withPending(op)).some((chain: any) => !schema?.chainKinds?.includes(chain.closed ? 'closed' : 'open'))) {
    toast('This method cannot use the selected edge chains. Remove them before changing methods.', true);
    update();
    return;
  }
  // Another method of the same command changes in place.
  if (to?.command && to.command === from?.command) {
    void enqueue(`Change to ${to.name}`, async (id) => {
      let result;
      try { result = await api.changeMethod(id, op.id, {command:to.command, method:to.method}); } catch (error: any) {
        if (error.status !== 404) throw error;
        return replaceKind(op, kind, id);
      }
      const labels = (result?.removed ?? []).map((key: string) => from.schema?.fields?.find((f: any) => f.key === key)?.label ?? key);
      toast(`Now ${to.name}.${labels.length ? ` Back to defaults: ${list(labels)}.` : ''}`, false, 9000);
      return result;
    });
    return;
  }
  void enqueue(`Change to ${manifest.kindLabel(kind)}`, (id) => replaceKind(op, kind, id));
}

// A toolpath replaced by one of another kind: added in its place with what
// they share, then the old one removed, in one batch.
async function replaceKind(op: any, kind: string, id: string) {
  const setup = S.doc.opSetup.get(op.id);
  const {commands, kept, reset, dropped} = changeKind(S.manifest, setup, op, kind, S.features.get(setup));
  const to = S.manifest!.kindLabel(kind);
  let result, carried = kept, lost = '';
  try { result = await api.commands(id, commands); } catch (error: any) {
    // The new kind cannot reach what the old one cut: it keeps the kind
    // and cuts what it would by default, rather than the change failing.
    const bare = error.status === 422 && withoutCarriedTargets(commands);
    if (!bare) throw error;
    result = await api.commands(id, bare);
    carried = kept.filter((k: string) => !/^what it/.test(k));
    lost = ` It can't cut what ${op.name} cut, so it cuts what it would by default.`;
  }
  const added = result?.op?.id;
  if (added) { S.selected = added; S.fresh = added; }
  // Which way the tool points carries over where the new kind can tilt.
  if (added && op.orientation) {
    try { result = await api.editOp(id, added, {orientation:op.orientation}); carried = [...carried, 'its tool direction']; } catch { /* the new kind stays on setup Z */ }
  }
  toast(`Now ${to}.${lost}${carried.length ? ` Kept ${list(carried)}.` : ''}${dropped.length && !lost ? ` ${to} doesn't cut ${list(dropped)}, so it leaves them out.` : ''}${reset.length ? ` Back to defaults: ${list(reset)}.` : ''}`, false, 9000);
  return result;
}

// A direction given as an axis reads as the rotary angles it turns to.
// Before the plan says, ask the machine once, outside the edit queue.
export function lookUpAngles(op: any) {
  if (op.orientation?.kind !== 'tool_axis' || op.readouts?.rotaryIndex || !S.job?.rotaryAxes?.length) return;
  S.axisAngles ??= new Map();
  if (S.axisAngles.has(op.id)) return;
  S.axisAngles.set(op.id, {});
  const job = S.jobId;
  api.axisPreview(job!, op.id, {orientation:op.orientation}).then((preview) => {
    if (S.jobId !== job || !preview?.inTravel) return;
    S.axisAngles.set(op.id, preview.angles ?? {});
    if (S.selected === op.id) redraw();
  }).catch(() => {});
}

// Checks a tool direction against the machine's reach, then keeps it. A
// request is a pick ({face} or {edge}) or a whole orientation.
export function orient(opId: string, request: any, label: string) {
  const body = request.kind ? {orientation:request} : request;
  void enqueue(label, async (id) => {
    const preview = await api.axisPreview(id, opId, body);
    if (!preview.inTravel) {
      const angles = Object.entries(preview.angles ?? {}).map(([axis, v]) => `${axis} ${Math.round((v as number) * 10) / 10}°`).join(', ');
      toast(preview.codes?.includes('rotary_required') ? 'Out of reach: this machine has no rotary axis.'
        : `Out of reach: the nearest is ${Math.round(preview.errorDeg)}° off, at ${angles}.`, true, 8000);
      update();
      return preview;
    }
    // The angles it turns to show beside the pick, and a picked axis is kept
    // so From part can come back to it after trying Angles.
    S.axisAngles ??= new Map();
    S.axisAngles.set(opId, preview.angles ?? {});
    if (preview.orientation?.kind === 'tool_axis') { S.lastAxis ??= new Map(); S.lastAxis.set(opId, preview.orientation); }
    return api.editOp(id, opId, {orientation:preview.orientation});
  });
  update();
}

// An action on the open toolpath.
export function opAction(op: any, name: string, data: any = {}) {
  if (name.startsWith('chain-')) { chainAction(op, name, data); return; }
  if (name === 'value-pick') {
    pauseChain();
    S.live = S.orientPick = S.heightGhost = null;
    S.valuePick = data.key ? {op:op.id, key:data.key, pick:data.pick} : null;
    if (!S.valuePick) { viewport.setLines(); viewport.setHighlight(selectionFaces()); }
    update();
    return;
  }
  if (name === 'live-field' && data.key === '__stock') {
    // The Stock contours box picks closed loops.
    const was = S.chain?.op === op.id && S.chain.into === 'stock' && !S.chain.paused;
    if (was) return;
    S.valuePick = S.orientPick = S.live = null;
    S.cutLive = null;
    S.chain = {op:op.id, mode:'loop', into:'stock', path:null, message:''};
    viewport.setLines();
    update();
    return;
  }
  if (name === 'stock-remove') {
    const stockChains = [...(targetsOf(op).stockChains ?? [])];
    stockChains.splice(Number(data.index), 1);
    const next = {...targetsOf(op), stockChains};
    if (!stockChains.length) delete next.stockChains;
    setTargets(op, next);
    return;
  }
  if (name === 'live-field') {
    // A click on a selection box switches its picking on. As in Fusion, a
    // click on the box already live leaves it live: Esc, Done or another
    // box ends it. `stop` ends it from a button that started it.
    const was = data.key ? S.live?.op === op.id && S.live.key === data.key && (S.live.slot ?? '') === (data.slot ?? '') : S.cutLive === op.id && !S.chain;
    if (was && !data.stop) return;
    pauseChain();
    S.chain = null;
    S.valuePick = S.orientPick = null;
    S.cutLive = !data.key && !data.stop ? op.id : null;
    S.live = data.key && !data.stop ? {op:op.id, key:data.key, ...(data.slot ? {slot:data.slot} : {})} : null;
    S.heightGhost = null;
    update();
    return;
  }
  if (name === 'pick-type') {
    // The Cut box's selection type; choosing one switches the box on.
    S.valuePick = S.orientPick = S.live = null;
    S.cutLive = op.id;
    S.pickType = {op:op.id, value:data.value};
    if (data.value === 'loop' || data.value === 'manual') { chainAction(op, 'chain-start', {value:data.value}); return; }
    S.chain = null;
    viewport.setLines();
    update();
    return;
  }
  if (name === 'same-plane') { S.samePlane = Boolean(data.value); redraw(); return; }
  if (name === 'same-dia') { S.sameDia = Boolean(data.value); redraw(); return; }
  if (name === 'height-hover') { S.heightHover = data.key || null; syncPlanes(); return; }
  if (name === 'toggle') void enqueue('Switch', (id) => api.editOp(id, op.id, {enabled:op.enabled === false}));
  else if (name === 'duplicate') void enqueue('Duplicate', async (id) => {
    const result = await api.duplicateOp(id, op.id);
    if (result?.op) S.selected = result.op.id ?? result.op;
    return result;
  });
  else if (name === 'direction') {
    pauseChain();
    S.valuePick = S.live = S.heightGhost = null;
    const o = op.orientation;
    const kept = S.lastAxis?.get(op.id);
    // From part comes back to the axis picked before; a second click picks anew.
    if (data.value === 'part' && kept && o?.kind !== 'tool_axis') { S.orientPick = null; orient(op.id, kept, 'Use the picked direction'); return; }
    S.orientPick = data.value === 'part' && S.orientPick !== op.id ? op.id : null;
    // Angles opens straight away, before the edit behind it comes back.
    S.anglesPending = data.value === 'angles' ? op.id : null;
    if (data.value === 'setup' && o) void enqueue('Use setup Z', (id) => api.editOp(id, op.id, {orientation:null}));
    // Angles start from where the picked axis or the plan turns the part.
    if (data.value === 'angles' && o?.kind !== 'rotary') {
      const index = {...op.readouts?.rotaryIndex, ...S.axisAngles?.get(op.id)};
      const angles = Object.fromEntries((S.job!.rotaryAxes ?? []).map((axis: string) => [axis.toLowerCase(), Number(index[axis] ?? index[axis.toLowerCase()] ?? 0)]));
      orient(op.id, {kind:'rotary', ...angles}, 'Set rotary angles');
    }
    update();
  } else if (name === 'direction-flip' && op.orientation?.axis) {
    orient(op.id, {...op.orientation, axis:op.orientation.axis.map((v: number) => -v + 0)}, 'Flip the tool direction');
  } else if (name === 'direction-angle') {
    const value = Number(String(data.value).replace(',', '.').trim() || 0);
    if (!Number.isFinite(value)) { update(); return; }
    const was = op.orientation?.kind === 'rotary' ? op.orientation : {kind:'rotary'};
    orient(op.id, {...was, [data.axis.toLowerCase()]:value}, `Set ${data.axis}`);
  } else if (name === 'auto-index') {
    const setup = S.doc.opSetup.get(op.id);
    const faces = facesOf(setup, targetsOf(op)).map((f: any) => Number(String(f).replace(/^face-/, '')));
    if (!faces.length) { toast('Pick what it cuts first: rotary positions are chosen for those faces.', true); return; }
    // It waits behind any planning under way: say so at once.
    toast('Finding rotary positions…', false, 30000);
    void enqueue('Choose rotary positions', async (id) => {
      const plan = await api.suggestIndexes(id, {tool:op.toolId, setup, faces, visits:true, tangentContact:true});
      if (!plan.visits?.length) { toast('No rotary position reaches what it cuts with this tool.', true); return plan; }
      const result = await api.splitIndexes(id, op.id, {visits:plan.visits});
      const n = plan.visits.length;
      const missed = plan.coveredFraction < 0.995 ? ` About ${Math.round(100 * (1 - plan.coveredFraction))}% of it can't be reached at any position.` : '';
      toast(`${n > 1 ? `Split into ${n} toolpaths, ${Math.round(plan.rotaryTravelDeg ?? 0)}° of turning in all.`
        : 'One rotary position reaches it.'}${missed} Undo takes it back.`, Boolean(missed), 8000);
      return result;
    });
  } else if (name === 'delete') {
    S.selected = null;
    update();
    void enqueue('Delete', (id) => api.deleteOp(id, op.id));
  } else if (name === 'tool-drawer') {
    openDrawer(op);
  } else if (name === 'shop-tool') {
    showShop(S.manifest!.data.shop?.find((s: any) => s.rack)?.id, op.toolId);
  } else if (name === 'patch') {
    const action = op.refusal?.actions?.[Number(data.index)];
    // A fix is an edit to the toolpath, or to its setup (such as the chuck).
    if (action?.patch) void enqueue(action.label, (id) => api.editOp(id, op.id, action.patch));
    else if (action?.setup) void enqueue(action.label, (id) => api.editSetup(id, action.setup.id, action.setup.patch));
  } else if (name === 'collision') {
    const stop = collisionStops().find((c) => c.op === op.id && c.index === Number(data.index));
    if (stop) { S.playing = false; showCollision(stop); }
  } else if (name === 'refusal-where') {
    const at = op.refusal?.at;
    const setup = at?.setup ?? S.doc.opSetup.get(op.id);
    if (setup && setup !== viewport.active) viewport.activate(setup, true);
    S.mark = {kind:'refusal', op:op.id};
    if (at?.xyz) viewport.setMarker(at.xyz);
  }
}

// Switch off, Duplicate and Delete from the tree's right-click menu or the
// pane's head; all undo.
export function opAct(name: string, id = S.selected) {
  const op = id && S.doc?.ops.get(id);
  if (op) opAction(op, name, {});
}

// An action on a setup's pane.
export function setupAction(setup: any, name: string, data: any = {}) {
  if (name === 'open-adder') { openAdder(setup.id); return; }
  if (name === 'focus') { setFocus(S.focus === setup.id ? null : setup.id); return; }
  if (name === 'add-kind') {
    void enqueue(`Add ${S.manifest!.kindLabel(data.kind)}`, async (id) => {
      const result = await api.commands(id, [{action:'add', body:{kind:data.kind, setup:setup.id}}]);
      if (result?.op?.id) { S.selected = result.op.id; S.fresh = result.op.id; }
      return result;
    });
  } else if (name === 'restore') {
    void enqueue('Restore suggested toolpaths', (id) => api.suggest(id, {setup:setup.id, keepEdited:true}));
  } else if (name === 'add-setup') {
    void enqueue('Add a setup', async (id) => {
      const create = S.manifest!.entity('setup').create;
      const result = await api.commands(id, [{action:create.route, body:{[create.field]:data.value}}]);
      const added = result?.results?.[0]?.setupId ?? result?.setup?.id;
      if (added) select(`setup:${added}`);
      return result;
    });
  }
}
