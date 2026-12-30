// What is open: a toolpath, a selection on the part, the add pane, a job
// panel, one setup to work in, a menu. Opening one closes the others.
import { api } from '../api.ts';
import { findEntity } from '../../contracts/document.js';
import { kindChoice } from '../../contracts/features.js';
import { holdTool } from './inspect.ts';
import { dismissGeometry } from './geometry.ts';
import { S, redraw, startSig, viewport } from './state.ts';
import { enqueue, loadRecent, refreshSoon } from './session.ts';
import { collisionStops, followScope, leaveScope, pauseForEdit, rebuildTimeline, seek, showCollision } from './plan.ts';
import { selectionFaces, setupOfFeature, syncSnaps } from './picking.ts';
import { pauseChain } from './chains.ts';
import { disarm } from './setup.ts';
import { draftToolpath, openChange } from './construct.ts';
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

export function select(id: string | null, {editor = true} = {}) {
  dial.value = null;
  S.openRequest = null;
  S.adding = S.switching = S.change = null;
  S.fresh = S.anglesPending = null;
  S.firstPlan = false;
  S.sel = null;
  if (S.live?.op !== id) S.live = null;
  // Selecting a toolpath, even the one open, starts on its Tool tab with
  // nothing armed: picking starts only from a click on a selection box.
  S.cutLive = null;
  if (S.live && !S.live.slot) S.live = null;
  S.ostep = null;
  S.orientPick = null;
  if (S.geoGroup?.op !== id) S.geoGroup = null;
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
  S.browseOp = op && !editor ? id : null;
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
  if (op && editor) holdTool();
}

// Esc on an open toolpath closes it.
export function deselect() {
  const op = S.doc?.ops.get(S.selected);
  if (op) dismissGeometry(op);
  S.openRequest = null;
  S.browseOp = null;
  S.selected = null;
  S.orientPick = null;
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
  S.kindCard = null;
  S.change = null;
  // Switching a toolpath's kind and backing out goes back to that toolpath.
  S.selected = S.switching && S.doc?.ops.has(S.switching) ? S.switching : null;
  S.browseOp = null;
  S.switching = null;
  viewport.setHighlight([]);
  update();
  // The filter it was typed in is closed away; keys go back to the view.
  if (document.activeElement?.closest('.right')) viewport.canvas.focus({preventScroll:true});
  return true;
}

// The toolbar and A insert after the selection in the setup in view.
// Capture its identity before opening the picker changes the selection.
export function openActiveAdder() {
  const setup = S.focus ?? viewport.active ?? S.job?.setups[0]?.id;
  const after = S.doc?.opSetup.get(S.selected) === setup ? S.selected : null;
  openAdder(setup, {after});
}

// The row at the end of a setup always appends. Other entry points pass
// their own insertion anchor or the operation whose kind is changing.
export function openAdder(setupId: string | null | undefined, intent: {after?: string | null, switching?: string} = {}) {
  if (!setupId || !S.job) return;
  S.openRequest = null;
  S.stage = 'toolpaths';
  if (S.focus && setupId !== S.focus) setFocus(setupId);
  S.sel = null;
  S.panel = null;
  viewport.pinned = null;
  pauseChain();
  S.valuePick = S.live = S.orientPick = null;
  S.change = null;
  S.adding = setupId;
  S.addAfter = intent.after ?? null;
  S.switching = intent.switching ?? null;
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
  if (op) openAdder(S.doc.opSetup.get(op.id), {switching:op.id});
}

