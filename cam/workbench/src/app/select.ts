// What is open: a toolpath, a selection on the part, the add pane, a job
// panel, one setup to work in, a menu. Opening one closes the others.
import { api } from '../api.ts';
import { findEntity } from '../../contracts/document.js';
import { aimAt, featurePlans, kindChoice, machineFeature, withTarget } from '../../contracts/proposals.js';
import { holdTool, indexes } from './inspect.ts';
import { fitSentence, pickerName } from '../../contracts/adder.js';
import { suggestedOption } from '../../contracts/options.js';
import { S, redraw, startSig, toast, viewport } from './state.ts';
import { enqueue, loadRecent, refreshSoon } from './session.ts';
import { collisionStops, followScope, leaveScope, pauseForEdit, rebuildTimeline, seek, showCollision } from './plan.ts';
import { featureById, selectionFaces, setupOfFeature, syncSnaps } from './picking.ts';
import { pauseChain } from './chains.ts';
import { disarm } from './setup.ts';
import { switchKind } from './edits.ts';
import { dial } from './angle.ts';
import { store, stored } from '../lib/format.ts';
import { update } from './view.ts';
import type { Panel } from './state.ts';

// ---------- selection ----------

// Only the latest request to open a toolpath may take over the panel.
// An edit can finish after a row click, another addition, or a job switch.
export function enqueueAdded(label: string, run: (id: string) => Promise<any>, onOpen?: (op: any) => void) {
  const job = S.jobId, request = S.openRequest = {};
  return enqueue(label, run).then((result) => {
    if (S.openRequest !== request || S.jobId !== job) return;
    const added = result?.op?.id ?? result?.opId;
    const op = added && S.doc?.ops.get(added);
    if (!op) return;
    select(added);
    S.fresh = added;
    onOpen?.(op);
  });
}

export function select(id: string | null) {
  dial.value = null;
  S.openRequest = null;
  S.adding = S.suggestion = S.switching = null;
  S.fresh = S.anglesPending = null;
  S.firstPlan = false;
  S.sel?.abort.abort();
  S.sel = null;
  if (S.live?.op !== id) S.live = null;
  // Selecting a toolpath, even the one open, starts on its Tool tab with
  // nothing armed: picking starts only from a click on a selection box.
  S.cutLive = null;
  if (S.live && !S.live.slot) S.live = null;
  S.ostep = null;
  if (S.orientPick !== id) S.orientPick = null;
  // A face set or chain being drawn stays with its toolpath, unsaved, and
  // goes when another is opened.
  if (S.geoReview?.op !== id) S.geoReview = null;
  if (S.geo?.op !== id) S.geo = null;
  S.geoHover = S.geoAim = null;
  pauseChain();
  if (S.valuePick?.op !== id) S.valuePick = null;
  S.panel = null;
  viewport.pinned = null;
  const op = id && S.doc.ops.get(id);
  const home = op ? S.doc.opSetup.get(id) : /^(setup|fixture):/.test(id ?? '') ? id!.split(':')[1] : null;
  // Playing one toolpath, the timeline follows to the one opened (once its
  // setup is the one worked in); a setup or fixture opened elsewhere plays
  // the whole job.
  const follow = Boolean(op && S.scope);
  if (!op && home) leaveScope(home);
  if (S.focus && home && home !== S.focus) setFocus(home);
  if (follow) followScope(id!);
  S.selected = id;
  if (op) {
    pauseForEdit();
    const span = S.timeline.span(id);
    // A queued toolpath can be past the clock's playback limit. Keep its
    // selection and anchor even if playback stops in a different setup.
    if (span) seek(span.t0, false, false);
    S.anchor = {op:id, t:span?.t0 ?? S.t, f:0};
    if (home !== viewport.active) viewport.activate(home, true);
    // The camera stays where it was put: only the user moves it.
    viewport.emphasize();
  } else {
    viewport.undive();
    const entity = id && findEntity(S.doc, id);
    if (entity?.type === 'fixture' || entity?.type === 'setup') showSetup(id!.split(':')[1]);
  }
  update();
  // Opened, even again, it shows its tool's reach at the first cut.
  if (op) holdTool();
}

// Esc on an open toolpath closes it.
export function deselect() {
  S.openRequest = null;
  S.selected = null;
  viewport.undive();
  update();
}

// Turns the view to a setup: the playhead moves to its first toolpath, so
// playback does not turn the view straight back.
export function showSetup(setupId: string) {
  leaveScope(setupId);
  if (viewport.active === setupId) return;
  const span = S.timeline.spans.find((s: any) => s.setup === setupId);
  if (span) seek(span.t0, false, false);
  if (viewport.active !== setupId) viewport.activate(setupId, true);
}

