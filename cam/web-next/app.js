import { api } from './api.js';
import { Workbench } from './workbench.js';
import { Viewport } from './viewport.js';
import { atTime, positionAt } from './simulation.js';
import { snapTab, tabOperation, tabPreview } from './tabs.js';
import { acceptanceScope, activeOp, allOps, blocksPosting, button, check, choices, featureTargets, field, finishAllowances, fmt, h, hasProblemMove, hint, nameFor, note, problemLocations, targetFilters, time, titleCase, toolAllowed, toolName } from './ui.js';
import { keepoutDialog, pocketOccupant, pocketSwap, pocketWarning, setupPanel, stockModelBounds, stockSize, toolChanger, toolEditor, toolLibraryDialog, toolTypeFields } from './setup.js';
import { bulkFeedsDialog, featuresPanel, fillAddDialog, matchesFilter, opPanel, operationGroups, setupForOp } from './operations.js';
import { canDownload, defaultPostOptions, dock, moveOp, nowAt, postPanel, readiness, readinessDestination, readinessDetails, simPanel, timelineStatus, topBar, tree, viewportControls } from './views.js';

const byId = (id) => document.getElementById(id);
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
let seekTarget;
let pendingJumpRevision;
viewport.onFrame = playbackFrame;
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
  const phases = model.resumeView ? [] : [['reading','Reading STEP'],['features','Recognising features'],['planning','Planning operations'],['feeds','Calculating feeds'],['verifying','Verifying']];
  patch(progress,`<h2 id="progress-title">${model.resumeView ? 'Reopening job…' : 'Import STEP'}</h2>${phases.map(([id,label]) => `<div class="progress-phase">
    <label for="phase-${id}">${label}</label><progress id="phase-${id}" value="${s.phase[id] ?? 0}" max="100"></progress>
    <span>${s.phase[id] ?? 0}%</span></div>`).join('')}
    ${s.offline ? note(s.offline,'bad') : ''}<div class="dialog-actions">${button('Cancel','cancel-import',{id:'cancel-import'})}</div>`);
  if (!progress.open) progress.showModal();
}

function render(reason) {
  if (!s.pending && submittedFields.size) {
    submittedFields.clear();
    priorMarkup.delete(byId('inspector'));
  }
  if (!s.job && modal?.kind === 'readiness') closeDialog();
  drawProgress();
  const app = byId('app');
  app.classList.toggle('empty',!s.job);
  app.dataset.step = s.job ? s.step : 'empty';
  byId('dock').hidden = !s.job || s.step !== 'sim';
  const [readinessClass, content] = readiness(s);
  byId('readiness').dataset.state = readinessClass;
  patch(byId('readiness'),content);
  if (reason === 'phase' && s.loading) return;
  patch(byId('workbench-header'),topBar(s));
  patch(byId('tree'),tree(s));
  const view = byId('view');
  view.setAttribute('aria-busy',String(Boolean(s.pending || s.planning)));
  byId('scene').hidden = !s.job || s.step === 'post';
  patch(byId('view-controls'),viewMarkup());
  const panel = !s.job ? '' : s.step === 'setup' ? setupPanel(s,model.stockPreview()) : s.step === 'paths' ? opPanel(s) : s.step === 'sim' ? simPanel(s) : postPanel(s,byId('post-preview')?.open);
  patch(byId('inspector'),panel + (s.step === 'post' && s.message ? workbenchMessage() : ''));
  patch(byId('dock'),dock(s));
  updatePlayButton();
  if (modal?.kind === 'readiness') patch(byId('dialog-details'), currentReadinessDetails());
  if (modal?.kind === 'tool-library' && s.job) patch(byId('dialog-details'),toolLibraryDialog(s.tools,toolChanger(s)));
  if (modal?.kind === 'recent-jobs') patch(byId('dialog-details'),recentJobsDialog());
  if (modal?.kind === 'targets' && modal.draft) updateTargetDialog();
  if (modal?.kind === 'summary') byId('job-summary').textContent = s.summary || 'Loading job summary…';
  if (modal?.kind === 'log') byId('job-log').textContent = s.log.join('\n');
  updatePlaybackText();
  reflectScene(reason);
  model.maybePost();
}

function workbenchMessage() {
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
  if (reason === 'new-job') { viewport.reset(); drafts.clear(); pendingJumpRevision = undefined; }
  if (reason === 'new-job' || reason === 'paths') {
    seekTarget = undefined;
    lastPlaybackFrame = undefined;
  }
  if (reason === 'paths') {
    viewport.toolpaths(s.paths);
    if (pendingJumpRevision != null) {
      const finding = pendingJumpRevision === s.job.rev && s.verified && problemById(s.problem);
      pendingJumpRevision = undefined;
      if (finding) {
        frameFinding(finding);
        seekFinding(finding);
      }
    }
  }
  if (!s.job || s.step === 'post') return;
  if (viewport.cameraMode !== s.camera) viewport.cameraView(s.camera);
  if (currentSelection !== s.selected) {
    viewport.highlight(geometryHighlights(s.selected));
    currentSelection = s.selected;
  }
  const sim = s.step === 'sim';
  const tabs = s.step === 'paths' && tabOperation(s,activeOp(s))?.params;
  const placingTabs = tabs?.holdingTabs?.value && tabs?.tabPlacement?.value === 'pick';
  const picking = !sim && !s.drawing && s.layers.Part && (s.geometryPick || s.selectionActive || placingTabs);
  viewport.setPicking(picking ? (placingTabs && !s.geometryPick && !s.selectionActive ? 'Faces' : s.selectionMode) : null,hoverGeometry);
  renderTabs();
  if (sim && !s.playing && !seekTarget && (viewport.displayedHead !== s.playhead ||
    (viewport.playback && viewport.playback.colour !== s.colour) ||
    viewport.layers.Trail.visible !== s.simulation.trail)) seekTarget = s.playhead;
  const finding = sim && s.verified && problemById(s.problem);
  viewport.showFinding(finding && findingLocation(finding)?.center,Boolean(finding && blocksPosting(finding)));
  viewport.visibility(s.layers,s.selectedOnly ? s.op : null,{
    sim,simulation:s.simulation,colour:s.colour,drawing:s.drawing,verifiedRevision:s.verified ? s.job.rev : undefined,
  });
  showDeviationLegend();
}

