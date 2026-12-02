import { api } from './api.js';
import { SeekLog } from './event-log.js';
import { Workbench } from './workbench.js';
import { Viewport } from './viewport.js';
import { focusRange, jointsAt, playbackRange, scrubberTime, selectionHead, SimulationStockCache } from './simulation.js';
import { acceptanceScope, activeOp, allOps, blocksPosting, button, check, choices, displayNumber, displaySetup, featureTargets, field, finishAllowances, fmt, h, hasProblemMove, hint, nameFor, note, refusalSetupPoint, selectionProblems, simulationProblems, simulationProblemSetup, targetFilters, time, titleCase } from './ui.js';
import { keepoutDialog, setupPanel, stockModelBounds, stockSize, toolEditor, toolLibraryDialog, toolTypeFields } from './setup.js';
import { bulkFeedsDialog, fillAddDialog, noStrategy, opPanel, operationGroups, panelFooter, panelPatch, selectionRows, setupForOp, startPanel } from './operations.js';
import { axisResult, refreshAxis } from './axis-panel.js';
import { insertAfter } from './placement.js';
import { geometryPickMode, updateZone } from './geometry-panels.js';
import { tangentFaces } from './selection-preview.js';
import { featuresPanel, isTargetPanel, matchesFilter } from './target-panel.js';
import { canDownload, dock, postPanel, readiness, readinessDetails, setupInspector, stockCaption, topBar, tree, viewportControls } from './views.js';

const byId = (id) => document.getElementById(id);
const pickingDialog = (kind) => kind === 'targets';
const model = new Workbench();
const s = model.s;
const dialog = byId('dialog');
const progress = byId('import-progress');
const viewport = new Viewport(byId('scene'), pick, (center,size) => {
  s.drawing = false;
  addFixture('keepout',{center,size});
});
let modal;
let restorePending;
let lastPlaybackFrame;
let range;
let pendingJump;
let refusalJump;
let viewportErrorJob;
const seekLog = new SeekLog();
const stockCache = new SimulationStockCache(viewport,
  (rev,setup,resolution) => api.simulationUrl(model.jobId,rev,setup,resolution),
  (conflict) => conflict ? model.observeConflict(conflict) : render(),{
    failure(stage,error,rev) {
      if (stage === 'simulation_upload') model.clientEvent('render_error',{stage},rev);
      else model.loadError(stage,error,rev);
    },
  });
let codeTarget;
viewport.onFrame = playbackFrame;
viewport.onDrawn = () => seekLog.drawn(viewport.displayedHead);
viewport.onRenderError = () => {
  model.clientEvent('render_error',{stage:'viewport'});
  seekLog.finish('seek_failed');
};
let closingImport = false;
let currentSelection;
const drafts = new Map();
const submittedFields = new Map();
const priorMarkup = new WeakMap();

function patch(element, markup) {
  if (!element || priorMarkup.get(element) === markup) return;
  priorMarkup.set(element,markup);
  const focused = element.contains(document.activeElement) ? document.activeElement : null;
  const focusKey = focused?.id ? '#' + CSS.escape(focused.id) : focused?.dataset.action ?
    `[data-action="${CSS.escape(focused.dataset.action)}"]${focused.dataset.value == null ? '' : `[data-value="${CSS.escape(focused.dataset.value)}"]`}` : null;
  const edit = drafts.has(focused?.dataset.bind) ?
    { value:focused.value, start:focused.selectionStart, end:focused.selectionEnd } : null;
  const scroll = new Map([...element.querySelectorAll('.pbody, .dockbody, .preview-scroll, .target-list, .table-scroll, .tool-list')]
    .map((node, index) => [index,[node.scrollTop,node.scrollLeft]]));
  const expanded = new Set([...element.querySelectorAll('details[open][id]:not(.setup-section)')].map(({id}) => id));
  element.innerHTML = markup;
  if (submittedFields.size) {
    for (const control of element.querySelectorAll('input[data-bind],select[data-bind]')) {
      const key = control.dataset.bind;
      if (submittedFields.has(key)) control.value = submittedFields.get(key);
    }
  }
  if (drafts.size) for (const control of element.querySelectorAll('input[data-bind]')) {
    if (drafts.has(control.dataset.bind)) control.value = drafts.get(control.dataset.bind);
  }
  // Playback text updates independently of the region markup.
  element.querySelectorAll('details[id]').forEach((node) => { if (expanded.has(node.id)) node.open = true; });
  element.querySelectorAll('.pbody, .dockbody, .preview-scroll, .target-list, .table-scroll, .tool-list').forEach((node,i) => {
    if (scroll.has(i)) [node.scrollTop,node.scrollLeft] = scroll.get(i);
  });
  const replacement = focusKey ? element.querySelector(focusKey) : null;
  if (replacement && !replacement.disabled) {
    if (edit) {
      replacement.value = edit.value;
      if (edit.start != null) replacement.setSelectionRange(edit.start,edit.end);
    }
    replacement.focus({preventScroll:true});
  }
}

function drawProgress() {
  if (!s.loading) {
    if (progress.open) {
      closingImport = true;
      progress.close();
      closingImport = false;
      byId(s.job ? 'step-paths' : 'step-setup')?.focus();
    }
    return;
  }
  // Analysis reports only its start and end, so a running phase shows motion instead of 0%.
  const phases = model.resumeView ? [] : [['reading','Reading STEP'],['features','Recognising features'],['planning','Planning operations']];
  const active = phases.find(([id]) => !(s.phase[id] >= 100))?.[0];
  patch(progress,`<h2 id="progress-title">${model.resumeView ? 'Reopening job…' : 'Import STEP'}</h2>${phases.map(([id,label]) => {
    const pct = s.phase[id] ?? 0;
    const busy = id === active && !pct;
    return `<div class="progress-phase"><label for="phase-${id}">${label}</label>
    <progress id="phase-${id}" ${busy ? '' : `value="${pct}"`} max="100"></progress>
    <span>${busy ? 'Working…' : pct ? `${pct}%` : ''}</span></div>`;
  }).join('')}
    ${s.offline ? note(s.offline,'bad') : ''}<div class="dialog-actions">${button('Cancel','cancel-import',{id:'cancel-import'})}</div>`);
  if (!progress.open) progress.showModal();
}

function render(reason) {
  if (!viewport.renderer && model.eventLog && viewportErrorJob !== model.jobId) {
    viewportErrorJob = model.jobId;
    viewport.onRenderError();
  }
  if (!s.job?.setups.some(({id}) => id === s.simSetup)) s.simSetup = s.job?.setups[0]?.id;
  if (s.panel && (s.panel.opId !== s.op || s.step !== 'paths' || s.panel.rev !== s.job?.rev ||
      s.panel.rev < model.revFloor || s.pending || s.planning)) s.panel = null;
  const frameChanged = model.displaySetup !== displaySetup(s);
  if (model.useDisplaySetup(displaySetup(s))) {
    if (frameChanged) Object.assign(s,{selected:{},pickPoint:null,selectionActive:false});
    const job = s.job;
    const setup = job?.setups.find(({id}) => id === displaySetup(s));
    const fixtureInputs = JSON.stringify([job?.fixtures,job?.settings?.origin,job?.settings?.stock,setup?.side,setup?.workholding]);
    viewport.clearDisplayGeometry(frameChanged,fixtureInputs);
    currentSelection = undefined;
  }
  syncSimulation();
  range = playbackRange(s);
  s.pickingStock = s.step === 'paths' && Boolean(s.panel ? s.panel.key !== 'compensation' : s.geometryPick || s.selectionActive || pickingDialog(modal?.kind));
  if (s.timeline && s.step === 'paths') {
    if (!s.playbackStarted) setHead(range.t0);
    if (pendingJump) applyPendingJump();
  }
  if (!s.pending && submittedFields.size) {
    submittedFields.clear();
    priorMarkup.delete(byId('inspector'));
  }
  if (!s.job && modal?.kind === 'readiness') closeDialog();
  drawProgress();
  const app = byId('app');
  app.classList.toggle('empty',!s.job);
  app.dataset.step = s.job ? s.step : 'empty';
  const [readinessClass, content] = readiness(s);
  byId('readiness').dataset.state = readinessClass;
  patch(byId('readiness'),content);
  if (reason === 'phase' && s.loading) return;
  patch(byId('workbench-header'),topBar(s));
  const waitingForSnapshot = s.job && s.job.rev < model.revFloor;
  patch(byId('tree'),tree(s));
  model.observeRefusals();
  const view = byId('view');
  view.setAttribute('aria-busy',String(Boolean(s.pending || s.planning)));
  byId('scene').hidden = !s.job || (waitingForSnapshot && s.step !== 'paths') || s.step === 'post';
  const waitingCaption = s.step === 'paths' ? `<div class="scene-caption"><span id="stock-caption">${h(stockCaption(s))}</span></div>` : '';
  patch(byId('view-controls'),waitingForSnapshot ? waitingCaption : viewMarkup());
  if (codeTarget && codeTarget.id !== s.problem) codeTarget = undefined;
  if (codeTarget && s.step === 'post' && s.postFiles.length) {
    const section = s.postResult?.sections?.find(({op}) => op != null && op === codeTarget.op);
    const index = s.postFiles.findIndex(({name,setup},i) => section?.file != null ?
      name === section.file || i === section.file : setup === codeTarget.setup);
    if (index >= 0) s.fileIndex = index;
  }
  const panel = waitingForSnapshot && s.step !== 'paths' ? hint('Loading the current job revision…') : inspectorPanel();
  patch(byId('inspector'),panel + (s.step === 'post' && s.message ? messageNote() : ''));
  const transport = dock(s);
  byId('dock').hidden = !transport;
  patch(byId('dock'),transport);
  updatePlayButton();
  if (modal?.kind === 'readiness') patch(byId('dialog-details'), currentReadinessDetails());
  if (modal?.kind === 'tool-library') patch(byId('dialog-details'),toolLibraryDialog(s.tools));
  if (modal?.kind === 'targets' && modal.draft) updateTargetDialog();
  if (modal?.kind === 'summary') byId('job-summary').textContent = !waitingForSnapshot && s.summary || 'Loading job summary…';
  if (modal?.kind === 'log') byId('job-log').textContent = s.log.join('\n');
  focusCodeTarget();
  reflectScene(reason);
  updatePlaybackText();
  model.maybePost();
}

function inspectorPanel() {
  if (!s.job) return '';
  if (s.step === 'setup') return setupPanel(s,model.stockPreview());
  if (s.step === 'paths') return !s.op && s.simSetup ? setupInspector(s) : opPanel(s);
  return postPanel(s,Boolean(codeTarget || byId('post-preview')?.open));
}

// Importing a STEP again starts from defaults, so say where its edits are.
function earlierEdits() {
  if (!s.earlier) return '';
  const when = s.earlier.edited ? `, edited ${h(new Date(s.earlier.edited).toLocaleString([],{dateStyle:'medium',timeStyle:'short'}))}` : '';
  return `<div class="view-note note warn" id="earlier-edits" role="status">This import uses default settings. Your earlier job for this STEP has edits (revision ${h(s.earlier.rev)}${when}).
    ${button('Open earlier job','open-earlier',{style:'link'})} ${button('Keep defaults','dismiss-earlier',{style:'link'})}</div>`;
}

function workbenchMessage() {
  return messageNote() || (s.job ? earlierEdits() : '');
}

function messageNote() {
  return s.message ? `<div class="view-note note warn" id="workbench-message" role="alert">${h(s.message)} ${button('Dismiss','dismiss-message',{style:'link'})}</div>` : '';
}

function currentReadinessDetails() {
  return s.pending || s.planning || s.job.rev < model.revFloor
    ? '<p class="muted" role="status">Updating readiness for the current plan…</p>'
    : readinessDetails(s);
}

function viewMarkup() {
  return viewportControls(s) + (s.step === 'post' ? '' : workbenchMessage());
}