// ---------- adding a toolpath ----------

export function leaveAdding() {
  if (!S.adding) return false;
  S.adding = null;
  S.suggestion = null;
  S.kindCard = null;
  // Switching a toolpath's kind and backing out goes back to that toolpath.
  S.selected = S.switching && S.doc?.ops.has(S.switching) ? S.switching : null;
  S.switching = null;
  viewport.setHighlight([]);
  update();
  // The filter it was typed in is closed away; keys go back to the view.
  if ((document.activeElement as HTMLElement | null)?.closest('#right')) viewport.canvas.focus({preventScroll:true});
  return true;
}

// "Add a toolpath" takes over the settings pane for one setup. With a
// toolpath to switch, the same picker changes that toolpath's kind.
export function openAdder(setupId: string | null | undefined, switching: string | null = null) {
  if (!setupId || !S.job) return;
  S.openRequest = null;
  S.stage = 'toolpaths';
  if (S.focus && setupId !== S.focus) setFocus(setupId);
  S.sel?.abort.abort();
  S.sel = null;
  S.panel = null;
  viewport.pinned = null;
  pauseChain();
  S.valuePick = S.live = S.orientPick = null;
  S.suggestion = null;
  S.adding = setupId;
  S.switching = switching;
  S.addFilter = '';
  S.addOpen = new Set();
  S.selected = `add:${setupId}`;
  showSetup(setupId);
  S.focusFilter = Date.now();
  update();
}

// The pencil by a toolpath's name reopens the picker to change its kind.
export function changeKindOf(opId: string) {
  const op = S.doc?.ops.get(opId);
  if (op) openAdder(S.doc.opSetup.get(op.id), op.id);
}

export async function loadSuggestion(setup: string) {
  const job = S.jobId;
  const request = S.suggestion = {setup, rows:null, off:new Set()};
  redraw();
  try {
    const {suggested} = await api.suggestedToolpaths(job!, setup);
    if (S.suggestion !== request || S.jobId !== job) return;
    S.suggestion.rows = suggested.map((op: any) => {
      const features = (op.features ?? []).map(featureById).filter(Boolean);
      return {id:op.id, label:op.name || S.manifest!.kindLabel(op.kind), why:features.length ? fitSentence(S.manifest, features) : ''};
    });
  } catch (error: any) {
    if (S.suggestion !== request || S.jobId !== job) return;
    S.suggestion.error = error.message;
  }
  redraw();
}

// The picker's view (all or only what fits this part) and whether it lists
// experimental toolpaths stay as last chosen.
const ADD_KEY = 'chipwise.wb.adder';
try { Object.assign(S, {addView:'all', addLab:true}, JSON.parse(stored(ADD_KEY) ?? '{}')); } catch { S.addView = 'all'; S.addLab = true; }
export function setAddView(view: string | null, lab: boolean | null = null) {
  if (view) S.addView = view;
  if (lab != null) S.addLab = lab;
  store(ADD_KEY, JSON.stringify({addView:S.addView, addLab:S.addLab}));
  redraw();
}

// The search typed in the add pane.
export function setAddFilter(text: string) {
  S.addFilter = text;
  redraw();
}

// A command opens to its methods, or closes again.
export function toggleCommand(id: string, open: boolean | null = null) {
  const now = new Set<string>(S.addOpen ?? []);
  if (open ?? !now.has(id)) now.add(id); else now.delete(id);
  S.addOpen = now;
  redraw();
}

// The toolpaths the part's features call for on this setup: listed and
// ticked first, then the ticked ones added at once.
export function toggleSuggestion(setup: string) {
  if (S.suggestion?.setup === setup) { S.suggestion = null; redraw(); }
  else void loadSuggestion(setup);
}
export function tickSuggestion(id: string, on: boolean) {
  if (!S.suggestion) return;
  S.suggestion.off = new Set(S.suggestion.off);
  if (on) S.suggestion.off.delete(id); else S.suggestion.off.add(id);
  redraw();
}

// The card beside the add pane for the row under the pointer or focus:
// which kind, and where the pane measured the row to be.
export interface KindCardAt {kind: string, top: number, right: number, floor: number}
export function setKindCard(card: KindCardAt | null) {
  const now = S.kindCard as KindCardAt | null;
  if (now === card || (now && card && now.kind === card.kind && now.top === card.top && now.right === card.right && now.floor === card.floor)) return;
  S.kindCard = card;
  redraw();
}