model.addEventListener('change', (event) => render(event.detail));
model.addEventListener('mesh',async ({detail:{layer,bytes,guard,applied,settled}}) => {
  try {
    const data = await bytes;
    if (!guard()) return;
    const options = layer === 'Part' ? [0x8d9aad,1] : layer === 'Stock' ? [0xffb020,.19] : [undefined,undefined];
    if (!await viewport.mesh(layer,data,...options,guard)) return;
    applied?.();
    if (layer === 'Deviation') viewport.deviationRevision = s.job.rev;
    if (layer === 'Part') {
      if (!viewport.fitted) viewport.fit();
      const finding = s.step === 'sim' && s.verified && problemById(s.problem);
      if (finding) frameFinding(finding);
      viewport.origin(s.job.setups[0]?.wcs || s.job.settings.wcs || 'G54');
      viewport.highlight(geometryHighlights(s.selected));
      s.meshError = null;
    }
    if (layer === 'Stock' && !viewport.playback && s.step === 'sim') seekTarget ||= s.playhead;
    patch(byId('view-controls'),viewMarkup());
    reflectScene();
  } catch (error) {
    if (!guard()) return;
    model.log(`Could not load ${layer.toLowerCase()} geometry: ${error.message}`);
    if (layer === 'Part') {
      s.meshError = 'Part geometry unavailable. The geometry checklist and job settings remain available.';
      render();
    }
  } finally {
    settled?.();
  }
});
render();
void model.libraries();
void model.resumeSession();
window.addEventListener('pagehide',() => model.rememberSession());

function openDialog(title, details, { submit, submitText = 'OK', cancel = 'Cancel', kind } = {}) {
  closeDialog();
  const trigger = document.activeElement;
  modal = { submit, trigger, kind };
  dialog.innerHTML = `<h2 id="dialog-title">${h(title)}</h2><form id="dialog-form">
    <div id="dialog-details">${details}</div><div class="dialog-actions">
    ${button(cancel,'cancel-dialog')}
    ${submit ? `<button type="submit" class="btn primary">${h(submitText)}</button>` : ''}</div></form>`;
  dialog.classList.toggle('drawer',kind === 'readiness');
  if (kind === 'readiness') dialog.show();
  else dialog.showModal();
}

function closeDialog() {
  const {trigger,kind} = modal || {};
  modal = undefined;
  if (dialog.open) dialog.close();
  if (trigger?.isConnected) trigger.focus({preventScroll:true});
  else if (kind === 'readiness') byId('readiness')?.querySelector('[data-action="readiness-details"]')?.focus({preventScroll:true});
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
    if (s.geometryPick) stopTargetPicking();
    s.selectionFilterByStep[s.step] = s.selectedOnly;
    s.selectedOnly = s.selectionFilterByStep[step] ?? false;
    s.layersByStep[s.step] = s.layers;
    s.layers = s.layersByStep[step] || {...s.layersByStep.paths};
  }
  s.step = step;
  if (step !== 'sim') {
    s.playing = false;
    pendingJumpRevision = undefined;
    seekTarget = undefined;
    lastPlaybackFrame = undefined;
  }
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
  if (!allOps(s.job).some((op) => op.id === id)) return;
  if (id !== s.op && s.geometryPick) stopTargetPicking();
  s.op = id;
  setStep('paths');
  const row = byId(`tree-${id}`);
  row?.scrollIntoView({block:'nearest'});
  if (focus) row?.focus({preventScroll:true});
}