function reflectScene(reason) {
  if (refusalJump && (s.step !== 'paths' || s.op !== refusalJump.op || s.pending || s.planning ||
      model.revFloor > refusalJump.rev || s.job?.rev !== refusalJump.rev || s.job?.jobId !== refusalJump.jobId)) refusalJump = undefined;
  if (reason === 'new-job') { viewport.reset(); drafts.clear(); pendingJump = undefined; codeTarget = undefined; }
  if (reason === 'paths') viewport.toolpaths(s.paths);
  if (!s.job || s.step === 'post') return;
  if (viewport.cameraMode !== s.camera) viewport.cameraView(s.camera);
  const selection = isTargetPanel(s.panel?.key) ? s.panel.draft : s.selected;
  if (currentSelection !== selection) {
    viewport.highlight(geometryHighlights(selection));
    currentSelection = selection;
  }
  viewport.panelPreview(s.panel,activeOp(s),setupForOp(s.job,s.op),s.features);
  const paths = s.step === 'paths';
  const mode = s.panel ? panelPickMode() : (s.geometryPick || s.selectionActive) && s.selectionMode;
  const picking = s.job.rev >= model.revFloor && !s.drawing &&
    (s.layers.Part || s.pickingStock);
  viewport.setPicking(picking && mode || null,hoverGeometry);
  const finding = paths && currentFinding();
  viewport.showFinding(refusalJump?.xyz || (finding && findingLocation(finding)?.center),Boolean(refusalJump || finding && blocksPosting(finding)));
  let layers = s.layers;
  if (paths && !s.timeline) layers = {...layers,Part:true};
  if ((paths && s.op && s.timeline && !range.playable) || (!paths && s.planning)) {
    layers = {...layers,Toolpaths:false,Rapids:false};
  }
  viewport.visibility(layers,(paths || s.selectedOnly) ? s.op : null,{
    sim:paths && Boolean(s.timeline || s.staleStockTime != null),toolpaths:paths,picking:s.pickingStock,
    stale:paths && s.planning,staleStockTime:s.staleStockTime,
    simulation:{stock:s.layers.Stock,tool:s.playbackStarted && s.simulation.tool,trail:s.playbackStarted && s.simulation.trail},
    colour:s.colour,drawing:s.drawing,
  });
  if (paths && s.timeline?.count) moveTool();
}

model.addEventListener('change', (event) => render(event.detail));
model.addEventListener('mesh',async ({detail:{layer,bytes,guard,applied}}) => {
  try {
    const data = await bytes;
    if (!guard()) return;
    const options = layer === 'Part' ? [0x8d9aad,1] : layer === 'Stock' ? [0xffb020,.19] : [undefined,undefined];
    if (!await viewport.mesh(layer,data,...options,guard)) return;
    applied?.();
    if (layer === 'Part') {
      if (!viewport.fitted) viewport.fit();
      const finding = s.step === 'paths' && currentFinding();
      if (finding) frameFinding(finding);
      else if (refusalJump) frameFinding(refusalJump);
      viewport.origin(displayWcs());
      currentSelection = undefined;
      s.meshError = null;
    }
    patch(byId('view-controls'),viewMarkup());
    reflectScene();
  } catch (error) {
    if (!guard() || model.observeConflict(error)) return;
    model.loadError({Part:'part_mesh',Stock:'stock_mesh',Fixtures:'fixture_mesh'}[layer],error);
    model.log(`Could not load ${layer.toLowerCase()} geometry: ${error.message}`);
    if (layer === 'Part') {
      s.meshError = 'Part geometry unavailable. The geometry checklist and job settings remain available.';
      render();
    }
  }
});
render();
void model.libraries();
void model.resumeSession();
window.addEventListener('pagehide',() => {
  model.rememberSession();
  seekLog.finish('seek_superseded');
  model.eventLog?.flush(true);
});

function openDialog(title, details, { submit, submitText = 'OK', cancel = 'Cancel', kind } = {}) {
  closeDialog();
  if (s.panel) { s.panel = null; render(); }
  const trigger = document.activeElement;
  modal = { submit, trigger, kind };
  dialog.innerHTML = `<h2 id="dialog-title">${h(title)}</h2><form id="dialog-form">
    <div id="dialog-details">${details}</div><div class="dialog-actions">
    ${button(cancel,'cancel-dialog')}
    ${submit ? `<button type="submit" class="btn primary">${h(submitText)}</button>` : ''}</div></form>`;
  dialog.classList.toggle('drawer',kind === 'readiness');
  if (kind === 'readiness') dialog.show();
  else dialog.showModal();
  if (pickingDialog(kind)) {
    pendingJump = undefined;
    restPlayback();
    render();
  }
}

function closeDialog() {
  const {trigger,kind} = modal || {};
  modal = undefined;
  if (dialog.open) dialog.close();
  if (trigger?.isConnected) trigger.focus({preventScroll:true});
  else if (kind === 'readiness') byId('readiness')?.querySelector('[data-action="readiness-details"]')?.focus({preventScroll:true});
  if (pickingDialog(kind)) render();
}

dialog.addEventListener('cancel',(event) => { event.preventDefault(); if (modal?.kind === 'restore') restorePending = null; closeDialog(); });
progress.addEventListener('cancel',(event) => { event.preventDefault(); if (!closingImport) model.cancel(); });
dialog.addEventListener('submit', (event) => {
  event.preventDefault();
  const submit = modal?.submit;
  const values = new FormData(event.target);
  closeDialog();
  submit?.(values);
});

function setStep(step) {
  if (!s.job) return;
  if (step === 'setup' && s.step !== 'setup') s.previousStep = s.step;
  if (step !== s.step) {
    restPlayback();
    if (s.geometryPick) stopTargetPicking();
    s.selectionFilterByStep[s.step] = s.selectedOnly;
    s.selectedOnly = s.selectionFilterByStep[step] ?? false;
    s.layersByStep[s.step] = s.layers;
    s.layers = s.layersByStep[step] || {...s.layersByStep.paths};
  }
  s.step = step;
  if (step !== 'paths') pendingJump = undefined;
  if (step !== 'post') { codeTarget = undefined; s.codeLine = null; }
  if (step !== 'setup') s.drawing = false;
  render();
}

function jumpSetting(section, fieldId) {
  setStep('setup');
  const target = byId(`setup-${section}`);
  if (!target) return;
  target.open = true;
  target.scrollIntoView({block:'start'});
  const field = typeof fieldId === 'string' && target.querySelector('#' + CSS.escape(fieldId));
  if (field) field.closest('details').open = true;
  (field || target.querySelector('summary')).focus({preventScroll:true});
}

function setSetupSections(open) {
  for (const section of byId('inspector').querySelectorAll('.setup-section')) {
    section.open = open;
    s.setupSections[open ? 'add' : 'delete'](section.dataset.section);
  }
  model.rememberSession();
  render();
}

function selectOp(id, focus = false) {
  const setup = setupForOp(s.job,id);
  if (!setup) return;
  s.panel = null;
  restPlayback();
  pendingJump = undefined;
  refusalJump = undefined;
  s.problem = null;
  if (id !== s.op) {
    if (s.geometryPick) stopTargetPicking();
    s.selectionActive = false;
  }
  s.op = id;
  s.simSetup = setup.id;
  setStep('paths');
  const row = byId(`tree-${id}`);
  row?.scrollIntoView({block:'nearest'});
  if (focus) row?.focus({preventScroll:true});
}

function selectSetup(id, focus = false) {
  if (!s.job.setups.some((setup) => setup.id === id)) return;
  s.panel = null;
  restPlayback();
  pendingJump = undefined;
  refusalJump = undefined;
  s.problem = null;
  if (s.geometryPick) stopTargetPicking();
  s.selectionActive = false;
  s.op = null;
  s.simSetup = id;
  setStep('paths');
  const row = byId(`tree-setup-${id}`);
  row?.scrollIntoView({block:'nearest'});
  if (focus) row?.focus({preventScroll:true});
}

function next() {
  if (s.step === 'post') return downloadProgram();
  setStep(s.step === 'setup' ? 'paths' : 'post');
  byId(`step-${s.step}`)?.focus();
}

function openPost() {
  if (s.job) setStep('post');
}

function confirmPost() {
  const reviewed = s.postResult;
  const token = reviewed?.export?.confirmationKey;
  if (!token || !s.verified || s.pending || s.offline) return;
  const { confirmationText, criticalReviewReasons = [] } = reviewed.export;
  const reasons = reviewed.export.blockedReasons.map((reason) => `<li>${criticalReviewReasons.includes(reason) ? '<strong>Safety-critical</strong> · ' : ''}${h(reason)}</li>`).join('');
  openDialog('Confirm program override',`<p>These findings stay open on the job. The program header records the override.</p><ul>${reasons}</ul>
    ${field('post-confirmation','Type ' + confirmationText,'',{extra:`required autocomplete="off" pattern="${h(confirmationText)}"`})}`,{
    submitText:'Post anyway',submit:(values) => {
      if (s.postResult !== reviewed || s.pending || !s.verified || s.offline) {
        model.report(new Error('The program changed. Review its current export checks.'));
        return;
      }
      model.invalidatePost();
      s.postConfirmation = {key:token,text:values.get('post-confirmation')};
      render();
    },
  });
}

function objectPath(path,value) {
  return path.split('.').reduceRight((tail,key) => ({[key]:tail}),value);
}

// Enter the write queue immediately to gate verification, save and download.
// Collect checkbox changes until the operator pauses, then send one settings patch.
function editToolSelection(update) {
  const original = s.job.settings.tools || {};
  const current = s.toolDraft?.jobId === s.job.jobId ? s.toolDraft : original;
  const next = {
    allowed:[...(current.allowed ?? s.tools.map(({id}) => id))],
    restrict:Boolean(current.restrict),
  };
  update(next);
  const existing = current === s.toolDraft && !current.sealed;
  const batch = existing ? current : {jobId:s.job.jobId};
  Object.assign(batch,next);
  s.toolDraft = batch;
  if (!existing) {
    const epoch = model.epoch;
    const quiet = new Promise((resolve) => { batch.finish = resolve; });
    model.enqueue('Change carousel tools',async (id) => {
      await quiet;
      if (epoch !== model.epoch) return;
      try {
        return await api.settings(id,{tools:{restrict:batch.restrict,allowed:batch.allowed}});
      } catch (error) {
        if (error.status !== 0 && s.toolDraft === batch) s.toolDraft = null;
        throw error;
      }
    },{ after:() => { if (s.toolDraft === batch) s.toolDraft = null; } });
  } else render();
  clearTimeout(batch.timer);
  batch.timer = setTimeout(() => {
    batch.sealed = true;
    batch.finish();
  },450);
}

function settings(path,value) {
  const [group,field,surface] = path.split('.');
  const before = s.job?.settings.material;
  const label = field === 'finishAllowance' && surface ? `finish allowance on ${surface}` : titleCase(path.split('.').at(-1)).toLowerCase();
  if (group === 'stock') return editStock(`Change ${label}`,(job) => {
    const patch = objectPath(path,value).stock;
    if (field === 'mode') {
      const size = stockSize(job);
      if (value === 'box') patch.size = size;
      if (value === 'explicit') Object.assign(patch,stockModelBounds(job));
      if (value === 'cylinder') { patch.diameter = Math.max(size[0],size[1]); patch.height = size[2]; }
    }
    return patch;
  });
  const patch = objectPath(path,value);
  let prior;
  model.enqueue(`Change ${label}`,(id,job) => {
    prior = job;
    if (field === 'finishAllowance' && surface) {
      patch.prefs.finishAllowance = {...finishAllowances(job.settings.prefs?.finishAllowance),[surface]:value};
    }
    return api.settings(id,patch);
  },{
    after:(result) => {
      if (path === 'material') {
        const entry = s.materials.find((material) => material.id === value);
        // Without a plan in the response the change is counted when it arrives.
        s.materialChange = { ...result?.changed, prior:result?.changed ? null : prior, before:nameFor(s.materials,before), coolant:entry?.recommendedCoolant };
      }
      if (path === 'post') {
        s.postOptions.options = {};
        s.fileIndex = 0;
      }
    },
  });
}

function editStock(label, patch) {
  model.enqueue(label,(id,job) => api.settings(id,{stock:patch(job)}),{
    previewStock: (job) => {
      const edit = patch(job);
      const stock = {...job.settings.stock,...edit};
      if (edit.perSide) stock.perSide = {...job.settings.stock.perSide,...edit.perSide};
      return {...job,settings:{...job.settings,stock}};
    },
  });
}