export function adderArgs(setup: any) {
  const switching = S.switching && S.doc.ops.get(S.switching);
  return {manifest:S.manifest, job:S.job, setup, features:S.features.get(setup.id), filter:S.addFilter ?? '', view:S.addView, lab:S.addLab,
    open:S.addOpen ?? new Set(), current:switching ? kindChoice(S.manifest, switching) : null, suggest:!switching,
    suggestion:S.suggestion?.setup === setup.id ? S.suggestion : null};
}

// A name no toolpath of the job has yet: the label, then "label 2", ...
function freshName(label: string) {
  const taken = new Set((S.job?.setups ?? []).flatMap((x) => x.ops.map((op) => op.name)));
  if (!taken.has(label)) return label;
  for (let n = 2; ; n++) if (!taken.has(`${label} ${n}`)) return `${label} ${n}`;
}

// A kind picked in the add pane: a new toolpath, or the switched one's new kind.
export function pickKind(kind: string, fits: string[] = []) {
  S.kindCard = null;
  const switching = S.switching && S.doc.ops.get(S.switching);
  if (switching) {
    S.adding = null;
    S.switching = null;
    S.selected = switching.id;
    switchKind(switching, kind);
    update();
    return;
  }
  addToSetup(S.adding, kind, fits.map(featureById).filter(Boolean));
}

// Adds a toolpath to the setup: aimed at a feature, or empty, in which case
// it opens and clicks on the part add what it should cut.
export function addToSetup(setup: string, kind: string, features: any[] = []) {
  // One click is one toolpath, however long the queue ahead of it.
  const key = `${setup}|${kind}`;
  S.pendingAdds ??= new Set();
  if (S.pendingAdds.has(key)) return;
  S.pendingAdds.add(key);
  S.adding = null;
  const manifest = S.manifest!;
  // A preset adds its kind with its settings already chosen.
  const preset = manifest.kind(kind)?.create;
  const body: any = {kind:preset?.kind ?? kind, setup};
  if (preset?.params) body.params = {...preset.params};
  // It is named for the entry picked, so it reads as that in the list.
  if (preset) body.name = freshName(pickerName(manifest.kind(kind)));
  // A preset cuts where toolpaths of its kind cut: ahead of the setup's
  // first one planned the same way, so it meets the stock they would.
  if (preset) {
    const planner = (id: string) => manifest.kind(id)?.nativeKind ?? '';
    const ops = S.job!.setups.find((x) => x.id === setup)?.ops ?? [];
    const at = ops.findIndex((op) => planner(op.kind) === planner(preset.kind));
    if (at > 0) body.after = ops[at - 1].id;
  }
  // Features it was added for: it starts out cutting them.
  if (features.length) body.targets = features.reduce((t, f) => withTarget(manifest, t, f), {});
  // It points the tool the way the setup's last toolpath does, as the next
  // op at a tilted face nearly always cuts that face too.
  const last = (S.job!.setups.find((x) => x.id === setup)?.ops ?? []).at(-1);
  const along = last && S.doc.ops.get(last.id)?.orientation;
  if (S.job!.rotaryAxes?.length && along && along.kind !== 'setup' && indexes(manifest.kind(body.kind))) body.orientation = along;
  toast(`Adding ${manifest.kindLabel(kind)}…`);
  update();
  void enqueueAdded(`Add ${manifest.kindLabel(kind)}`, (id) => api.commands(id, [{action:'add', body}]))
    .finally(() => S.pendingAdds.delete(key));
}

// The suggested set, ticked, added at once.
export function addSuggestion(skip: string[]) {
  const {setup} = S.suggestion;
  const n = S.job!.setups.findIndex((x) => x.id === setup) + 1;
  S.suggestion = null;
  leaveAdding();
  void enqueue(`Suggested toolpaths for Setup ${n}`, (id) => api.autoToolpaths(id, setup, skip));
}

// ---------- working in one setup ----------

// Locks the workbench onto one setup: only it plays, the add button and the
// part add toolpaths to it, and the tree sets the other setups back.
export function setFocus(id: string | null) {
  S.focus = id && S.job?.setups.some((s) => s.id === id) ? id : null;
  if (S.focus) {
    S.playing = false;
    if (S.adding && S.adding !== S.focus) S.adding = S.focus;
    if (S.anchor && S.doc?.opSetup.get(S.anchor.op) !== S.focus) S.anchor = null;
  }
  rebuildTimeline();
  if (S.focus && !S.anchor) {
    const span = S.timeline.spans[0];
    if (span) seek(span.t0); else viewport.activate(S.focus, true);
  }
  update();
}

// ---------- job panels ----------