function next() {
  if (s.step === 'post') return downloadProgram();
  if (s.step === 'sim') return openPost();
  setStep(s.step === 'setup' ? 'paths' : 'sim');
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
  if (['prefs.pocketRoughing','underPart'].includes(path) && value === '') value = null;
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
  model.enqueue(`Change ${label}`,(id,job) => {
    if (field === 'finishAllowance' && surface) {
      patch.prefs.finishAllowance = {...finishAllowances(job.settings.prefs?.finishAllowance),[surface]:value};
    }
    return api.settings(id,patch);
  },{
    after:(result) => {
      if (path === 'material') {
        const entry = s.materials.find((material) => material.id === value);
        s.materialChange = { ...result?.changed, before:nameFor(s.materials,before), coolant:titleCase(entry?.recommendedCoolant) };
      }
      if (path === 'post') {
        s.postOptions.options = {...defaultPostOptions};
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
  openDialog('Tool library',toolLibraryDialog(s.tools,toolChanger(s)),{cancel:'Close',kind:'tool-library'});
}

function openToolEditor(mode, source, initial, error, id = mode === 'edit' ? source : `tool-${crypto.randomUUID()}`) {
  const tool = s.tools.find((tool) => tool.id === source);
  const values = initial || (tool ? {...tool,number:mode === 'duplicate' ? undefined : tool.number,name:mode === 'duplicate' ? `${tool.name} copy` : tool.name}
    : {type:'end_mill',flutes:3});
  const occupant = pocketOccupant(values.number,id,s.tools);
  openDialog(`${titleCase(mode)} tool`,(error ? note(error,'bad') : '') + toolEditor(values,toolChanger(s),occupant,mode === 'edit'),{
    kind:'tool-editor',submitText:'Save tool',submit:(data) => {
      const fields = Object.fromEntries([...data].map(([key,value]) =>
        [key,['name','type','swapWith'].includes(key) ? value : value === '' ? null : Number(value)]));
      if (mode === 'duplicate') fields.copyFrom = source;
      const changes = mode === 'edit' ? Object.fromEntries(
        Object.entries(fields).filter(([key,value]) => value !== (tool?.[key] ?? null)),
      ) : fields;
      if (!Object.keys(changes).length) return openToolLibrary();
      model.enqueue(`${titleCase(mode)} tool · ${fields.name}`,(jobId) => api.saveTool(jobId,id,changes),{
        after:() => { if (!modal) openToolLibrary(); },
        failed:(error) => { if (!modal) openToolEditor(mode,source,fields,error.message,id); },
      });
    },
  });
  modal.toolId = mode === 'edit' ? id : undefined;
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

function partBounds() {
  if (s.job.file.bounds?.min && s.job.file.bounds?.max) {
    return [s.job.file.bounds.min,s.job.file.bounds.max];
  }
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

function targetSession(edit, add) {
  const op = activeOp(s);
  const draft = structuredClone(edit && op ? op.targets || {} : s.selected);
  if (draft.filter) {
    const selectedFilters = targetFilters(draft.filter);
    const categories = new Set(selectedFilters.map((filter) => filter === 'allTopFaces' ? 'faces' : 'edges'));
    for (const category of categories) {
      const resolved = edit && op?.resolvedTargets;
      const ids = resolved ? resolved[category] || [] : s.features
        .filter((feature) => featureTargets(feature) === category && selectedFilters.some((filter) => matchesFilter(feature,filter)))
        .map(({id}) => id);
      draft[category] = [...new Set([...(draft[category] || []),...ids])];
    }
    delete draft.filter;
  }
  const initial = Object.fromEntries(Object.entries(draft).map(([key, ids]) => [key,new Set(ids)]));
  const kind = add?.kind ?? (edit ? op?.kind : null);
  if (add && kind === 'chamfer') {
    delete draft.faces;
    delete draft.features;
  }
  const filter = kind === 'chamfer' || kind === 'contour' ? 'edges'
    : ['spot','drill','peck','tap','threadMill','bore','counterbore'].includes(kind) ? 'holes'
    : add ? 'faces' : '';
  return {draft,initial,filter,query:'',add,op:edit ? op : null};
}

function openTargets(edit, add) {
  showTargetDialog(targetSession(edit,add));
}

function showTargetDialog(session) {
  const {add,op} = session;
  openDialog(add ? `Pick targets for ${add.label}` : op ? 'What it machines' : 'Choose geometry',targetTemplate(session),{
    kind:'targets',submitText:add ? 'Add operation' : op ? 'Use checked geometry' : 'Select checked geometry',
    submit:() => finishTargets(session),
  });
  // Use the dialog's state for checklist edits and the same draft in the view.
  Object.assign(modal,session);
  updateTargetDialog();
}

function finishTargets({draft,initial,add,op}) {
  if (s.geometryPick) stopTargetPicking();
  const targets = Object.fromEntries(Object.entries(draft).filter(([,ids]) => ids.length));
  if (add) {
    addOp(add.kind,add.setup,targets);
    render();
    return;
  }
  const changed = ['faces','edges','features'].some((key) => {
    const chosen = targets[key] || [];
    return chosen.length !== (initial[key]?.size || 0) || chosen.some((id) => !initial[key]?.has(id));
  });
  s.selected = targets;
  s.pickPoint = null;
  if (op && changed) editOp(op.id,{targets},`Change geometry for op ${op.n}`);
  else render();
}

function startTargetPicking({draft,initial,filter,query,op,add}) {
  closeDialog();
  const mode = filter === 'edges' || draft.edges?.length ? 'Edges'
    : filter === 'holes' || draft.features?.length ? 'Features' : 'Faces';
  s.geometryPick = {draft,initial,filter,query,op,add,previous:s.selected,previousMode:s.selectionMode,previousPoint:s.pickPoint};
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

function setSelection(mode,value,extend) {
  const targets = extend ? structuredClone(s.selected) : {};
  const ids = new Set(targets[mode] || []);
  if (value != null) {
    if (extend && ids.has(value)) ids.delete(value);
    else ids.add(value);
  }
  targets[mode] = [...ids];
  s.selected = targets;
}

function pick(hit, extend) {
  const op = tabOperation(s,activeOp(s));
  if (s.step === 'sim' || s.step === 'post') return;
  if (!s.geometryPick && !s.selectionActive && op?.params?.holdingTabs?.value && op.params?.tabPlacement?.value === 'pick') {
    tabPosition((positions) => positions.push(setupPoint(op,hit.xyz).slice(0,2)));
    return;
  }
  const key = s.selectionMode.toLowerCase();
  const id = geometryHit(hit,key);
  const toggling = s.geometryPick || s.selectionActive;
  if (toggling && !id) return;
  setSelection(key,id,extend || toggling);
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

function hoverGeometry(hit) {
  const key = s.selectionMode.toLowerCase();
  const id = geometryHit(hit,key);
  if (id) return {id,selection:geometryHighlights({[key]:[id]})};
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
  const setup = setupId || setupForOp(s.job,s.op)?.id || s.job.setups[0]?.id;
  const targets = selectedTargets(kind,selection);
  const label = Object.values(operationGroups).flat().find(([id]) => id === kind)?.[1] || titleCase(kind);
  if (!Object.keys(targets).length) {
    openTargets(false,{kind,setup,label});
    return;
  }
  enqueueAddOperation(label,{kind,setup,targets});
}

function enqueueAddOperation(label, patch) {
  closeDialog();
  model.enqueue(`Add ${label}`,(id) => api.addOp(id,patch),{
    after:(result,job) => {
      if (!result?.op) return;
      s.op = result.op.id;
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
  model.enqueue(`Move op ${op.n}`,(id,job) => {
    const setup = setupForOp(job,op.id);
    const order = setup.ops.map(({id}) => id);
    const from = order.indexOf(op.id);
    const to = Math.max(0,Math.min(order.length-1,from+delta));
    if (from < 0 || from === to) return Promise.resolve({rev:job.rev, job});
    [order[to],order[from]] = [order[from],order[to]];
    return api.reorder(id,{setup:setup.id,order});
  });
}

const treeNode = byId('tree');
let draggedOp;
let dropRow;

function clearOpDrag() {
  dropRow?.classList.remove('drag-before','drag-after');
  dropRow = null;
}

treeNode.addEventListener('dragstart',(event) => {
  const row = event.target.closest('[data-action="op"][draggable=true]');
  if (!row || s.pending) {
    event.preventDefault();
    return;
  }
  const {value:id} = row.dataset;
  draggedOp = {id,setup:setupForOp(s.job,id)?.id};
  event.dataTransfer.setData('application/x-chipwise-op',id);
  event.dataTransfer.effectAllowed = 'move';
});

function opDropTarget(event) {
  const row = event.target.closest('[data-action="op"]');
  const target = row?.dataset.value;
  if (!draggedOp || s.pending || !target || target === draggedOp.id ||
      setupForOp(s.job,target)?.id !== draggedOp.setup) return null;
  const bounds = row.getBoundingClientRect();
  return {row,target,after:event.clientY >= bounds.top + bounds.height/2};
}

treeNode.addEventListener('dragover',(event) => {
  clearOpDrag();
  const drop = opDropTarget(event);
  if (!drop) return;
  event.preventDefault();
  event.dataTransfer.dropEffect = 'move';
  dropRow = drop.row;
  dropRow.classList.add(drop.after ? 'drag-after' : 'drag-before');
});
treeNode.addEventListener('dragleave',(event) => {
  if (!treeNode.contains(event.relatedTarget)) clearOpDrag();
});
treeNode.addEventListener('dragend',() => { clearOpDrag(); draggedOp = null; });
treeNode.addEventListener('drop',(event) => {
  const drop = opDropTarget(event);
  clearOpDrag();
  if (!drop) return;
  event.preventDefault();
  const {id:source,setup:setupId} = draggedOp;
  draggedOp = null;
  model.enqueue('Reorder operations',(id,job) => {
    const setup = job.setups.find((entry) => entry.id === setupId);
    const previous = setup?.ops.map(({id}) => id);
    if (!previous?.includes(source) || !previous.includes(drop.target)) return {rev:job.rev,job};
    const order = previous.filter((id) => id !== source);
    order.splice(order.indexOf(drop.target) + Number(drop.after),0,source);
    return order.every((id,index) => id === previous[index]) ? {rev:job.rev,job} : api.reorder(id,{setup:setupId,order});
  });
});

function setupPoint(op, point, reverse = false, direction = false) {
  const display = s.job.setups[0]?.frame;
  const setup = setupForOp(s.job,op.id)?.frame;
  const [from,to] = reverse ? [setup,display] : [display,setup];
  if (!from || !to || from === to) return point;
  const model = point.map((_,i) =>
    (direction ? 0 : from.originModel[i]-to.originModel[i]) + point.reduce((sum,p,j) => sum+from.rotation[j][i]*p,0));
  return to.rotation.map((row) => row.reduce((sum,p,j) => sum+p*model[j],0));
}

function renderTabs() {
  const op = s.step === 'paths' ? tabOperation(s,activeOp(s)) : null;
  const typed = (op?.params?.tabPositions?.value || []).map((xy,i) => xy.map((value,j) => {
    const entered = drafts.get(`tab:${op.id}:${i}:${j}`);
    return entered && Number.isFinite(Number(entered)) ? Number(entered) : value;
  }));
  const editing = op && [...drafts.keys()].some((key) => key.startsWith(`tab:${op.id}:`));
  const points = tabPreview(op,editing ? typed : undefined);
  viewport.tabMarkers(points.map(([x,y]) => setupPoint(op,[x,y,(op.tabContour.z ?? 0)+.1],true)));
}

function addTabAtViewCenter() {
  const op = tabOperation(s,activeOp(s));
  if (!op?.tabContour) return;
  const center = setupPoint(op,viewport.center.toArray());
  const eye = setupPoint(op,viewport.direction.toArray(),false,true);
  const t = Math.abs(eye[2]) > .001 ? ((op.tabContour.z ?? 0)-center[2])/eye[2] : 0;
  const xy = center.slice(0,2).map((value,i) => value+t*eye[i]);
  tabPosition((positions) => positions.push(xy));
}

function editTabParams(id, params, reset, label) {
  const pending = s.tabEdits.get(id) ?? new Map();
  s.tabEdits.set(id,pending);
  const changes = Object.entries(params).map(([key,value]) => [key,{value}]);
  for (const [key, change] of changes) pending.set(key,change);
  model.enqueue(label,(jobId) => api.editOp(jobId,id,{params,reset}),{settled:() => {
    for (const [key,change] of changes) if (pending.get(key) === change) pending.delete(key);
    if (!pending.size) s.tabEdits.delete(id);
  }});
}

function tabPosition(update,id = s.op) {
  const op = tabOperation(s,allOps(s.job).find((entry) => entry.id === id));
  if (!op?.tabContour) return;
  const positions = structuredClone(op.params?.tabPositions?.value || []);
  update(positions);
  const tabPositions = positions.map((point) => snapTab(op.tabContour,point)).filter(Boolean);
  editTabParams(id,{tabPositions},['tabCount'],'Edit holding tabs');
}

function programLine() {
  const move = s.timeline.moves[s.cursor];
  if (!move) return '';
  const section = s.postResult?.sections?.find(({op}) => op === move.op);
  const file = s.postFiles.find(({name},index) => section?.file === name || section?.file === index) || s.postFiles[0];
  return file?.textLines[move.line-1] || '';
}

function updatePlaybackText(moveChanged = true) {
  s.programLine = programLine();
  const move = s.timeline.moves[s.cursor];
  const shownHead = seekTarget || s.playhead;
  const shownMove = s.timeline.moves[shownHead.index];
  const op = shownHead.index === s.cursor ? moveOp(s) : allOps(s.job).find(({id}) => id === shownMove?.op);
  if (byId('move-status')) byId('move-status').textContent = timelineStatus(s);
  patch(byId('now-at'),nowAt(s));
  if (byId('timeline-position')) byId('timeline-position').textContent = shownMove ?
    `${op ? `Op ${op.n} · ` : ''}${time(shownHead.time)} / ${time(s.timeline.total)}` : 'No moves';
  if (byId('program-position')) byId('program-position').value = shownHead.time;
  if (byId('move-number') && document.activeElement !== byId('move-number')) byId('move-number').value = shownHead.index+1;
  if (byId('stock-seek-state')) byId('stock-seek-state').hidden = !seekTarget || !s.simulation.stock;
  if (moveChanged) {
    document.querySelectorAll('.jump-operations button').forEach((node) => node.setAttribute('aria-current',String(node.dataset.value === move?.op)));
    document.querySelectorAll('.code [data-line]').forEach((node) => node.classList.toggle('hi',Number(node.dataset.line) === move?.line));
  }
}

function showDeviationLegend() {
  const legend = byId('deviation-legend');
  if (legend) legend.hidden = !viewport.layers.Deviation.visible;
}

function showHead(head) {
  const move = s.timeline.moves[head.index];
  if (!move) return;
  const changed = s.cursor !== head.index;
  s.playhead = head;
  s.cursor = head.index;
  s.toolPosition = positionAt(move,head.fraction);
  if (s.step === 'sim') {
    viewport.move(s.timeline,head,s.toolPosition);
    showDeviationLegend();
  }
  updatePlaybackText(changed);
}

function seek(head) {
  s.playing = false;
  lastPlaybackFrame = undefined;
  if (s.step === 'sim') {
    seekTarget = head;
    updatePlaybackText(false);
    viewport.render();
  } else showHead(head);
  updatePlayButton();
}

function cursor(index, fraction = 1) {
  if (!s.timeline.moves.length) return;
  index = Math.max(0,Math.min(s.timeline.moves.length-1,index));
  const move = s.timeline.moves[index];
  seek({index,fraction,time:fraction === 1 ? move.end : move.start + move.duration*fraction});
}

function playbackFrame(now) {
  if (s.step !== 'sim' || !s.timeline.moves.length) return false;
  if (seekTarget) {
    const head = viewport.advanceStock(s.timeline,seekTarget,true);
    if (head !== seekTarget) return true;
    seekTarget = undefined;
    lastPlaybackFrame = undefined;
    showHead(head);
  }
  if (!s.playing) {
    lastPlaybackFrame = undefined;
    return false;
  }

  const elapsed = lastPlaybackFrame == null ? 0 : now-lastPlaybackFrame;
  lastPlaybackFrame = now;
  // If a dense frame exhausts the stock budget, resume from the last swept point.
  const target = elapsed ? atTime(s.timeline,s.playhead.time + elapsed*s.speed/1000) : s.playhead;
  const head = viewport.advanceStock(s.timeline,target);
  showHead(head);
  if (head.index === s.timeline.moves.length-1 && head.fraction === 1) {
    s.playing = false;
    lastPlaybackFrame = undefined;
    updatePlayButton();
  }
  return s.playing;
}

document.addEventListener('visibilitychange', () => { lastPlaybackFrame = undefined; });

function updatePlayButton() {
  const button = byId('play');
  if (!button) return;
  button.setAttribute('aria-label',s.playing ? 'Pause' : 'Play');
  button.textContent = s.playing ? '❚❚ Pause' : '▶ Play';
}

function togglePlayback() {
  if (!s.timeline.moves.length) return;
  if (s.step !== 'sim') setStep('sim');
  s.playing = !s.playing;
  lastPlaybackFrame = undefined;
  if (s.playing && s.playhead.index === s.timeline.moves.length-1 && s.playhead.fraction === 1 &&
    (!seekTarget || seekTarget === s.playhead)) {
    seekTarget = atTime(s.timeline,0);
  }
  updatePlayButton();
  viewport.render();
}

function lane(id) {
  const first = s.timeline.moves.findIndex(({op}) => op === id);
  if (first >= 0) cursor(first);
}

function problemById(id) {
  if (id != null) return problemLocations(s.verification).find((problem) => String(problem.id) === String(id));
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

function jumpProblem(id) {
  const problem = problemById(id);
  if (!problem) return;
  s.problem = problem.id;
  s.playing = false;
  if (problem.op || problem.nearestOp?.id) s.op = problem.op || problem.nearestOp.id;
  setStep('sim');
  frameFinding(problem);
  // Verification and toolpaths can arrive in either order when a job reopens.
  pendingJumpRevision = s.verified && !s.timeline.moves.length ? s.job.rev : undefined;
  if (pendingJumpRevision == null) seekFinding(problem);
  byId('inspector').querySelector('.problems .sel')?.scrollIntoView({block:'nearest'});
}

function seekFinding(problem) {
  if (hasProblemMove(s,problem)) {
    const index = s.timeline.displayToMotion[problem.moveIndex];
    const move = s.timeline.moves[index];
    cursor(index,(problem.moveIndex-move.displayStart+1)/(move.segments ?? 1));
  } else if (s.verified && problem.moveIndex == null && problem.attemptedMoveIndex == null) {
    if (problem.kind === 'left' || (!problem.op && problem.kind === 'gouge')) cursor(s.timeline.moves.length-1);
    else if (problem.op) lane(problem.op);
  }
}

function nextProblem(delta) {
  const problems = problemLocations(s.verification).filter((problem) => !problem.accepted).sort((a,b) => a.moveIndex - b.moveIndex);
  if (!problems.length) return;
  const index = problems.findIndex(({id}) => id === s.problem);
  const next = index < 0 ? (delta > 0 ? 0 : problems.length-1) : (index+delta+problems.length)%problems.length;
  jumpProblem(problems[next].id);
}

function nextMove(delta,byOp = false) {
  const { index, fraction } = seekTarget || s.playhead;
  if (!byOp) {
    if (delta > 0) cursor(index + Number(fraction === 1));
    else if (index > 0) cursor(index-1);
    else cursor(0,0);
    return;
  }
  const starts = s.timeline.moves.flatMap((move,i,items) => i === 0 || items[i-1].op !== move.op ? [i] : []);
  const op = delta > 0 ? starts.find((i) => i > index) : starts.findLast((i) => i < index);
  cursor(op ?? (delta > 0 ? s.timeline.moves.length-1 : 0));
}

function focusIssue(issue) {
  const targets = issue?.targets || [];
  if (targets.length > 1) {
    openDialog(issue.target.regionDescription || issue.text,`${issue.detail ? hint(issue.detail) : ''}<ul class="readiness-occurrences">${targets.map((target,index) => {
      const op = allOps(s.job).find(({id}) => id === target.op);
      const location = target.xyz?.map((value,axis) => `${'XYZ'[axis]} ${value}`).join(', ');
      const label = [op && `Op ${op.n} ${op.name}`,target.nearestFeature?.name ?? target.feature ?? target.field,location].filter(Boolean).join(' · ');
      const destination = readinessDestination(target);
      return `<li>${h(label || (target.problem == null ? '' : `Finding #${target.problem}`))} ${h(target.text || '')}
        ${destination ? button(`Show in ${destination}`,'dialog-readiness-target',{value:index}) : ''}
        ${target.fix?.patch?.kind ? button('Add op','dialog-readiness-fix',{value:index,disabled:s.pending || !s.verified}) : ''}</li>`;
    }).join('')}</ul>`,{cancel:'Close'});
    modal.noteTargets = targets;
    return;
  }
  focusIssueTarget(targets[0] || issue?.target || {});
}

function readinessIssue(value) {
  const [kind,index] = value.split(':');
  const readiness = s.job.readiness;
  return (kind === 'blocker' ? readiness?.blockers : readiness?.notes)?.[index];
}

function openReadinessAdd(target) {
  const patch = target?.fix?.patch;
  if (!patch?.kind || !s.verified || s.pending) return;
  const setup = patch.setup || target.setup || setupForOp(s.job,target.op)?.id || s.job.setups[0]?.id;
  const label = s.operationKinds.find(({id}) => id === patch.kind)?.name || titleCase(patch.kind);
  const allowed = s.job.settings.tools?.restrict ? s.job.settings.tools.allowed : null;
  const tools = s.tools.filter((tool) => toolAllowed(tool,allowed) || tool.id === patch.toolId);
  const region = target.xyz?.map((value,axis) => `${'XYZ'[axis]} ${value}`).join(', ');
  const feature = target.feature
    ? s.features.find(({id}) => id === target.feature)?.name ?? target.nearestFeature?.name
    : target.nearestFeature?.name && `Near ${target.nearestFeature.name}`;
  const targets = Object.entries(patch.targets || {}).filter(([,items]) => Array.isArray(items) && items.length)
    .map(([kind,items]) => `${items.length} ${kind === 'filter' ? 'target filters' : items.length === 1 ? kind.slice(0,-1) : kind}`).join(' · ');
  const scope = [nameFor(s.job.setups,setup), feature, region && `${region} mm`, targets].filter(Boolean).join(' · ');
  const revision = s.job.rev;
  openDialog('Add operation',`<p class="menu-caption">${h(label)}</p>${hint(scope)}
    ${field('readiness-tool','Suggested tool',patch.toolId ?? '',{options:[['','Automatic · choose a compatible cutter'],...tools.map((tool) => [tool.id,toolName(tool)])]})}`,{
    submitText:'Add operation',submit:(values) => {
      if (s.job?.rev !== revision || s.pending || !s.verified) {
        s.message = 'The job changed. Review the current finding before adding an operation.';
        render();
        return;
      }
      enqueueAddOperation(label,{...patch,setup,toolId:values.get('readiness-tool') || null});
    },
  });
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
    if (target.field) {
      const field = byId(`param-${target.field.split('.').at(-1)}`);
      const disclosure = field?.closest('details');
      if (disclosure) disclosure.open = true;
      field?.focus();
    }
    return;
  }
  if (target.field) {
    const group = target.field.split('.')[0];
    jumpSetting(({post:'machine',wcs:'origin',origin:'origin',prefs:'prefs'})[group] || group, target.field.split('.').at(-1));
  } else {
    setStep('sim');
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
  const point = s.pickPoint || entry?.center || [0,0,entry?.z ?? 0];
  openDialog('Set custom origin',['X','Y','Z'].map((axis,i) =>
    field(`origin-point-${i}`,`Origin ${axis}`,point[i],{type:'number',unit:'mm',extra:'required'})).join(''),{
    submitText:'Set origin',submit:(data) => settings('origin',{custom:[0,1,2].map((i) => Number(data.get(`origin-point-${i}`)))}),
  });
}

function containmentDialog() {
  const op = activeOp(s);
  const [min,max] = partBounds();
  const keys = [['minX','Minimum X',min[0]],['maxX','Maximum X',max[0]],['minY','Minimum Y',min[1]],['maxY','Maximum Y',max[1]]];
  const values = op.params?.containment?.value || {};
  openDialog('Limit operation to a region',keys.map(([key,label,fallback]) =>
    field(key,label,values[key] ?? fallback,{type:'number',unit:'mm',extra:'required'})).join(''),{
    submitText:'Set region',submit:(data) => {
      const containment = Object.fromEntries(keys.map(([key]) => [key,+data.get(key)]));
      editOp(op.id,{params:{containment}},'Set operation containment');
    },
  });
}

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

function recentJobsDialog() {
  if (!s.recentJobs.length) return hint('No recent jobs in this workspace.');
  return `<div class="dialog-menu">${s.recentJobs.map(({jobId,file}) => {
    const sharedName = s.recentJobs.some((other) => other.jobId !== jobId && other.file.name === file.name);
    return button(sharedName ? `${file.name} · ${file.sha256.slice(0,8)}` : file.name,'open-recent',{
      value:jobId,disabled:jobId === model.jobId,extra:jobId === model.jobId ? 'aria-current="true"' : '',
    });
  }).join('')}</div>`;
}

const actions = {
  'confirm-workholding':() => {
    const mode = s.workholdingChoice ?? 'vise';
    const grip = byId('import-grip');
    if (grip && !grip.reportValidity()) return;
    const gripDepth = grip ? s.workholdingGrip : undefined;
    model.enqueue('Choose workholding',(id) => api.workholding(id,{mode,gripDepth}));
  },
  open:() => byId('open-file').click(),
  'recent-jobs':() => {
    openDialog('Recent jobs',recentJobsDialog(),{cancel:'Close',kind:'recent-jobs'});
    void model.refreshRecent();
  },
  'open-recent':(jobId) => {
    closeDialog();
    restorePending = null;
    void model.reopen({jobId,selectedFromRecent:true});
  },
  sample:openInput,
  'cancel-import':() => model.cancel(),
  'cancel-dialog':() => { if (modal?.kind === 'restore') restorePending = null; closeDialog(); },
  save:saveJob, next, 'confirm-post':confirmPost, 'go-post':() => { closeDialog(); openPost(); },
  'readiness-details':() => {
    if (modal?.kind === 'readiness') closeDialog();
    else openDialog('Readiness details',currentReadinessDetails(),{kind:'readiness',cancel:'Close'});
  },
  'show-readiness-target':(value) => {
    closeDialog();
    focusIssue(readinessIssue(value));
  },
  'readiness-add-op':(value) => openReadinessAdd(readinessIssue(value)?.target),
  'job-summary':() => openDialog('Job summary (text)',`<pre class="summary" id="job-summary" aria-label="Job summary as text">${h(s.summary || 'Loading job summary…')}</pre>`,{kind:'summary',cancel:'Close'}),
  'job-log':() => openDialog('Log',`<pre class="summary" id="job-log">${h(s.log.join('\n'))}</pre>`,{kind:'log',cancel:'Close'}),
  'op-actions':() => {
    const op = activeOp(s);
    if (!op) return;
    const setup = setupForOp(s.job,op.id);
    const index = setup.ops.findIndex((item) => item.id === op.id);
    openDialog('Operation actions',`<p class="menu-caption">${h(op.name)}</p><div class="dialog-menu">
      ${button('Move up','move-op',{value:-1,disabled:index === 0})}
      ${button('Move down','move-op',{value:1,disabled:index === setup.ops.length-1})}
      ${button('Duplicate','duplicate')}${button(op.enabled === false ? 'Enable' : 'Disable','toggle-op')}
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
    openReadinessAdd(modal?.noteTargets?.[index]);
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
  'add-op':(setupId) => openDialog('Add operation',fillAddDialog(s,setupId || setupForOp(s.job,s.op)?.id || s.job.setups[0]?.id),{kind:'add'}),
  'new-op':(kind) => addOp(kind,dialog.open ? byId('operation-setup')?.value : null),
  'deburr-preset':(filter) => addOp('chamfer',byId('operation-setup').value,{filter:filter.split(',')}),
  'deburr-pick':() => openTargets(false,{kind:'chamfer',setup:byId('operation-setup').value,label:'Chamfer / deburr'}),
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
  'edit-targets':() => s.geometryPick ? showPickChecklist() : openTargets(true),
  'choose-targets':() => s.geometryPick ? showPickChecklist() : openTargets(false),
  'pick-in-view':() => startTargetPicking(targetSession(true)),
  'targets-in-view':() => startTargetPicking(modal),
  'apply-picked-targets':() => finishTargets(s.geometryPick),
  'cancel-picked-targets':() => { stopTargetPicking(); render(); },
  'all-targets':() => {
    for (const el of dialog.querySelectorAll('[data-bind^="target-row:"]')) {
      const id = el.dataset.bind.slice('target-row:'.length);
      const feature = s.features.find((entry) => entry.id === id);
      if (!feature) continue;
      const type = featureTargets(feature);
      modal.draft[type] = [...new Set([...(modal.draft[type] || []),id])];
    }
    updateTargetDialog();
  },
  'clear-targets':() => {
    for (const key of Object.keys(modal.draft)) delete modal.draft[key];
    updateTargetDialog();
  },
  containment:containmentDialog,
  'clear-containment':() => editOp(s.op,{reset:['containment']},'Clear containment'),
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
  'tab-add':addTabAtViewCenter,
  'tab-delete':(index) => tabPosition((positions) => positions.splice(Number(index),1)),
  'selection-mode':(mode) => { s.selectionMode = mode; if (!s.geometryPick) s.selectionActive = true; render(); },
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
    if (!features.length) return openTargets(false);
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
  camera:(name) => { s.camera = name; if (name !== 'Top') s.drawing = false; render(); },
  fit:() => { viewport.fit(); viewport.origin(s.job?.setups[0]?.wcs || s.job?.settings.wcs || 'G54'); },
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
  'renumber-tool':(id) => {
    openToolEditor('edit',id);
    byId('number')?.focus();
  },
  'duplicate-tool':(id) => openToolEditor('duplicate',id),
  colour:(value) => {
    s.colour = value;
    if (!s.playing && viewport.atEnd) seek(seekTarget || s.playhead);
    render();
  },
  'finish-stock-detail':() => {
    s.simulation.finishDetail = !s.simulation.finishDetail;
    s.simulation.stock = true;
    viewport.resetStock();
    seek(seekTarget || s.playhead);
    render();
  },
  verify:() => model.verify(),
  'verified-stock':() => {
    if (s.simulation.finishDetail) viewport.resetStock();
    s.simulation.finishDetail = false;
    s.simulation.stock = true;
    s.colour = 'Deviation';
    cursor(s.timeline.moves.length-1);
    render();
  },
  play:togglePlayback, lane, move:(value) => nextMove(Number(value)), problem:jumpProblem,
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
    if (!problem || problem.accepted || !s.verified || s.pending) return;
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
  if (modal?.kind === 'actions' || (modal?.kind === 'readiness' && action === 'fix')) closeDialog();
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
  if (type === 'tool-number') {
    const warning = byId('pocket-warning');
    warning.textContent = pocketWarning(el.value,toolChanger(s));
    warning.hidden = !warning.textContent;
    const swap = byId('pocket-swap');
    const selected = swap.querySelector('input:checked')?.value;
    patch(swap,pocketSwap(pocketOccupant(el.value,modal?.toolId,s.tools),Boolean(modal?.toolId),selected));
    return;
  }
  if (typing && !['ui','target-search','scrub','workholding-grip','tab'].includes(type)) return;
  if (el.type === 'radio' && !el.checked) return;
  if (el.type === 'number' && (el.value === '' || el.validity.badInput)) return;
  const value = el.type === 'checkbox' ? el.checked : el.type === 'number' || el.type === 'range' ? Number(el.value) : el.value;
  if (type === 'ui') {
    if (s[first] !== value) { s[first] = value; render(); }
  } else if (type === 'tab' && typing) renderTabs();
  else if (type === 'workholding-grip') {
    s.workholdingGrip = value;
    render();
  } else if (type === 'setup-offset') {
    const setup = bind.slice('setup-offset:'.length);
    model.enqueue('Change setup work offset',(id) => api.setupOffset(id,setup,value || null));
  } else if (['bulk-scope','bulk-field','bulk-op'].includes(type)) updateBulkFeedsDialog();
  else if (type === 'tool-type') {
    const data = Object.fromEntries(new FormData(el.form));
    patch(byId('tool-type-fields'),toolTypeFields(data));
  }
  else if (type === 'target-filter' || type === 'target-search') {
    modal[type === 'target-filter' ? 'filter' : 'query'] = value;
    updateTargetDialog();
  } else if (type === 'target-row') {
    const targetId = bind.slice('target-row:'.length);
    const geometry = s.features.find(({id}) => id === targetId);
    if (!geometry) return;
    const category = featureTargets(geometry);
    const ids = new Set(modal.draft[category] || []);
    if (value) ids.add(targetId);
    else ids.delete(targetId);
    modal.draft[category] = [...ids];
    updateTargetDialog();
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
    if (second === 'finishStrategy' && value === '') editOp(first,{reset:[second]},'Reset finish strategy');
    else {
      const reset = second === 'tabPlacement' && value !== 'auto' ? ['tabCount'] : undefined;
      const label = `Change ${titleCase(second).toLowerCase()}`;
      const params = {[second]:value};
      if (second === 'holdingTabs' || second.startsWith('tab')) editTabParams(first,params,reset,label);
      else editOp(first,{params,reset},label);
    }
  }
  else if (type === 'tab') tabPosition((positions) => {
    const point = positions[Number(second)];
    if (point) point[Number(third)] = value;
  },first);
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
  } else if (type === 'speed') { s.speed = Number(value); }
  else if (type === 'scrub') seek(atTime(s.timeline,value >= Number(el.max) ? s.timeline.total : value));
  else if (type === 'move-number') cursor(value-1);
  else if (type === 'preview-file') { s.fileIndex = Number(value); render(); }
  else if (type === 'preview-jump' && value) showCodeLine(value);
}

function commitBinding(el) {
  const key = el.dataset.bind;
  const persisted = /^(settings:|machine-profile$|origin:|custom-origin:|stock-size:|stock-bound:|vise:|fixture:|fixture-applies:|fixture-depth:|param:|op:|tab:)/;
  if (key && el.matches('input[type=text],input[type=number],select') && persisted.test(key)) {
    if (el.type === 'number' && (el.value === '' || el.validity.badInput)) {
      el.value = submittedFields.get(key) ?? el.defaultValue;
      return;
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
  const key = el.dataset.bind;
  if (key && el.matches('input[type=text],input[type=number]') && !/^(ui:|target-search)/.test(key)) drafts.set(key,el.value);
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
  if (key === 'Enter' && command) return handled(next);
  if (key.toLowerCase() === 'o' && command) return handled(actions.open);
  if (key.toLowerCase() === 's' && command) return handled(saveJob);
  if (editable) {
    if (key === 'Enter' && target.matches('input[type=text],input[type=number]')) return handled(() => {
      if (drafts.delete(target.dataset.bind)) commitBinding(target);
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
    if (altKey) return handled(() => moveSelected(direction));
    const ops = allOps(s.job), index = ops.findIndex(({id}) => id === target.dataset.value);
    return handled(() => selectOp(ops[index+direction]?.id,true));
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
  if (s.step === 'sim' && key === ' ' && !target.matches('button,summary')) return handled(togglePlayback);
  if (s.step === 'sim' && ['ArrowLeft','ArrowRight'].includes(key)) return handled(() => nextMove(key === 'ArrowLeft' ? -1 : 1,shiftKey));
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