function openToolLibrary() {
  openDialog('Tool library',toolLibraryDialog(s.tools),{cancel:'Close',kind:'tool-library'});
}

function openToolEditor(mode, source, initial, error, id = mode === 'edit' ? source : `tool-${crypto.randomUUID()}`) {
  const tool = s.tools.find((tool) => tool.id === source);
  const values = initial || (tool ? {...tool,name:mode === 'duplicate' ? `${tool.name} copy` : tool.name}
    : {type:'end_mill',flutes:3});
  openDialog(`${titleCase(mode)} tool`,(error ? note(error,'bad') : '') + toolEditor(values),{
    kind:'tool-editor',submitText:'Save tool',submit:(data) => {
      const fields = Object.fromEntries([...data].map(([key,value]) =>
        [key,['name','type','barrel_form'].includes(key) ? value : value === '' ? null : Number(value)]));
      if (fields.type === 'barrel_mill') {
        const {barrel_form:form,profile_radius,contact_zone_length,crown_height} = fields;
        fields.barrel = {form,profile_radius,contact_zone_length,crown_height};
        delete fields.barrel_form;
        delete fields.profile_radius;
        delete fields.contact_zone_length;
        delete fields.crown_height;
        fields.diameter ??= null;
        fields.tip_diameter ??= null;
        fields.taper_angle ??= null;
      }
      if (mode === 'duplicate') fields.copyFrom = source;
      model.enqueue(`${titleCase(mode)} tool · ${fields.name}`,(jobId) => api.saveTool(jobId,id,fields),{
        after:() => { if (!modal) openToolLibrary(); },
        failed:(error) => { if (!modal) openToolEditor(mode,source,fields,error.message,id); },
      });
    },
  });
}

function editOp(id, patch, label, after) {
  if (id) model.enqueue(label,(jobId) => api.editOp(jobId,id,patch),{after});
}

function mutateFixtures(label, edit, options) {
  model.enqueue(label,(jobId,job) => {
    const fixtures = structuredClone(job.fixtures || {items:[]});
    if (edit(fixtures,job) === false) return {rev:job.rev,job};
    return api.fixtures(jobId,fixtures);
  },options);
}

function addFixture(kind, overrides) {
  if (!s.job || s.addingFixture) return;
  s.addingFixture = true;
  let item;
  mutateFixtures(kind === 'clamp' ? 'Add clamp' : 'Add keep-out',(fixtures) => {
    const items = fixtures.items ||= [];
    if (item) {
      const existing = items.find(({id}) => id === item.id);
      if (existing) {
        // A reconnect can retry a write whose response was lost.
        if (Object.entries(item).every(([key,value]) => JSON.stringify(existing[key]) === JSON.stringify(value))) return false;
        throw new Error(`Fixture ${item.id} was added elsewhere. Review the current fixtures.`);
      }
    } else {
      const prefix = kind === 'clamp' ? 'C' : 'K';
      const index = Math.max(0,...items.map(({id}) => id.startsWith(prefix) ? Number(id.slice(1)) || 0 : 0))+1;
      item = {
        id:prefix+index,kind,...(overrides?.corner ? {} : {center:[0,0]}),size:kind === 'clamp' ? [25,15] : [20,20],
        ...(kind === 'clamp' ? {height:20} : {}), appliesTo:'all', ...overrides,
      };
    }
    items.push(item);
  },{settled:() => { s.addingFixture = false; }});
}

function displayWcs() {
  return s.job?.setups.find(({id}) => id === displaySetup(s))?.wcs || s.job?.settings.wcs || 'G54';
}

function partBounds() {
  const setup = s.job.setups.find(({id}) => id === displaySetup(s));
  const bounds = setup?.partBounds ?? (setup === s.job.setups[0] ? s.job.file.bounds : null);
  if (bounds?.min && bounds?.max) return [bounds.min,bounds.max];
  if (viewport.bounds && !viewport.bounds.isEmpty()) {
    const {min,max} = viewport.bounds;
    return [min.toArray(),max.toArray()];
  }
  const [sx,sy,sz] = s.job.file.size || [0,0,0];
  const {x,y,z} = s.job.settings.origin || {};
  const lower = (axis,size) => axis === 'min' ? 0 : axis === 'max' ? -size : -size/2;
  const min = [lower(x,sx),lower(y,sy),z === 'bottom' ? 0 : -sz-(z === 'partTop' ? 0 : s.job.settings.stock?.top || 0)];
  return [min,[min[0]+sx,min[1]+sy,min[2]+sz]];
}

function cornerDialog() {
  openDialog('Keep-out at part corner',keepoutDialog(),{submitText:'Add keep-out',submit:(data) => {
    const size = [+data.get('corner-x'),+data.get('corner-y')];
    const [x,y] = data.get('corner').split('-');
    const corner = (x === 'min' ? '-X' : '+X') + (y === 'min' ? '-Y' : '+Y');
    const depth = data.get('corner-depth-mode') === 'all' ? 'all' : Number(data.get('corner-depth'));
    addFixture('keepout',{corner,size,depth});
  }});
}

function targetTemplate(session) {
  return featuresPanel(s,session.draft,session.filter,session.query) +
    `<p>${button('Pick in 3D…','targets-in-view',{disabled:!viewport.renderer})}</p>`;
}

function updateTargetDialog() {
  patch(byId('dialog-details'),targetTemplate(modal));
  if (modal.add) {
    dialog.querySelector('[type=submit]').disabled = !Object.values(modal.draft).some((ids) => ids.length);
  }
}

function openTargets(add) {
  const draft = structuredClone(s.selected);
  const kind = add?.kind;
  if (add && kind === 'chamfer') {
    delete draft.faces;
    delete draft.features;
  }
  const filter = kind === 'chamfer' || kind === 'contour' ? 'edges'
    : ['spot','drill','peck','tap','threadMill','bore','counterbore'].includes(kind) ? 'holes'
    : add ? 'faces' : '';
  showTargetDialog({draft,filter,query:'',add});
}

function showTargetDialog(session) {
  const {add} = session;
  openDialog(add ? `Pick targets for ${add.label}` : 'Choose geometry',targetTemplate(session),{
    kind:'targets',submitText:add ? 'Add operation' : 'Select checked geometry',
    submit:() => finishTargets(session),
  });
  // Use the dialog's state for checklist edits and the same draft in the view.
  session = Object.assign(modal,session);
  updateTargetDialog();
}

function finishTargets({draft,add}) {
  if (s.geometryPick) stopTargetPicking();
  const targets = Object.fromEntries(Object.entries(draft).filter(([,ids]) => ids.length));
  if (add) {
    addOp(add.kind,add.setup,targets);
    render();
    return;
  }
  s.selected = targets;
  s.pickPoint = null;
  render();
}

function startTargetPicking({draft,filter,query,add}) {
  closeDialog();
  restPlayback();
  const mode = filter === 'edges' || draft.edges?.length ? 'Edges'
    : filter === 'holes' || draft.features?.length ? 'Features' : 'Faces';
  s.geometryPick = {draft,filter,query,add,previous:s.selected,previousMode:s.selectionMode,previousPoint:s.pickPoint};
  Object.assign(s,{selected:draft,pickPoint:null,selectionMode:mode});
  byId('view').focus();
  render();
}

function stopTargetPicking() {
  const session = s.geometryPick;
  s.selected = session.previous;
  s.selectionMode = session.previousMode;
  s.pickPoint = session.previousPoint;
  s.geometryPick = null;
}

function showPickChecklist() {
  const session = s.geometryPick;
  if (!session) return;
  stopTargetPicking();
  render();
  showTargetDialog(session);
}

function toggleTarget(targets, key, id, extend) {
  const selection = extend ? {...targets} : {};
  const ids = new Set(selection[key] || []);
  if (id != null) {
    if (extend && ids.has(id)) ids.delete(id);
    else ids.add(id);
  }
  selection[key] = [...ids];
  return selection;
}

function pick(hit, extend) {
  const op = activeOp(s);
  if (s.step === 'post' || s.job?.rev < model.revFloor) return;
  if (s.panel) {
    const key = panelPickMode()?.toLowerCase();
    if (!key) return;
    const id = geometryHit(hit,key);
    if (!id) return;
    if (s.panel.key === 'axis') {
      Object.assign(s.panel.draft,{face:id,flip:false});
      s.panel.pickPoint = hit.xyz;
      refreshAxisPanel();
    } else if (s.panel.key === 'boundary') toggleBoundaryEdge(id);
    else if (s.panel.key === 'limits') updateZone(s.panel.draft,'zone-face',id);
    else setPanelTargets(key,pickIds(key,id));
    render();
    return;
  }
  if (!s.geometryPick && !s.selectionActive && op?.params?.holdingTabs?.value && op.params?.tabPlacement?.value === 'pick') {
    tabPosition((positions) => positions.push(hit.xyz.slice(0,2)));
    return;
  }
  const key = s.selectionMode.toLowerCase();
  const id = geometryHit(hit,key);
  const toggling = s.geometryPick || s.selectionActive;
  if (toggling && !id) return;
  s.selected = toggleTarget(s.selected,key,id,extend || toggling);
  if (s.geometryPick) s.geometryPick.draft = s.selected;
  s.pickPoint = hit.vertex || hit.xyz;
  render();
}

function geometryHit(hit,key) {
  return hit[key.slice(0,-1)] ?? (key === 'features' && hit.face
    ? s.features.find((entry) => featureTargets(entry) === key && entry.faces?.includes(hit.face))?.id
    : undefined);
}

function geometryHighlights(selection) {
  if (!selection.features?.length) return selection;
  const faces = s.features.filter((entry) => selection.features.includes(entry.id)).flatMap((entry) => entry.faces || []);
  return {...selection,faces:[...new Set([...(selection.faces || []),...faces])]};
}

function panelPickMode() {
  return isTargetPanel(s.panel?.key) ? s.panel.mode : geometryPickMode(s.panel);
}

function pickIds(key,id) {
  return s.panel?.key === 'faces' && key === 'faces' && s.panel.tangent
    ? tangentFaces(s.features,id,s.panel.angle) : [id];
}

function setPanelTargets(key,ids,checked) {
  const draft = s.panel.draft;
  const selected = new Set(draft[key]);
  const add = checked ?? !ids.every((id) => selected.has(id));
  for (const id of ids) {
    if (add) selected.add(id);
    else selected.delete(id);
  }
  s.panel.draft = {...draft,[key]:[...selected]};
}

function toggleBoundaryEdge(id) {
  const draft = s.panel.draft;
  draft.edges = toggleTarget({edges:draft.edges},'edges',id,true).edges;
}

function hoverGeometry(hit) {
  const key = (s.panel ? panelPickMode() : s.selectionMode)?.toLowerCase();
  if (!key) return;
  const id = geometryHit(hit,key);
  if (!id) return;
  const ids = pickIds(key,id);
  return {id:ids.join(','),selection:geometryHighlights({[key]:ids})};
}

function selectedTargets(kind, selection) {
  const targets = Object.fromEntries(Object.entries(selection).filter(([, ids]) => ids.length));
  if (kind === 'chamfer' && targets.faces?.length) {
    const edges = s.features.filter((f) => f.kind === 'edge' && f.faces?.some((face) => targets.faces.includes(face))).map(({id}) => id);
    if (edges.length) { delete targets.faces; targets.edges = [...new Set([...(targets.edges || []),...edges])]; }
  }
  return targets;
}

function addOp(kind, setupId, selection = s.selected) {
  const setup = setupId || displaySetup(s);
  const targets = selectedTargets(kind,selection);
  const label = Object.values(operationGroups).flat().find(([id]) => id === kind)?.[1] || titleCase(kind);
  if (!Object.keys(targets).length) {
    openTargets({kind,setup,label});
    return;
  }
  closeDialog();
  const selected = s.op;
  model.enqueue(`Add ${label}`,(id,job) => api.addOp(id,{kind,setup,targets,after:insertAfter(job,setup,kind,selected)}),{
    after:(result,job) => {
      if (!result?.op) return;
      s.op = result.op.id;
      s.simSetup = setup;
      const ops = setupForOp(job,s.op)?.ops || [];
      const index = ops.findIndex(({id}) => id === s.op);
      s.opMessage = {id:s.op,text:`Added ${result.op.name}. ${index > 0 ? `Placed after op ${ops[index-1].n} ${ops[index-1].name}.` : 'Placed first in this setup.'}`};
      setStep('paths');
      queueMicrotask(() => byId('op-name')?.focus());
    },
  });
}