export function openPanel(panel: Panel) {
  if (!panel || panel.kind === 'setup' && !S.job?.setups.some((s) => s.id === panel.id)) return;
  leaveAdding();
  S.sel?.abort.abort();
  S.openRequest = null;
  S.sel = null;
  S.selected = null;
  S.panel = panel;
  disarm();
  S.zeroPick = null;
  S.snapHot = null;
  // The setup a panel is open on stays in view whatever the playhead does.
  viewport.pinned = panel.kind === 'setup' ? panel.id : null;
  if (panel.kind === 'setup') showSetup(panel.id!);
  update();
  syncSnaps();
}

export function closePanel() {
  S.panel = null;
  viewport.pinned = null;
  if (S.reimport) viewport.setModelGhost(null, null);
  S.reimport = null;
  disarm();
  S.zeroPick = null;
  S.snapHot = null;
  syncSnaps();
  update();
}

// A newer version of the model, from outside the panel (the start
// screen): the Model panel opens and asks for the file.
export function openNewVersion() {
  openPanel({kind:'model'});
  S.chooseModel = true;
  redraw();
}

// A job-head button: the same press opens and closes its panel.
export function togglePanel(kind: Panel['kind']) {
  if (!S.job) return;
  if (S.panel?.kind === kind) closePanel();
  else openPanel({kind, role:'part'});
}

// ---------- the free selection on the part ----------

// The selection made with nothing open.
export function pickFree(feature: any, add: boolean) {
  const setup = setupOfFeature(feature);
  let ids = add && S.sel?.setup === setup ? [...S.sel.ids] : [];
  if (add && ids.includes(feature.id)) ids = ids.filter((id) => id !== feature.id);
  else if (!ids.includes(feature.id)) ids.push(feature.id);
  if (setup !== viewport.active) viewport.activate(setup, true);
  setSelection(setup, ids);
}

export function setSelection(setup: string | null, ids: string[] = []) {
  S.openRequest = null;
  S.sel?.abort.abort();
  if (!ids.length) {
    S.sel = null;
    viewport.setHighlight([]);
    update();
    return;
  }
  const lead = featureById(ids.at(-1)!);
  const features = S.features.get(setup!) ?? [];
  const local = machineFeature(S.manifest, S.job, features, lead, setup);
  const plans = featurePlans(S.manifest, S.job, features, lead, setup);
  const sel = S.sel = {setup, ids, lead:lead.id, options:[...plans, ...local.suggested, ...local.others], checking:true, abort:new AbortController()} as any;
  S.selected = null;
  S.adding = null;
  S.panel = null;
  viewport.setHighlight(selectionFaces());
  update();
  // The server knows which toolpaths really fit; its answer replaces the local guess.
  const rev = S.job!.rev;
  api.proposals(S.job!.jobId, {setup, feature:lead.id, rev}, sel.abort.signal).then(async (result) => {
    if (S.sel !== sel) return;
    sel.options = result.proposals;
    sel.checking = false;
    sel.timing = true;
    redraw();
    // Each suggested option is planned on its own, so its time shows as
    // soon as it is ready. While the job plans, the option waits its turn.
    for (const option of sel.options.filter(suggestedOption)) {
      for (let tries = 0; tries < 60 && S.sel === sel; tries++) {
        const timed = await api.optionTime(S.job!.jobId, {rev, commands:option.commands}, sel.abort.signal);
        if (!timed.busy) { option.seconds = timed.seconds; break; }
        await new Promise((done) => setTimeout(done, 1000));
      }
      if (S.sel !== sel) return;
      redraw();
    }
  }).catch(() => {}).finally(() => {
    if (S.sel !== sel) return;
    sel.checking = false;
    sel.timing = false;
    redraw();
  });
}

// A suggestion for the selection taken: the toolpath added aimed at it.
export function addProposal(id: string) {
  const proposal = S.sel?.options.find((p: any) => p.id === id);
  if (!proposal) return;
  const commands = aimAt(S.manifest, proposal, S.sel.ids.map(featureById).filter(Boolean));
  setSelection(null);
  void enqueueAdded(`Add ${proposal.label}`, (job) => api.commands(job, commands));
}

// Enter takes the selection's first plan or suggested toolpath.
export function takeFirstProposal() {
  const options = S.sel?.options ?? [];
  const first = options.find((o: any) => o.provider === 'plan' && o.available) ?? options.find((o: any) => o.available && o.score > 0);
  if (first) addProposal(first.id);
}

// ---------- issues ----------