// Remember the visibility of experimental methods only.
const ADD_KEY = 'chipwise.wb.adder';
try { S.addLab = JSON.parse(stored(ADD_KEY) ?? '{}').addLab !== false; } catch { S.addLab = true; }
export function setAddLab(lab: boolean) {
  S.addLab = lab;
  store(ADD_KEY, JSON.stringify({addLab:lab}));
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

// The card beside the add pane for the row under the pointer or focus:
// which kind, and where the pane measured the row to be.
export interface KindCardAt {kind: string, top: number, right: number, floor: number}
export function setKindCard(card: KindCardAt | null) {
  const now = S.kindCard as KindCardAt | null;
  if (now === card || (now && card && now.kind === card.kind && now.top === card.top && now.right === card.right && now.floor === card.floor)) return;
  S.kindCard = card;
  redraw();
}

export function adderArgs() {
  const switching = S.switching && S.doc.ops.get(S.switching);
  return {manifest:S.manifest, job:S.job, filter:S.addFilter ?? '', lab:S.addLab,
    open:S.addOpen ?? new Set(), current:switching ? kindChoice(S.manifest, switching) : null};
}

// A kind picked in the add pane: a draft of a new toolpath, or, for the
// toolpath being changed, the card that asks Replace or Add after and what
// carries (app/construct.ts).
export function pickKind(kind: string) {
  S.kindCard = null;
  if (!S.adding || !S.job?.setups.some((s) => s.id === S.adding)) return;
  if (S.switching) { openChange(kind); return; }
  draftToolpath(S.adding, kind, [], S.addAfter);
}

// ---------- working in one setup ----------

// Locks the workbench onto one setup: only it plays, the add button and the
// part add toolpaths to it, and the tree sets the other setups back.
export function setFocus(id: string | null) {
  S.focus = id && S.job?.setups.some((s) => s.id === id) ? id : null;
  if (S.focus) {
    S.playing = false;
    if (S.adding && S.adding !== S.focus && !S.switching) {
      S.adding = S.focus;
      S.selected = `add:${S.focus}`;
      S.addAfter = null;
    }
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
  if (!ids.length) {
    S.sel = null;
    viewport.setHighlight([]);
    update();
    return;
  }
  S.sel = {setup, ids};
  S.selected = null;
  S.adding = null;
  S.panel = null;
  viewport.setHighlight(selectionFaces());
  update();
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
  if (S.issues?.asked !== S.job!.rev || S.issues.loading) { viewport.setMarker(null); return; }
  const issue = S.issues.issues?.find((i: any) => m.fixture
    ? i.code === m.code && i.target?.fixture === m.fixture && i.target?.setup === m.setup
    : (i.target?.op ?? i.op?.id ?? null) === m.op && i.title === m.title);
  const at = m.item == null ? issue?.at : issue?.items?.find((x: any) => x.text === m.item)?.at;
  if (!at?.xyz) S.mark = null;
  viewport.setMarker(at?.xyz ?? null);
}

// Selects what an issue is about and marks where it is on the part.
// `item` names the one place of the issue that was picked.
export function showIssue(issue: any, item: any = null) {
  closeMenu();
  const t = {...(issue.target ?? {})};
  if (!t.op && issue.op?.id) t.op = issue.op.id;
  if (!t.setup && issue.setup?.id) t.setup = issue.setup.id;
  const keepOut = issue.code === 'plan.detached_keep_out';
  S.mark = {kind:'issue', op:t.op ?? null, title:issue.title, item:item?.text ?? null,
    fixture:keepOut ? t.fixture : null, setup:t.setup, code:issue.code};
  // An issue a setup step fixes opens that setup's panel.
  if (t.setup && t.step && S.manifest!.setupRoute.some((s: any) => s.id === t.step)) {
    S.mark = null;
    viewport.setMarker(null);
    openPanel({kind:'setup', id:t.setup, tab:'wcs'});
    return;
  }
  if (keepOut && t.setup) openPanel({kind:'setup', id:t.setup, tab:'hold'});
  else if (t.op && S.doc.ops.has(t.op)) select(t.op);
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

export function openMenu(name: 'post' | 'issues' | 'file' | 'display') {
  S.menu = name;
  if (name === 'issues' && S.issues?.rev !== S.job?.rev && !S.issues?.loading) void loadIssues();
  if (name === 'file') void loadRecent();
  if (name === 'post') S.programError = '';
  redraw();
}
export function closeMenu() { if (S.menu) { S.menu = null; redraw(); } }
export function toggleMenu(name: 'post' | 'issues' | 'file' | 'display') { if (S.menu === name) closeMenu(); else openMenu(name); }

// The status pill: retry a failed check, open the start screen, or the issues.
export function statusClick() {
  const p = S.pill;
  if (!p) return;
  if (p.retry) { void api.verify(S.jobId!).then(() => refreshSoon()); return; }
  // A draft still lacking inputs opens on them.
  if (p.draft && S.doc?.ops.has(p.draft)) { select(p.draft); return; }
  if (!S.job) { startSig.value = {...startSig.value, open:true}; return; }
  toggleMenu('issues');
}