function updateBulkFeedsDialog() {
  const selected = byId('bulk-scope').value === 'ops';
  byId('bulk-ops').hidden = !selected;
  byId('bulk-scale-help').hidden = byId('bulk-field').value !== 'scaleSpeeds';
  dialog.querySelector('[type=submit]').disabled = selected && !byId('bulk-ops').querySelector('input:checked');
}

function openBulkFeeds(scope) {
  if (s.geometryPick || s.selectionActive) {
    if (s.geometryPick) stopTargetPicking();
    s.selectionActive = false;
    render();
  }
  openDialog('Bulk edit feeds & speeds',bulkFeedsDialog(s,scope === 'material'),{
    kind:'bulk-feeds',submitText:'Apply to matching operations',submit:(data) => {
      const [mode,...parts] = String(data.get('bulk-scope')).split(':');
      const selection = mode === 'ops' ? [...data.keys()].filter((key) => key.startsWith('bulk-op-'))
        .map((key) => key.slice('bulk-op-'.length)) : parts.join(':');
      const patch = {scope:{[mode]:selection},field:data.get('bulk-field'),value:Number(data.get('bulk-value'))};
      model.enqueue('Edit cutting values in bulk',(id) => api.bulkFeeds(id,patch),{
        after:(result,job) => {
          const edited = result.bulkEdit;
          if (!edited) return;
          const skipped = edited.skipped.map(({id,reason}) => {
            const op = allOps(job).find((op) => op.id === id);
            return `${op?.name || 'Operation'} · ${reason}`;
          });
          skipped.forEach((entry) => model.log(entry));
          s.message = `Updated ${edited.applied.length} operation${edited.applied.length === 1 ? '' : 's'}.` +
            (skipped.length ? ` Skipped ${skipped.length}. ${skipped[0]}` : '');
        },
      });
    },
  });
  updateBulkFeedsDialog();
}

function moveSelected(delta) {
  const op = activeOp(s);
  if (!op) return;
  model.enqueue(`Move ${op.name}`,(id,job) => {
    const setup = setupForOp(job,op.id);
    if (!setup) throw new Error(`${op.name} is no longer in this job.`);
    // The server moves the operation within its current order, so a list drawn before the last plan cannot move another one.
    return api.reorder(id,{setup:setup.id,op:op.id,by:delta});
  },{
    after:(result,job) => {
      const ops = setupForOp(job,op.id)?.ops || [];
      const index = ops.findIndex(({id}) => id === op.id);
      if (index < 0 || s.op !== op.id) return;
      s.opMessage = {id:op.id,text:`Moved ${op.name}. ${index > 0 ? `Now after op ${ops[index-1].n} ${ops[index-1].name}.` : 'Now first in this setup.'}`};
    },
  });
}

function tabPosition(update,id = s.op) {
  model.enqueue('Edit holding tabs',(jobId,job) => {
    const op = allOps(job).find((entry) => entry.id === id);
    const positions = structuredClone(op.params?.tabPositions?.value || []);
    update(positions);
    return api.editOp(jobId,id,{params:{tabPositions:positions},reset:['tabCount']});
  });
}

function syncSimulation() {
  const job = s.job;
  const rev = job?.rev;
  const setup = s.simSetup;
  const plan = job?.planRevision === undefined ? rev : job.planRevision;
  const key = !job ? null : !s.planning && plan != null && rev >= model.revFloor ? JSON.stringify([model.epoch,plan]) : undefined;
  const checked = key && !s.pending && !s.planning && s.verified && s.verification?.rev === rev;
  // A planning snapshot has no plan identity. Keep only the previous setup's
  // loaded volume as visual context; the old timeline cannot drive playback.
  const oldSetup = s.planning && viewport.volumeMesh && viewport.simulationKey === setup &&
    model.lastCheckedJob?.setups.find(({id}) => id === setup);
  s.staleStockTime = oldSetup && (!s.op || oldSetup.ops.some(({id}) => id === s.op))
    ? focusRange(stockCache.entry(setup).timeline,oldSetup.ops,s.op).t0 : null;
  if (stockCache.select(key,checked ? rev : undefined,setup)) {
    seekLog.finish('seek_superseded');
    lastPlaybackFrame = undefined;
    Object.assign(s,{
      timeline:null, simResolution:null, simResolutionLimit:null, simPending:null, simError:null, simFallback:null,
      playing:false, playbackStarted:false, jointValues:null,
      playhead:{index:-1,fraction:0,time:0},
    });
    if (pendingJump?.rev < model.revFloor) pendingJump = undefined;
  }
  if (!checked || !setup) {
    if ((!s.planning || viewport.simulationKey !== setup) && viewport.simulationManifest) viewport.setSimulation(null);
    return;
  }
  const entry = stockCache.entry(setup);
  if (entry.timeline && !s.timeline) {
    if (entry.timelineRev !== rev) {
      // The native manifest embeds the authoring revision's operation names and verification
      // findings. Current findings come from /verify; only the motion is reused across edits.
      const names = new Map(job.setups.find(({id}) => id === setup).ops.map(({id,name}) => [id,name]));
      entry.timeline = {...entry.timeline,problems:[],ops:entry.timeline.ops.map((op) => ({...op,name:names.get(op.id)}))};
      entry.timelineRev = rev;
    }
    activateTimeline(entry.timeline,setup);
  }
  stockCache.warm(job.setups,s.playing);
  s.simResolutionLimit = entry.coarseOnly ? 192 : null;
  s.simError = entry.errors.get(192) || entry.errors.get(384);
  s.simPending = entry.requests.keys().next().value ?? null;
  if (entry.empty) return;
  if (!viewport.canRenderVolume || entry.noVolume || (entry.timeline && entry.errors.has(192))) {
    s.simFallback = 'Stock unavailable. Timeline playback is available.';
  } else {
    s.simFallback = null;
    if (s.timeline && (s.playing || !viewport.useVolume(384))) viewport.useVolume(192);
  }
  s.simResolution = viewport.volumeResolution ?? null;
}

function activateTimeline(timeline, key) {
  s.timeline = timeline;
  s.jointValues = new Float64Array(timeline.joints.length);
  const {kinematics,ops,tools} = timeline;
  viewport.setSimulation({kinematics,ops,tools},key);
}

function applyPendingJump() {
  const {id,rev,setup} = pendingJump;
  pendingJump = undefined;
  if (rev !== s.job.rev || setup !== s.simSetup || id !== s.problem) return;
  const problem = currentFinding();
  if (problem) {
    seekFinding(problem);
    if (viewport.fitted) frameFinding(problem);
  }
}

function writeText(id, value) {
  const element = byId(id);
  if (element && element.textContent !== value) element.textContent = value;
}

function updatePlaybackText(captionChanged = true) {
  if (s.step !== 'paths') return;
  const timeline = s.timeline;
  const {index,time:elapsed} = s.playhead;
  const local = elapsed - range.t0;
  writeText('timeline-position',range.playable ? `${time(local)} / ${time(range.t1-range.t0)}` : '—');
  const slider = byId('program-position');
  if (slider && Number(slider.value) !== local) slider.value = local;
  const op = timeline?.ops[timeline.op[index]];
  const tool = timeline?.tools[timeline.tool[index]];
  if (captionChanged) writeText('stock-caption',stockCaption(s));
  const tip = viewport.layers.Tool.position;
  const coordinates = ['x','y','z'].map((axis) => `${axis.toUpperCase()} ${displayNumber(tip[axis],2)}`);
  writeText('tool-position',s.playbackStarted ? [tool?.id,...coordinates].filter(Boolean).join('   ') : '');
  const running = !s.op && s.playing && op && byId(`tree-${op.id}`);
  const previous = byId('tree').querySelector('.running');
  if (previous && previous !== running) {
    previous.classList.remove('running');
    previous.removeAttribute('aria-current');
  }
  if (running && previous !== running) {
    running.classList.add('running');
    running.setAttribute('aria-current','true');
  }
}

function setHead(time) {
  s.playhead = selectionHead(s.timeline,range,time);
  jointsAt(s.timeline,s.playhead,s.jointValues);
}

function moveTool() {
  viewport.move(s.timeline,s.playhead,s.jointValues,s.simulation.view,range.op);
}

function restPlayback() {
  seekLog.finish('seek_superseded');
  s.playing = false;
  s.playbackStarted = false;
  lastPlaybackFrame = undefined;
}

function seek(time, origin = 'jump') {
  if (!range.playable) return;
  const redraw = s.playing || !s.playbackStarted;
  s.playing = false;
  lastPlaybackFrame = undefined;
  s.playbackStarted = true;
  try {
    setHead(time);
    seekLog.begin(model.eventLog,s.job.rev,s.playhead,s.timeline.count,origin);
    if (redraw) render();
    else {
      moveTool();
      updatePlaybackText();
      updatePlayButton();
    }
    if (!viewport.renderer || viewport.contextLost) seekLog.finish('seek_failed');
  } catch (error) {
    viewport.onRenderError();
    throw error;
  }
}

function playbackFrame(now) {
  if (!s.playing || !range.playable) return false;
  const elapsed = lastPlaybackFrame == null ? 0 : now-lastPlaybackFrame;
  lastPlaybackFrame = now;
  const rate = s.speed === 'fit' ? (range.t1-range.t0)/60 : s.speed;
  const previous = s.playhead.index;
  setHead(s.playhead.time + elapsed*rate/1000);
  moveTool();
  const current = s.playhead.index;
  updatePlaybackText(s.timeline.op[previous] !== s.timeline.op[current] || s.timeline.kind[previous] !== s.timeline.kind[current]);
  if (s.playhead.time >= range.t1) {
    s.playing = false;
    lastPlaybackFrame = undefined;
    render();
  }
  return s.playing;
}

document.addEventListener('visibilitychange', () => { lastPlaybackFrame = undefined; });

function updatePlayButton() {
  const button = byId('play');
  if (!button) return;
  const ended = s.playbackStarted && s.playhead.time >= range.t1;
  const label = s.playing ? 'Pause' : ended ? 'Replay' : 'Play';
  const glyph = s.playing ? '❚❚' : ended ? '↻' : '▶';
  button.setAttribute('aria-label',label);
  button.title = label;
  button.textContent = glyph;
}

function togglePlayback() {
  if (!range.playable) return;
  s.playing = !s.playing;
  s.playbackStarted = true;
  lastPlaybackFrame = undefined;
  if (s.playing && s.playhead.time >= range.t1) setHead(range.t0);
  render();
  viewport.render();
}

function seekOperation(id) {
  const op = s.timeline?.ops.find((entry) => entry.id === id);
  if (op) seek(op.t0);
}

function problemById(id) {
  if (id != null) return simulationProblems(s).find((problem) => String(problem.id) === String(id));
}

function currentFinding() {
  const problem = problemById(s.problem);
  if (problem && s.verified && simulationProblemSetup(s,problem) === s.simSetup &&
      (!s.op || (problem.op || problem.nearestOp?.id) === s.op)) return problem;
}

function findingLocation(problem) {
  const validPoint = (point) => point?.length === 3 && point.every(Number.isFinite);
  const box = problem.bounds;
  if (validPoint(box?.min) && validPoint(box?.max)) {
    return {
      center:box.min.map((value,axis) => (value + box.max[axis])/2),
      size:box.max.map((value,axis) => value - box.min[axis]),
    };
  }
  const move = hasProblemMove(s,problem) ? s.moves[problem.moveIndex] : null;
  const center = validPoint(problem.xyz) ? problem.xyz : move?.xyz;
  if (!center) return null;
  const size = validPoint(problem.regionSize) ? problem.regionSize :
    move ? move.from.map((value,axis) => Math.abs(value - center[axis])) : [0,0,problem.depth || 0];
  return {center,size};
}

function frameFinding(problem) {
  const location = findingLocation(problem);
  if (location) viewport.zoomToRegion(location.center,location.size);
  else viewport.fit();
}