export async function loadIssues() {
  if (!S.jobId) return;
  const rev = S.job?.rev;
  const request = S.issues = {asked:rev, planning:S.job?.planning, loading:true};
  try {
    const result = await api.issues(S.jobId);
    if (S.issues !== request) return;
    if (result.rev !== rev) { S.issues = null; refreshSoon(0); return; }
    S.issues = {...request, loading:false, issues:result.issues, rev:result.rev};
  } catch (error: any) {
    if (S.issues !== request) return;
    S.issues = {...request, loading:false, issues:[], error:error.message};
  }
  syncIssues();
  syncMark();
  redraw();
}

// Loads the issues once the check of this revision is done.
export function syncIssues() {
  const v = S.job?.verification;
  if (S.issues?.asked !== S.job?.rev || S.issues?.planning !== S.job?.planning) S.issues = null;
  if (!S.issues && (S.menu === 'issues' || v?.current && v.pct >= 100)) void loadIssues();
}

// The marked place follows the plan on screen: it moves where the new plan
// puts the same issue, hides while that plan's issues are on their way and
// while its toolpath is switched off, and goes once the issue is gone.
export function syncMark() {
  const m = S.mark;
  if (!m || !S.doc) return;
  const op = m.op ? S.doc.ops.get(m.op) : null;
  if (m.op && !op) { S.mark = null; viewport.setMarker(null); return; }
  if (op?.enabled === false) { viewport.setMarker(null); return; }
  if (m.kind === 'refusal') {
    const xyz = op.refusal?.at?.xyz;
    if (!xyz) S.mark = null;
    viewport.setMarker(xyz ?? null);
    return;
  }
  if (S.issues?.asked !== S.job!.rev || S.issues.loading) { viewport.setMarker(null); return; }
  const issue = S.issues.issues?.find((i: any) => (i.target?.op ?? i.op?.id ?? null) === m.op && i.title === m.title);
  const at = m.item == null ? issue?.at : issue?.items?.find((x: any) => x.text === m.item)?.at;
  if (!at?.xyz) S.mark = null;
  viewport.setMarker(at?.xyz ?? null);
}

// Selects what an issue is about and marks where it is on the part.
// `item` names the one place of the issue that was picked.
export function showIssue(issue: any, item: any = null) {
  closeMenu();
  S.mark = {kind:'issue', op:issue.target?.op ?? issue.op?.id ?? null, title:issue.title, item:item?.text ?? null};
  const t = {...(issue.target ?? {})};
  if (!t.op && issue.op?.id) t.op = issue.op.id;
  if (!t.setup && issue.setup?.id) t.setup = issue.setup.id;
  // An issue a setup step fixes opens that setup's panel.
  if (t.setup && t.step && S.manifest!.setupRoute.some((s: any) => s.id === t.step)) {
    S.mark = null;
    viewport.setMarker(null);
    openPanel({kind:'setup', id:t.setup, tab:'wcs'});
    return;
  }
  if (t.op && S.doc.ops.has(t.op)) select(t.op);
  else if (t.entity) select(t.entity);
  else if (t.setup) select(`setup:${t.setup}`);
  // Problem IDs belong to one verification. A previous plan can still be
  // playing while its replacement loads. Only seek a current replay marker.
  const setup = t.setup ?? S.doc.opSetup.get(t.op);
  const rev = S.job?.rev;
  if (t.problem != null && rev != null && S.issues?.rev === rev && S.sims.get(setup)?.rev === rev) {
    const stop = collisionStops().find((s) => s.problem === t.problem && s.setup === setup && (!t.op || s.op === t.op));
    if (stop) {
      pauseForEdit();
      showCollision(stop);
    }
  }
  const at = issue.at;
  if (at?.xyz) {
    if (at.setup && at.setup !== viewport.active) viewport.activate(at.setup, true);
    viewport.setMarker(at.xyz);
  } else viewport.setMarker(null);
}

// ---------- menus ----------

export function openMenu(name: 'post' | 'issues' | 'file') {
  S.menu = name;
  if (name === 'issues' && S.issues?.rev !== S.job?.rev && !S.issues?.loading) void loadIssues();
  if (name === 'file') void loadRecent();
  if (name === 'post') S.programError = '';
  redraw();
}
export function closeMenu() { if (S.menu) { S.menu = null; redraw(); } }
export function toggleMenu(name: 'post' | 'issues' | 'file') { if (S.menu === name) closeMenu(); else openMenu(name); }

// The status pill: retry a failed check, open the start screen, or the issues.
export function statusClick() {
  const p = S.pill;
  if (!p) return;
  if (p.retry) { void api.verify(S.jobId!).then(() => refreshSoon()); return; }
  if (!S.job) { startSig.value = {...startSig.value, open:true}; return; }
  toggleMenu('issues');
}