function jumpProblem(id, focusOperation = true) {
  const problem = problemById(id);
  if (!s.verified || !problem) return;
  const setup = simulationProblemSetup(s,problem);
  const op = problem.op || problem.nearestOp?.id;
  if (focusOperation && op) selectOp(op);
  else if (s.step !== 'paths' || s.simSetup !== setup || (focusOperation && s.op)) selectSetup(setup);
  s.problem = problem.id;
  pendingJump = {id:problem.id,setup,rev:s.job.rev};
  // Untimed findings can be inspected even if this setup has no timeline.
  const finding = currentFinding();
  if (!s.timeline && finding && viewport.fitted) frameFinding(finding);
  render();
  byId('inspector').querySelector('.problems .sel')?.scrollIntoView({block:'nearest'});
}

function seekFinding(problem) {
  if (Number.isFinite(problem.t)) seek(problem.t);
  else if (problem.attemptedMoveIndex != null) return;
  else if (problem.kind === 'left') seek(s.timeline.total);
  else if (problem.op) seekOperation(problem.op);
}

function nextProblem(delta) {
  const problems = selectionProblems(s).filter((problem) => Number.isFinite(problem.t) && !problem.accepted).sort((a,b) => a.t-b.t);
  if (!problems.length) return;
  const {time} = s.playhead;
  const next = delta > 0 ? problems.find(({t}) => t > time) : problems.findLast(({t}) => t < time);
  const id = (next || problems[delta > 0 ? 0 : problems.length-1]).id;
  jumpProblem(id,s.step !== 'paths');
}

function nextMove(delta,byOp = false) {
  const timeline = s.timeline;
  if (!timeline?.count) return;
  const {time} = s.playhead;
  if (!byOp) {
    // Find the nearest strictly earlier or later endpoint, including coincident
    // endpoints of zero-duration segments.
    let lo = 0, hi = timeline.count;
    while (lo < hi) {
      const mid = lo + ((hi-lo) >>> 1);
      const end = timeline.t1[mid];
      if (end < time || (delta > 0 && end === time)) lo = mid+1;
      else hi = mid;
    }
    const boundary = delta > 0 ? timeline.t1[lo] ?? timeline.total : timeline.t1[lo-1] ?? 0;
    seek(boundary);
    return;
  }
  const op = delta > 0 ? timeline.ops.find(({t0}) => t0 > time) : timeline.ops.findLast(({t0}) => t0 < time);
  seek(op?.t0 ?? (delta > 0 ? range.t1 : range.t0));
}

function focusIssue(issue) {
  const targets = issue?.targets || [];
  if (targets.length > 1) {
    openDialog(issue.text,`${issue.detail ? hint(issue.detail) : ''}<ul>${targets.map((target,index) => {
      const op = allOps(s.job).find(({id}) => id === target.op);
      const id = target.feature ?? (op && `Op ${op.n} ${op.name}`) ?? target.field ?? (target.problem == null ? null : `Problem ${target.problem}`);
      return `<li>${id == null ? '' : button(id,'dialog-readiness-target',{value:index})} ${h(target.text || '')} ${target.fix?.patch?.kind ? button(target.fix.label,'dialog-readiness-fix',{value:index,disabled:s.pending || !s.verified}) : ''}</li>`;
    }).join('')}</ul>`,{cancel:'Close'});
    modal.noteTargets = targets;
    return;
  }
  focusIssueTarget(targets[0] || issue?.target || {});
}

function focusIssueTarget(target) {
  if (target.problem != null) return jumpProblem(target.problem);
  if (target.feature) {
    s.selectionMode = 'Features';
    s.selected = {features:[target.feature]};
    s.pickPoint = null;
    setStep('paths');
    return;
  }
  if (target.op) {
    selectOp(target.op,true);
    if (target.field) focusOpField(target.field);
    return;
  }
  if (target.field) {
    const group = target.field.split('.')[0];
    jumpSetting(({post:'machine',wcs:'origin',origin:'origin',prefs:'prefs'})[group] || group, target.field.split('.').at(-1));
  } else {
    selectSetup(target.setup || s.simSetup);
  }
}

function download(text,name,type) {
  const objectURL = URL.createObjectURL(new Blob([text],{type}));
  const anchor = Object.assign(document.createElement('a'),{href:objectURL,download:name});
  anchor.click();
  setTimeout(() => URL.revokeObjectURL(objectURL),5000);
}
const baseName = () => s.job.file.name.replace(/\.(step|stp)$/i,'');
function downloadProgram() {
  if (!canDownload(s)) return;
  for (const file of s.postFiles) download(file.text,file.name,'text/plain;charset=utf-8');
}

async function saveJob() {
  if (!s.job || s.pending || s.offline) return;
  const rev = s.job.rev, id = s.job.jobId || model.jobId, name = `${baseName()}.chipwise.json`;
  try {
    const payload = JSON.parse(await api.save(id));
    if (model.jobId !== id || s.job.rev !== rev || s.pending) return;
    const envelope = {
      format:'chipwise-workbench', version:1, file:s.job.file, job:payload,
      sample:model.sample, postOptions:s.postOptions,
    };
    download(JSON.stringify(envelope,null,2),name,'application/json');
  } catch (error) { model.report(error); }
}

async function openInput(input) {
  if (typeof input === 'string') {
    restorePending = null;
    return model.open(input);
  }
  if (/\.json$/i.test(input.name)) {
    try {
      const data = JSON.parse(await input.text());
      const envelope = data.format === 'chipwise-workbench' ? data : {job:data,file:data.file,sample:data.sample,postOptions:data.postOptions};
      const resume = async (source) => {
        restorePending = null;
        await model.open(source,envelope.job,envelope.postOptions);
      };
      const missingStep = (file) => {
        restorePending = {file,resume};
        openDialog('Open the STEP for this saved job',hint(`Choose ${file.name} to restore the saved settings and operations.`)+
          `<p>Expected SHA-256 <code class="restore-hash">${h(file.sha256)}</code></p>`+
          '<p id="restore-step-error" class="bad" role="alert" hidden></p>'+
          `<p>${button('Choose matching STEP…','open',{style:'primary'})}</p>`,{cancel:'Close',kind:'restore'});
      };
      return model.open(null,envelope.job,envelope.postOptions,missingStep);
    } catch (error) { model.report(error); }
    return;
  }
  if (!/\.(step|stp)$/i.test(input.name)) return model.report(new Error('Open a .step, .stp, or .chipwise.json file.'));
  if (restorePending) {
    const sha = restorePending.file?.sha256;
    if (sha && /^[a-f0-9]{64}$/i.test(sha) && globalThis.crypto?.subtle) {
      const hash = await crypto.subtle.digest('SHA-256',await input.arrayBuffer());
      const actual = [...new Uint8Array(hash)].map((byte) => byte.toString(16).padStart(2,'0')).join('');
      if (actual !== sha.toLowerCase()) {
        const error = byId('restore-step-error');
        if (error) {
          error.textContent = 'The selected STEP does not match the saved job.';
          error.hidden = false;
        }
        return;
      }
    }
    closeDialog();
    return restorePending.resume(input);
  }
  await model.open(input);
}

function excludeRegion(featuresOnly) {
  const ids = Object.values(s.selected).flat();
  const selected = s.features.filter((feature) => ids.includes(feature.id));
  const bounds = selected.find((feature) => feature.bounds)?.bounds;
  const xy = s.pickPoint?.slice(0,2) || selected.find((feature) => feature.center)?.center?.slice(0,2) || [0,0];
  const size = bounds ? [bounds[1][0]-bounds[0][0],bounds[1][1]-bounds[0][1]] : [20,20];
  openDialog(featuresOnly ? 'Exclude feature' : 'Exclude region (keep-out)',
    hint('The keep-out applies to every operation.') +
    ['X','Y'].map((axis,i) => field(`exclude-center-${i}`,`Centre ${axis}`,xy[i],{type:'number',unit:'mm',extra:'required'})).join('') +
    ['X','Y'].map((axis,i) => field(`exclude-size-${i}`,`Size ${axis}`,size[i] || 20,{type:'number',unit:'mm',min:.01,extra:'required'})).join(''),{
      submitText:'Add keep-out',
      submit:(data) => addFixture('keepout',{
        center:[+data.get('exclude-center-0'),+data.get('exclude-center-1')],
        size:[+data.get('exclude-size-0'),+data.get('exclude-size-1')],
      }),
    });
}

function setOrigin() {
  const entry = s.features.find((feature) => Object.values(s.selected).flat().includes(feature.id));
  const work = s.pickPoint || entry?.center || [0,0,entry?.z ?? 0];
  const frame = s.job.setups.find(({id}) => id === displaySetup(s))?.frame;
  const point = frame ? frame.originModel.map((origin,i) =>
    origin + work.reduce((sum,value,j) => sum + value*frame.rotation[j][i],0)) : work;
  openDialog('Set custom origin',['X','Y','Z'].map((axis,i) =>
    field(`origin-point-${i}`,`Origin ${axis}`,point[i],{type:'number',unit:'mm',extra:'required'})).join(''),{
    submitText:'Set origin',submit:(data) => settings('origin',{custom:[0,1,2].map((i) => Number(data.get(`origin-point-${i}`)))}),
  });
}

function openPanel(key) {
  const op = activeOp(s);
  if (!op || s.pending || s.planning || s.job.rev < model.revFloor) return;
  const row = selectionRows(s,op).find((row) => row.key === key && row.editable);
  if (!row) return;
  if (s.geometryPick) stopTargetPicking();
  s.selectionActive = false;
  s.selected = {};
  s.pickPoint = null;
  if (key !== 'compensation') {
    pendingJump = undefined;
    restPlayback();
  }
  s.panel = startPanel(s,op,row,key === 'boundary' ? partBounds() : undefined);
  if (key === 'axis') refreshAxisPanel();
  render();
  byId('inspector').querySelector('[data-action="cancel-panel"]')?.focus({preventScroll:true});
}

function refreshAxisPanel() {
  const panel = s.panel, op = activeOp(s);
  const epoch = model.epoch;
  const update = () => {
    patch(byId('axis-result'),axisResult(s,op,panel));
    patch(byId('inspector').querySelector('.panel-footer'),panelFooter(s,op,panel));
    viewport.panelPreview(panel,op,setupForOp(s.job,s.op),s.features);
  };
  void refreshAxis(s,panel,op,(body) => api.axisPreview(model.jobId,op.id,body,panel.rev).catch((error) => {
    if (model.epoch === epoch) model.observeConflict(error);
    throw error;
  }),() => model.epoch === epoch && panel.rev >= model.revFloor && !s.pending && !s.planning,update);
  update();
}

function setAxisMode(mode) {
  const {draft,axisPreview} = s.panel;
  if (mode === 'rotary' && draft.mode !== mode && axisPreview?.result) {
    Object.assign(draft.angles,axisPreview.result.angles);
  }
  draft.mode = mode;
  refreshAxisPanel();
  render();
}

function cancelPanel() {
  const key = s.panel?.key;
  s.panel = null;
  render();
  byId('inspector').querySelector(`[data-action="open-panel"][data-value="${key}"]`)?.focus({preventScroll:true});
}

function applyPanel() {
  const panel = s.panel;
  if (!panel || s.pending || panel.rev !== s.job.rev || panel.rev < model.revFloor) return;
  const op = activeOp(s);
  const change = panelPatch(s,op,panel);
  if (!change) return;
  s.panel = null;
  pendingJump = undefined;
  restPlayback();
  model.enqueue(`Change ${panel.label.toLowerCase()} for op ${op.n}`,(jobId,job) => {
    if (job.rev !== panel.rev) throw new Error('The job changed. Review the current operation before applying this edit.');
    return api.editOp(jobId,panel.opId,change);
  },{retryConflict:false});
}

function focusOpField(path) {
  const key = path.split('.').at(-1);
  if (key === 'stock') return jumpSetting('stock','mode');
  if (key === 'fixtures') return jumpSetting('fixtures');
  if (key === 'underStockClearance') return jumpSetting('fixtures','vise-under-stock');
  const rows = selectionRows(s,activeOp(s));
  const panel = key === 'targets' ? rows[0].key : {
    containment:'boundary',boundary:'boundary',avoid:'limits',height:'limits',floorZ:rows.some(({key}) => key === 'depth') ? 'depth' : 'limits',
    slopeMin:'limits',slopeMax:'limits',breakthrough:'depth',orientation:'axis',compensation:'compensation',
  }[key];
  if (rows.some((r) => r.key === panel && r.editable)) openPanel(panel);
  const control = byId(key === 'toolId' ? 'op-tool' : `param-${key}`);
  const disclosure = control?.closest('details');
  if (disclosure) disclosure.open = true;
  control?.focus();
}

// Preview list items in the same hover layer as a ray hit on the part.
byId('inspector').addEventListener('pointerover',(event) => {
  if (!isTargetPanel(s.panel?.key)) return;
  const item = event.target.closest('[data-preview-target], .target-list label');
  const id = item?.dataset.previewTarget || item?.querySelector('input')?.dataset.bind?.slice('target-row:'.length);
  const feature = id && s.features.find((entry) => entry.id === id);
  const key = feature && featureTargets(feature);
  const ids = key && (item.dataset.previewTarget ? [id] : pickIds(key,id));
  viewport.showHover(ids ? {id:ids.join(','),selection:geometryHighlights({[key]:ids})} : null);
});
byId('inspector').addEventListener('pointerleave',() => {
  if (isTargetPanel(s.panel?.key)) viewport.showHover();
});

// Build the code view only when requested, including after edits to an open preview.
byId('inspector').addEventListener('toggle',(event) => {
  if (event.target.id === 'post-preview' && event.target.open && event.target.isConnected) render();
},true);

function showCodeLine(line) {
  if (s.codeQuery) { s.codeQuery = ''; render(); }
  const node = byId('post-preview')?.querySelector(`[data-line="${Number(line)}"]`);
  const details = node?.closest('details');
  if (details) details.open = true;
  node?.scrollIntoView({block:'start'});
}

function openProblemCode(id) {
  const problem = problemById(id);
  if (!(problem?.line > 0)) return;
  s.problem = problem.id;
  codeTarget = {id:problem.id,line:problem.line,op:problem.op || problem.nearestOp?.id,setup:simulationProblemSetup(s,problem)};
  s.codeLine = problem.line;
  s.codeQuery = '';
  openPost();
}

function focusCodeTarget() {
  if (!codeTarget || s.step !== 'post') return;
  const preview = byId('post-preview');
  if (!preview) return;
  preview.open = true;
  if (!s.postFiles.length) return;
  const line = codeTarget.line;
  codeTarget = undefined;
  showCodeLine(line);
}

const actions = {
  open:() => byId('open-file').click(),
  sample:openInput,
  'cancel-import':() => model.cancel(),
  'open-earlier':() => model.resume({jobId:s.earlier.jobId}),
  'dismiss-earlier':() => { s.earlier = null; render(); },
  'cancel-dialog':() => { if (modal?.kind === 'restore') restorePending = null; closeDialog(); },
  save:saveJob, next, 'confirm-post':confirmPost, 'go-post':() => { closeDialog(); openPost(); },
  'readiness-details':() => {
    if (modal?.kind === 'readiness') closeDialog();
    else openDialog('Readiness details',currentReadinessDetails(),{kind:'readiness',cancel:'Close'});
  },
  'show-readiness-target':(value) => {
    const [kind,index] = value.split(':');
    closeDialog();
    actions[kind === 'blocker' ? 'blocker' : 'readiness-note'](index);
  },
  'job-summary':() => openDialog('Job summary (text)',`<pre class="summary" id="job-summary" aria-label="Job summary as text">${h(s.summary || 'Loading job summary…')}</pre>`,{kind:'summary',cancel:'Close'}),
  'job-log':() => openDialog('Log',`<pre class="summary" id="job-log">${h(s.log.join('\n'))}</pre>`,{kind:'log',cancel:'Close'}),
  'op-actions':() => {
    const op = activeOp(s);
    if (!op) return;
    const setup = setupForOp(s.job,op.id);
    const index = setup.ops.findIndex((item) => item.id === op.id);
    const unavailable = noStrategy(s,op);
    openDialog('Operation actions',`<p class="menu-caption">${h(op.name)}</p><div class="dialog-menu">
      ${button('Move up','move-op',{value:-1,disabled:index === 0})}
      ${button('Move down','move-op',{value:1,disabled:index === setup.ops.length-1})}
      ${button('Duplicate','duplicate',{disabled:Boolean(unavailable)})}${button(op.enabled === false ? 'Enable' : 'Disable','toggle-op',{disabled:Boolean(unavailable) && op.enabled === false})}
      ${unavailable ? `<p class="hint">${h(unavailable)}</p>` : ''}
      ${button('Delete','delete-op',{style:'danger'})}</div>`,{kind:'actions',cancel:'Close'});
  },
  'setup-actions':(id) => openDialog('Setup actions',`<div class="dialog-menu">
    ${button('+ Add operation…','add-op',{value:id})}${button('Re-suggest all','suggest',{value:id})}${button('+ Add setup','add-setup')}</div>`,{kind:'actions',cancel:'Close'}),
  step:setStep,
  undo:() => model.history('undo'),
  redo:() => model.history('redo'),
  settings:jumpSetting,
  'setup-sections':(value) => setSetupSections(value === 'expand'),
  'select-tools':(mode) => editToolSelection((tools) => {
    tools.allowed = mode === 'all' ? s.tools.map(({id}) => id) : [];
  }),
  'close-setup':() => setStep(s.previousStep),
  retry:() => model.retry(),
  op:(id,element) => selectOp(id,element?.matches('[role=option]')),
  'select-setup':(id,element) => selectSetup(id,element?.matches('[role=option]')),
  'refusal-field':focusOpField,
  'show-refusal':(id) => { selectOp(id); actions['refusal-location'](); },
  'refusal-location':() => {
    const xyz = refusalSetupPoint(activeOp(s));
    if (!xyz) return;
    refusalJump = {xyz,op:s.op,rev:s.job.rev,jobId:s.job.jobId};
    frameFinding(refusalJump);
    reflectScene();
  },
  'refusal-patch':(index) => {
    const op = activeOp(s);
    const action = op?.refusal?.actions?.[index];
    if (!action?.patch || s.pending || s.planning) return;
    const rev = s.job.rev;
    model.enqueue(action.label,(jobId,job) => {
      if (job.rev !== rev) throw new Error('The plan changed. Review the current operation before applying the fix.');
      return api.editOp(jobId,op.id,action.patch);
    },{retryConflict:false});
  },
  blocker:(index) => focusIssue(s.job.readiness?.blockers?.[index]),
  'fix-blocker':(index) => {
    closeDialog();
    const fix = s.job.readiness?.blockers?.[index]?.fix;
    if (fix?.patch?.op && fix.patch.params) editOp(fix.patch.op,{params:fix.patch.params},fix.label);
  },
  'readiness-note':(index) => focusIssue(s.job.readiness?.notes?.[index]),
  'dialog-readiness-target':(index) => {
    const target = modal?.noteTargets?.[index];
    if (!target) return;
    closeDialog();
    focusIssueTarget(target);
  },
  'dialog-readiness-fix':(index) => {
    const fix = modal?.noteTargets?.[index]?.fix;
    if (!fix?.patch?.kind) return;
    closeDialog();
    model.enqueue(fix.label,(id) => api.addOp(id,fix.patch));
  },
  'move-op':(value) => moveSelected(Number(value)),
  duplicate:() => {
    const op = activeOp(s);
    if (op) model.enqueue(`Duplicate op ${op.n}`,(id) => api.duplicate(id,op.id),{
      after:(result) => { if (result.op) selectOp(result.op.id); },
    });
  },
  'toggle-op':() => {
    const op = activeOp(s);
    if (op) editOp(op.id,{enabled:op.enabled === false},`${op.enabled === false ? 'Enable' : 'Disable'} op ${op.n}`);
  },
  'delete-op':() => {
    const op = activeOp(s);
    if (op) openDialog(`Delete operation ${op.n}?`,note(op.name),{
      submitText:'Delete operation',submit:() => model.enqueue(`Delete op ${op.n}`,(id) => api.deleteOp(id,op.id)),
    });
  },
  'add-op':(setupId) => openDialog('Add operation',fillAddDialog(s,setupId || displaySetup(s)),{kind:'add'}),
  'new-op':(kind) => addOp(kind,dialog.open ? byId('operation-setup')?.value : null),
  'deburr-preset':(filter) => addOp('chamfer',byId('operation-setup').value,{filter:filter.split(',')}),
  'deburr-pick':() => openTargets({kind:'chamfer',setup:byId('operation-setup').value,label:'Chamfer / deburr'}),
  'bulk-feeds':openBulkFeeds,
  suggest:(setup) => openDialog('Re-suggest operations',hint('The generator may add, remove or update operations in this setup. Edited operations are kept by default.') +
    check('replace-edited','Replace edited operations too',false),{submitText:'Re-suggest',submit:(data) =>
    model.enqueue('Re-suggest operations',(id) => api.suggest(id,{setup,keepEdited:!data.has('replace-edited')}),{
      after:(result) => { if (result.diff) s.message = `Re-suggested operations · ${countDiff(result.diff.added)} added, ${countDiff(result.diff.removed)} removed, ${countDiff(result.diff.changed)} changed.`; },
    })}),
  'add-setup':() => openDialog('Add setup',
    field('setup-side','Side','bottom',{options:choices(...['top','bottom','front','back','left','right'].map((key) => [key,titleCase(key)]))}) +
    field('setup-fixture','Workholding',s.job.settings.workholding || 'vise',{options:choices(['none','None'],['vise','Vise'],['clamps','Clamps'],['plate','Plate'])}),{
      submitText:'Add setup',submit:(data) => model.enqueue('Add setup',(id) => api.addSetup(id,{side:data.get('setup-side'),fixture:data.get('setup-fixture')})),
    }),
  'open-panel':openPanel,
  'axis-mode':setAxisMode,
  'pick-axis':() => {
    Object.assign(s.panel.draft,{face:null,flip:false});
    setAxisMode('face');
  },
  'flip-axis':() => {
    s.panel.draft.flip = !s.panel.draft.flip;
    refreshAxisPanel();
    render();
  },
  'cancel-panel':cancelPanel,
  'apply-panel':applyPanel,
  'panel-set':(value) => {
    const [key,setting] = value.split(':');
    s.panel.draft[key] = setting;
    render();
  },
  'boundary-edge':(id) => { toggleBoundaryEdge(id); render(); },
  ...Object.fromEntries(['add-zone','select-zone','remove-zone','zone-face'].map((action) =>
    [action,(value) => { updateZone(s.panel.draft,action,value); render(); }])),
  'wear-mode':(mode) => { s.panel.draft.mode = mode; render(); },
  'remove-pick':(id) => {
    const panel = s.panel;
    const key = Object.keys(panel.draft).find((key) => panel.draft[key].includes(id));
    if (key) panel.draft = toggleTarget(panel.draft,key,id,true);
    render();
  },
  'choose-targets':() => s.geometryPick ? showPickChecklist() : openTargets(),
  'targets-in-view':() => startTargetPicking(modal),
  'apply-picked-targets':() => finishTargets(s.geometryPick),
  'cancel-picked-targets':() => { stopTargetPicking(); render(); },
  'all-targets':() => {
    const session = modal || s.panel;
    const draft = structuredClone(session.draft);
    const container = modal ? dialog : byId('inspector');
    for (const el of container.querySelectorAll('[data-bind^="target-row:"]')) {
      const id = el.dataset.bind.slice('target-row:'.length);
      const feature = s.features.find((entry) => entry.id === id);
      if (!feature) continue;
      const type = featureTargets(feature);
      draft[type] = [...new Set([...(draft[type] || []),id])];
    }
    session.draft = draft;
    if (modal) updateTargetDialog(); else render();
  },
  'clear-targets':() => {
    (modal || s.panel).draft = {};
    if (!modal) s.panel.clearRequested = true;
    if (modal) updateTargetDialog(); else render();
  },
  'reset-op':() => editOp(s.op,{reset:'all'},'Reset operation overrides'),
  'reset-param':(key) => editOp(s.op,{reset:[key]},`Reset ${titleCase(key).toLowerCase()}`),
  'fix-param':(key) => {
    const value = activeOp(s)?.params?.[key]?.suggested;
    if (value != null) editOp(s.op,{params:{[key]:value}},`Fix ${key}`);
  },
  'reset-job':() => {
    for (const op of allOps(s.job)) {
      const reset = Object.entries(op.params || {}).filter(([,p]) => p?.source === 'override').map(([key]) => key);
      if (reset.length) editOp(op.id,{reset},`Reset overrides on op ${op.n}`);
    }
  },
  'tab-add':() => tabPosition((positions) => positions.push([0,0])),
  'tab-delete':(index) => tabPosition((positions) => positions.splice(Number(index),1)),
  'selection-mode':(mode) => {
    if (s.panel) {
      if (!isTargetPanel(s.panel.key)) return;
      s.panel.mode = mode;
      s.panel.filter = mode.toLowerCase();
    } else {
      s.selectionMode = mode;
      if (!s.geometryPick) s.selectionActive = true;
    }
    restPlayback();
    render();
  },
  'clear-selection':() => {
    s.selected = {};
    s.pickPoint = null;
    if (s.geometryPick) s.geometryPick.draft = s.selected;
    else s.selectionActive = false;
    render();
  },
  'exclude-region':() => excludeRegion(false),
  'exclude-features':() => excludeRegion(true),
  similar:(filter) => {
    const features = s.features.filter((entry) => matchesFilter(entry,filter));
    if (!features.length) return openTargets();
    s.selected = {[featureTargets(features[0])]:features.map(({id}) => id)};
    s.pickPoint = null;
    render();
  },
  'show-feature-ops':() => {
    const selection = Object.values(s.selected).flat();
    const ops = allOps(s.job).filter((op) => Object.values(op.targets || {}).flat().some((id) => selection.includes(id)));
    openDialog('Operations using this geometry',ops.length ? `<ul>${ops.map((op) => `<li>${button(`${op.n} ${op.name}`,'dialog-op',{value:op.id})}</li>`).join('')}</ul>` : hint('No operations reference the selected geometry.'),{cancel:'Close'});
  },
  'dialog-op':(id) => { closeDialog(); selectOp(id,true); },
  'set-origin':setOrigin,
  layer:(name) => {
    if (name === 'Selected op only') s.selectedOnly = !s.selectedOnly;
    else s.layers[name] = !s.layers[name];
    render();
  },
  'sim-layer':(name) => { s.simulation[name] = !s.simulation[name]; render(); },
  'sim-view':(view) => { s.simulation.view = view; render(); },
  camera:(name) => { s.camera = name; if (name !== 'Top') s.drawing = false; render(); },
  fit:() => { viewport.fit(); viewport.origin(displayWcs()); },
  clamp:() => addFixture('clamp'),
  keepout:() => addFixture('keepout'),
  corner:cornerDialog,
  draw:() => { s.drawing = !s.drawing; if (s.drawing) s.camera = 'Top'; if (s.drawing) byId('view').focus(); render(); },
  'delete-fixture':(id) => mutateFixtures(`Delete fixture ${id}`,(fixtures) => { fixtures.items = fixtures.items.filter((item) => item.id !== id); }),
  machines:() => openDialog('Machine profiles',`<ul>${s.machines.map((entry) => `<li>${h(entry.name)} · ${h(fmt(entry.powerKw,' kW'))}</li>`).join('')}</ul>` +
    hint('The local server supplies the machine profiles.'),{cancel:'Close'}),
  'save-machine':() => {
    const machine = s.job.settings.machine;
    openDialog('Save machine profile',field('profile-name','Profile name',nameFor(s.machines,machine?.profileId),{extra:'required'}) +
      hint('Save a profile JSON file for the local server’s machine library.'),{
      submitText:'Download profile',submit:(data) => {
        const name = String(data.get('profile-name'));
        const id = name.toLowerCase().replace(/[^a-z0-9]+/g,'-').replace(/^-|-$/g,'') || 'custom-machine';
        download(JSON.stringify({...machine,id,name},null,2),`${id}.json`,'application/json');
      },
    });
  },
  tools:openToolLibrary,
  'add-tool':() => openToolEditor('add'),
  'edit-tool':(id) => openToolEditor('edit',id),
  'duplicate-tool':(id) => openToolEditor('duplicate',id),
  colour:(value) => {
    s.colour = value;
    render();
  },
  'retry-sim':() => {
    if (s.simError) stockCache.entry(s.simSetup).errors.delete(s.simError.resolution);
    render();
  },
  verify:() => model.verify(),
  'verified-stock':() => {
    if (!s.timeline?.count || !s.verified || s.pending || s.planning) return;
    s.layers.Stock = true;
    s.colour = 'Deviation';
    selectSetup(s.simSetup);
    seek(s.timeline.total);
  },
  play:togglePlayback, move:(value) => nextMove(Number(value)),
  problem:(id,control) => jumpProblem(id,!control?.closest('#dock')),
  'post-path':(id) => {
    const finding = problemById(s.problem);
    const section = s.postResult?.sections?.find(({op}) => op === id);
    const op = finding?.op || finding?.nearestOp?.id;
    if (finding?.line > 0 && finding.line === s.codeLine && (op ? op === id :
        simulationProblemSetup(s,finding) === setupForOp(s.job,id)?.id &&
        finding.line >= section?.startLine && finding.line <= section?.endLine)) jumpProblem(finding.id);
    else selectOp(id,true);
  },
  'problem-code':openProblemCode,
  fix:(value) => {
    const problem = problemById(value);
    const {op,params,...patch} = problem?.fix?.patch || {};
    if (op) editOp(op,{ ...patch, ...(params ? {params} : {}) },problem.fix.label);
    else if (problem?.fix?.patch?.kind) {
      model.enqueue(problem.fix.label,(id) => api.addOp(id,problem.fix.patch));
    }
  },
  accept:(value) => {
    const problem = problemById(value);
    if (!problem || problem.simOnly || problem.accepted || !s.verified || s.pending) return;
    const {jobId,rev} = s.job;
    const scope = acceptanceScope(s,problem);
    openDialog(scope.title,`<p>${h(scope.description)}</p>`,{
      submitText:scope.action,submit:() => {
        if (!s.verified || s.pending || s.job.jobId !== jobId || s.job.rev !== rev) {
          s.message = 'The job changed. Review the current verification before accepting.';
          render();
          return;
        }
        model.enqueue(scope.action,(id,job) => {
          if (job.rev !== rev) throw new Error('The job changed. Review the current verification before accepting.');
          return api.accept(id,problem.regionFingerprint || value);
        },{affectsGeometry:false});
      },
    });
  },
  'dismiss-message':() => { s.message = null; render(); },
  download:downloadProgram,
  'download-file':(i) => {
    if (canDownload(s) && s.postFiles[i]) download(s.postFiles[i].text,s.postFiles[i].name,'text/plain;charset=utf-8');
  },
  'refresh-post':() => { model.invalidatePost(); render(); },
  'ack-check':(id) => { const entry = s.postResult?.checks?.find((item) => String(item.id) === id); if (entry) s.ackChecks.add(entry.id); render(); },
  'post-plugin':() => openDialog('Add a postprocessor',hint('Install the plugin in the server’s post directory and restart the local server to refresh the list. A plugin supplies an ID, file extension, options schema, and G-code generator.') +
    `<p class="mono">~/.chipwise/posts/</p>`,{cancel:'Close'}),
  'code-line':showCodeLine,
  copy:async () => {
    const file = s.postFiles[s.fileIndex] || s.postFiles[0];
    if (!file) return;
    try { await navigator.clipboard.writeText(file.text); s.message = `Copied ${file.name}.`; render(); }
    catch { model.report(new Error('Clipboard unavailable. Select the program text or download it.')); }
  },
};

function countDiff(value) { return Array.isArray(value) ? value.length : Number(value) || 0; }

document.addEventListener('click',(event) => {
  const popover = event.target.closest('.popover');
  document.querySelectorAll('.popover[open]').forEach((panel) => {
    if (panel !== popover) panel.open = false;
  });
  const control = event.target.closest('[data-action]');
  if (!control || control.disabled) return;
  const action = control.dataset.action;
  if (popover && !control.hasAttribute('aria-pressed')) {
    popover.open = false;
    popover.querySelector('summary').focus();
  }
  if (modal?.kind === 'actions' || (modal?.kind === 'readiness' && dialog.contains(control) && ['problem','op','problem-code','fix','accept'].includes(action))) closeDialog();
  if (action === 'settings' && control.dataset.value === 'machine' && control.getAttribute('aria-label') === 'Change post') {
    jumpSetting('machine','post-processor');
    return;
  }
  actions[action]?.(control.dataset.value,control);
});

document.addEventListener('toggle',(event) => {
  const section = event.target;
  if (!section.isConnected || !section.matches('.setup-section')) return;
  const open = [...byId('inspector').querySelectorAll('.setup-section[open]')].map(({dataset}) => dataset.section);
  if (open.length === s.setupSections.size && open.every((id) => s.setupSections.has(id))) return;
  s.setupSections = new Set(open);
  model.rememberSession();
  render();
},true);

function handleBinding(el, typing = false) {
  const bind = el.dataset.bind;
  if (!bind || el.disabled) return;
  const [type, first, second, third] = bind.split(':');
  if (s.panel && (type === 'panel-field' || type === 'zone-field')) {
    if (s.panel.key === 'axis') {
      if (s.panel.draft.angles[first] !== el.value) {
        s.panel.draft.angles[first] = el.value;
        refreshAxisPanel();
      }
      return;
    }
    if (type === 'zone-field') s.panel.draft.avoid[first][second] = el.value;
    else s.panel.draft[first] = el.validity.badInput ? NaN : el.value;
    if (el.tagName === 'SELECT' || type === 'zone-field' && !typing) render();
    else {
      patch(byId('inspector').querySelector('.panel-footer'),panelFooter(s,activeOp(s),s.panel));
      viewport.panelPreview(s.panel,activeOp(s),setupForOp(s.job,s.op),s.features);
    }
    return;
  }
  if (s.panel && (type === 'panel-tangent' || type === 'panel-angle')) {
    if (type === 'panel-tangent') s.panel.tangent = el.checked;
    else if (el.value !== '' && el.validity.valid) s.panel.angle = Number(el.value);
    viewport.showHover();
    if (!typing) render();
    return;
  }
  if (typing && !['ui','target-search','scrub'].includes(type)) return;
  if (el.type === 'radio' && !el.checked) return;
  if (el.type === 'number' && (el.value === '' || el.validity.badInput)) {
    if (type === 'param' && !el.validity.badInput) editOp(first,{reset:[second]},`Reset ${titleCase(second).toLowerCase()}`);
    return;
  }
  const value = el.type === 'checkbox' ? el.checked : el.type === 'number' || el.type === 'range' ? Number(el.value) : el.value;
  if (type === 'ui') {
    if (s[first] !== value) { s[first] = value; render(); }
  } else if (['bulk-scope','bulk-field','bulk-op'].includes(type)) updateBulkFeedsDialog();
  else if (type === 'tool-type') {
    const data = Object.fromEntries(new FormData(el.form));
    patch(byId('tool-type-fields'),toolTypeFields(data));
  }
  else if (type === 'target-filter' || type === 'target-search') {
    (modal || s.panel)[type === 'target-filter' ? 'filter' : 'query'] = value;
    if (modal) updateTargetDialog(); else render();
  } else if (type === 'target-row') {
    const targetId = bind.slice('target-row:'.length);
    const geometry = s.features.find(({id}) => id === targetId);
    if (!geometry) return;
    const category = featureTargets(geometry);
    const session = modal || s.panel;
    if (modal) {
      const ids = new Set(session.draft[category]);
      if (value) ids.add(targetId);
      else ids.delete(targetId);
      session.draft = {...session.draft,[category]:[...ids]};
      updateTargetDialog();
    } else {
      setPanelTargets(category,pickIds(category,targetId),value);
      render();
    }
  } else if (type === 'settings' && first === 'tools.restrict') editToolSelection((tools) => { tools.restrict = value; });
  else if (type === 'settings') settings(first,value);
  else if (type === 'machine-profile') settings('machine.profileId',value);
  else if (type === 'origin') settings(`origin.${first}`,value);
  else if (type === 'custom-origin') {
    if (!first) settings('origin',value ? {custom:[0,0,0]} : {x:'center',y:'center',z:'stockTop'});
    else {
      model.enqueue('Change custom origin',(id,job) => {
        const custom = [...job.settings.origin.custom];
        custom[Number(first)] = value;
        return api.settings(id,{origin:{custom}});
      });
    }
  } else if (type === 'stock-size') {
    editStock('Change stock size',(job) => {
      const size = [...stockSize(job)];
      size[Number(first)] = value;
      return {size};
    });
  } else if (type === 'stock-bound') {
    editStock('Change stock bounds',(job) => {
      const bound = [...stockModelBounds(job)[first]];
      bound[Number(second)] = value;
      return {[first]:bound};
    });
  } else if (type === 'op') editOp(first,{[second]:value},`Change ${second === 'toolId' ? 'tool' : 'operation name'}`);
  else if (type === 'param') {
    const reset = second === 'tabPlacement' && value !== 'auto' ? ['tabCount'] : undefined;
    editOp(first,{params:{[second]:value},reset},`Change ${titleCase(second).toLowerCase()}`);
  }
  else if (type === 'tab') tabPosition((positions) => { positions[Number(second)][Number(third)] = value; },first);
  else if (type === 'vise') mutateFixtures('Change vise',(fixtures) => { fixtures.vise = {...fixtures.vise,[first]:value}; });
  else if (type === 'fixture') mutateFixtures(`Edit fixture ${first}`,(fixtures) => {
    const item = fixtures.items.find(({id}) => id === first);
    const [key,index] = second.split('.');
    if (index == null) item[key] = value;
    else item[key][Number(index)] = value;
  });
  else if (type === 'fixture-applies') mutateFixtures(`Change operations for ${first}`,(fixtures,job) => {
    fixtures.items.find(({id}) => id === first).appliesTo = value === 'all' ? 'all' : allOps(job).map(({id}) => id);
  });
  else if (type === 'fixture-op') mutateFixtures(`Change operations for ${first}`,(fixtures) => {
    const item = fixtures.items.find(({id}) => id === first);
    const ids = new Set(item.appliesTo);
    if (value) ids.add(second);
    else ids.delete(second);
    item.appliesTo = [...ids];
  });
  else if (type === 'fixture-depth') mutateFixtures(`Change depth of ${first}`,(fixtures) => {
    const item = fixtures.items.find(({id}) => id === first);
    if (item.corner) {
      delete item.zMin;
      delete item.zMax;
      item.depth = value === 'all' ? 'all' : 5;
    } else {
      delete item.depth;
      if (value === 'all') { delete item.zMin; delete item.zMax; }
      else { item.zMin = partBounds()[0][2]; item.zMax = partBounds()[1][2]; }
    }
  });
  else if (type === 'allow-tool') editToolSelection((tools) => {
    const ids = new Set(tools.allowed);
    if (value) ids.add(first);
    else {
      ids.delete(first);
      const number = s.tools.find(({id}) => id === first)?.number;
      if (number != null) ids.delete(`T${number}`);
    }
    tools.allowed = [...ids];
  });
  else if (type === 'chamfer') {
    const opId = s.op;
    model.enqueue('Change chamfer edges',(id,job) => {
      const op = allOps(job).find((op) => op.id === opId);
      const targets = structuredClone(op.targets || {});
      const selected = new Set(targetFilters(targets.filter));
      if (value) selected.add(first);
      else {
        selected.delete(first);
        const excluded = new Set(s.features.filter((f) => matchesFilter(f,first)).map(({id}) => id));
        if (targets.edges) targets.edges = targets.edges.filter((id) => !excluded.has(id));
      }
      const filters = [...selected];
      if (filters.length) targets.filter = filters.length === 1 ? filters[0] : filters;
      else delete targets.filter;
      return api.editOp(id,opId,{targets});
    });
  } else if (type === 'corner-depth') byId('corner-depth-fields').hidden = value === 'all';
  else if (type === 'post' || type === 'post-option') {
    const options = type === 'post' ? s.postOptions : s.postOptions.options;
    const schema = s.posts.find(({id}) => id === s.job.settings.post)?.optionsSchema?.properties?.[first];
    options[first] = schema && ['number','integer'].includes(schema.type) ? Number(value) : value;
    model.invalidatePost();
    render();
  } else if (type === 'speed') { s.speed = value === 'fit' ? value : Number(value); }
  else if (type === 'scrub' && s.timeline) seek(scrubberTime(value,Number(el.max),range.t0,range.t1),'scrub');
  else if (type === 'preview-file') { s.fileIndex = Number(value); s.codeLine = null; render(); }
  else if (type === 'preview-jump' && value) showCodeLine(value);
}

function commitBinding(el) {
  const key = el.dataset.bind;
  const persisted = /^(settings:|machine-profile$|origin:|custom-origin:|stock-size:|stock-bound:|vise:|fixture:|fixture-applies:|fixture-depth:|param:|op:|tab:)/;
  if (key && el.matches('input[type=text],input[type=number],select') && persisted.test(key)) {
    const previous = submittedFields.get(key) ?? el.defaultValue;
    if (el.type === 'number' && (el.validity.badInput || el.value === '' && (!key.startsWith('param:') || previous === ''))) {
      el.value = previous;
      return;
    }
    if (el.hasAttribute('data-positive') && el.value !== '') {
      const value = el.valueAsNumber;
      const invalid = value <= 0 || el.validity.rangeOverflow;
      el.setCustomValidity(invalid
        ? 'Enter a value greater than zero' + (el.max ? ` and at most ${el.max} mm.` : '.')
        : '');
      if (invalid) {
        el.reportValidity();
        return false;
      }
    }
    // Enter commits before blur. The following change event can carry the same value.
    if (submittedFields.get(key) === el.value) return;
    submittedFields.set(key,el.value);
  }
  handleBinding(el);
  if (!s.pending) submittedFields.delete(key);
}

document.addEventListener('change',(event) => {
  if (event.target === byId('open-file')) {
    const file = event.target.files[0];
    event.target.value = '';
    if (file) void openInput(file);
    return;
  }
  const el = event.target;
  const key = el.dataset.bind;
  if (key && drafts.has(key)) return;
  commitBinding(el);
});
document.addEventListener('input',(event) => {
  const el = event.target;
  if (el.hasAttribute('data-positive')) el.setCustomValidity('');
  const key = el.dataset.bind;
  if (key && el.matches('input[type=text],input[type=number]') && !/^(ui:|target-search|panel-field:|zone-field:|panel-angle)/.test(key)) drafts.set(key,el.value);
  handleBinding(el,true);
});
document.addEventListener('focusout',(event) => {
  const el = event.target;
  const key = el.dataset.bind;
  if (key && drafts.has(key) && el.isConnected) {
    drafts.delete(key);
    // Let the pointer or keyboard action that moved focus complete.
    const epoch = model.epoch;
    setTimeout(() => { if (epoch === model.epoch) commitBinding(el); },0);
  }
});

document.addEventListener('keydown',(event) => {
  if (dialog.matches(':modal') || progress.open) return;
  const {key, target, shiftKey, altKey} = event;
  const command = event.ctrlKey || event.metaKey;
  const editable = target.matches('input,select,textarea,[contenteditable=true]');
  const handled = (fn) => { event.preventDefault(); fn(); };
  if (key === 'Escape' && modal?.kind === 'readiness' && !editable) return handled(closeDialog);
  if (key === 'Escape' && s.panel) return handled(cancelPanel);
  if (key === 'Enter' && command) return handled(next);
  if (key.toLowerCase() === 'o' && command) return handled(actions.open);
  if (key.toLowerCase() === 's' && command) return handled(saveJob);
  const timelineFocus = target === byId('view') || target.id === 'program-position' ||
    (target.closest('.transport') && !editable);
  if (s.step === 'paths' && timelineFocus && !command && !altKey) {
    if (key === ' ') return handled(togglePlayback);
    if (key === 'ArrowLeft' || key === 'ArrowRight') return handled(() => nextMove(key === 'ArrowLeft' ? -1 : 1,shiftKey));
  }
  if (key === 'Escape' && s.step === 'paths' && s.playbackStarted) return handled(() => {
    restPlayback();
    s.problem = null;
    render();
  });
  if (editable) {
    if (key === 'Enter' && target.matches('input[type=text],input[type=number]')) return handled(() => {
      if (drafts.delete(target.dataset.bind) && commitBinding(target) === false) return;
      document.activeElement.blur();
    });
    return;
  }
  if (!s.job) return;
  if (command && key.toLowerCase() === 'z') return handled(() => model.history(shiftKey ? 'redo' : 'undo'));
  if (command && key.toLowerCase() === 'd') return handled(actions.duplicate);
  if (command) return;
  if (target.matches('[role=option]') && ['ArrowUp','ArrowDown'].includes(key)) {
    const direction = key === 'ArrowUp' ? -1 : 1;
    if (altKey) return handled(() => { if (target.dataset.action === 'op') moveSelected(direction); });
    const rows = [...byId('tree').querySelectorAll('[role=option]')];
    const row = rows[rows.indexOf(target)+direction];
    return handled(() => { if (row) actions[row.dataset.action](row.dataset.value,row); });
  }
  if (target.matches('[role=tab], [role=radio]') && ['ArrowRight','ArrowLeft','ArrowUp','ArrowDown'].includes(key)) {
    const group = target.parentElement;
    const elements = [...group.querySelectorAll(`[role=${target.getAttribute('role')}]`)];
    const direction = ['ArrowRight','ArrowDown'].includes(key) ? 1 : -1;
    const next = elements[(elements.indexOf(target)+direction+elements.length)%elements.length];
    return handled(() => {
      const {action,value} = next.dataset;
      actions[action]?.(value);
      group.id ? byId(group.id)?.querySelector(`[data-value="${CSS.escape(value)}"]`)?.focus() :
        document.querySelector(`[data-action="${action}"][data-value="${CSS.escape(value)}"]`)?.focus();
    });
  }
  if (key === 'Escape') return handled(() => {
    const open = document.querySelector('.popover[open]');
    if (open) { open.open = false; open.querySelector('summary').focus(); return; }
    if (s.drawing) { s.drawing = false; render(); }
    else if (s.geometryPick) actions['cancel-picked-targets']();
    else if (s.selectionActive || Object.values(s.selected).flat().length || s.pickPoint) actions['clear-selection']();
    else if (s.step === 'setup') actions['close-setup']();
  });
  if (key === 'Delete') return handled(actions['delete-op']);
  if (['1','2','3'].includes(key) && target === byId('view')) return handled(() => actions['selection-mode'](['Faces','Edges','Features'][Number(key)-1]));
  const keyboard = {
    j:() => jumpSetting('material'), a:() => actions['add-op'](), f:actions.fit,
    t:() => actions.camera('Top'), i:() => actions.camera('Iso'),
    '[':() => nextProblem(-1), ']':() => nextProblem(1),
  };
  if (keyboard[key.toLowerCase()]) return handled(keyboard[key.toLowerCase()]);
});

let dragDepth = 0;
window.addEventListener('dragenter',(event) => {
  if (!event.dataTransfer?.types.includes('Files')) return;
  event.preventDefault();
  dragDepth++;
  byId('app').classList.add('dragging');
});
window.addEventListener('dragover',(event) => { if (event.dataTransfer?.types.includes('Files')) event.preventDefault(); });
window.addEventListener('dragleave',() => { if (--dragDepth <= 0) { dragDepth = 0; byId('app').classList.remove('dragging'); } });
window.addEventListener('drop',(event) => {
  if (!event.dataTransfer.files.length) return;
  event.preventDefault();
  dragDepth = 0;
  byId('app').classList.remove('dragging');
  const files = [...event.dataTransfer.files];
  void (async () => {
    const job = files.find((file) => /\.json$/i.test(file.name));
    const step = files.find((file) => /\.(step|stp)$/i.test(file.name));
    if (job) {
      await openInput(job);
      if (restorePending && step) await openInput(step);
    } else await openInput(step || files[0]);
  })();
});
