// The right pane: settings for whatever is selected, drawn from the manifest
// schema of its kind. Toolpaths, stock, workholding, machine and setups all
// use this one component.
import { $, clock, get, h, num, sentence, template } from '../format.js';
import { readField, renderFields, shownFields, stateOf, widgetOf } from './fields.js';
import { feedTable, inFeedTable, readFeed } from './feedtable.js';
import { compound, partsOf } from './compound.js';
import { itemsHtml } from './items.js';
import { chainsFor, chainSources, hasChainSource, missingEdges } from '../contracts/chains.js';
import { kindChoice } from '../contracts/proposals.js';
import { machineNeed } from './adder.js';
import { depthLine } from './planes.js';
import { changedFrom, groupSteps, nextNeeding, problemStep, stepLine } from './opsteps.js';

// The field that picks the cutter, drawn with the job's tool list.
const isTool = (f) => widgetOf(f) === 'tool';
const isHeights = (f) => compound[widgetOf(f)] === compound.heights;

export class Inspector {
  constructor(pane, {onEdit, onAction, onFeature, onToolStep, onPickStep}) {
    this.pane = pane;
    this.onToolStep = onToolStep;
    this.onPickStep = onPickStep;
    this.body = $('#rbody', pane);
    this.onEdit = onEdit;
    this.onAction = onAction;
    this.onFeature = onFeature;
    this.fields = new Map();
    this.drafts = new Map();
    this.body.addEventListener('change', (e) => {
      if (e.target.dataset.chainExtension) return this.onAction(this.target, 'chain-extension', {key:e.target.dataset.chainExtension,value:e.target.value});
      if (e.target.hasAttribute('data-chain-source') && e.target.value) return this.onAction(this.target, 'chain-link', {value:e.target.value});
      if (e.target.hasAttribute('data-chain-closure')) return this.onAction(this.target, 'chain-closure', {value:e.target.value});
      if (e.target.hasAttribute('data-same-plane')) return this.onAction(this.target, 'same-plane', {value:e.target.checked});
      if (e.target.hasAttribute('data-same-start')) return this.onAction(this.target, 'same-start', {value:e.target.checked});
      if (e.target.dataset.part != null) return this.compound(e.target.closest('[data-compound]'));
      if (e.target.dataset.method != null && this.target?.type === 'toolpath') return this.onAction(this.target, 'change-kind', {kind:e.target.value});
      if (e.target.dataset.angle && this.target) return this.onAction(this.target, 'direction-angle', {axis:e.target.dataset.angle, value:e.target.value});
      const key = e.target.dataset.field;
      if (!key || !this.fields.has(key)) return;
      const field = this.fields.get(key);
      const params = this.target?.op?.params ?? {};
      this.onEdit(this.targetOf(key), field, inFeedTable(field) ? readFeed(field, e.target, params) : readField(field, e.target));
    });
    // Opening or closing a section, and the height row under the pointer,
    // change what the viewport shows.
    this.body.addEventListener('toggle', (e) => {
      if (e.target.dataset?.id && this.target) this.onAction(this.target, 'section', {id:e.target.dataset.id, open:e.target.open});
    }, true);
    this.body.addEventListener('pointerover', (e) => {
      const key = e.target.closest?.('[data-height]')?.dataset.height ?? '';
      if (key !== this.hovered && this.target) { this.hovered = key; this.onAction(this.target, 'height-hover', {key}); }
    });
    this.body.addEventListener('pointerleave', () => {
      if (this.hovered && this.target) { this.hovered = ''; this.onAction(this.target, 'height-hover', {key:''}); }
    });
    this.body.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' && e.target.dataset.field) e.target.blur();
    });
    this.body.addEventListener('click', (e) => {
      const b = e.target.closest('button');
      // A pick list takes the next clicks on the part.
      const list = e.target.closest('[data-picklist]');
      if (list && this.target && !e.target.closest('input,select,label,summary,details') && (!b || !Object.keys(b.dataset).length)) {
        this.onAction(this.target, 'live-field', {key:list.dataset.picklist});
        return;
      }
      if (!b) return;
      if (b.dataset.ostepToggle) this.toggleStep(b.dataset.ostepToggle);
      else if (b.dataset.ostepNext) this.nextStep(b.dataset.ostepNext);
      else if (b.dataset.cmpOp) this.compound(b.closest('[data-compound]'), b.dataset.cmpOp);
      else if (b.dataset.reset) this.onEdit(this.targetOf(b.dataset.reset), this.fields.get(b.dataset.reset), {source:'calc'}, true);
      else if (b.dataset.suggest) this.onEdit(this.targetOf(b.dataset.suggest), this.fields.get(b.dataset.suggest), Number(b.dataset.value));
      else if (b.dataset.feature) this.onFeature(b.dataset.feature);
      else if (b.dataset.action) this.onAction(this.target, b.dataset.action, b.dataset);
    });
  }

  // A compound control changed: commit its value, or keep the entry as a
  // draft with a note until it is complete.
  compound(container, op) {
    const key = container?.dataset.compound;
    const field = this.fields.get(key);
    const control = field && compound[widgetOf(field)];
    if (!control || this.target?.type !== 'toolpath') return;
    const state = stateOf(this.target.op.params?.[key]);
    const parts = {...partsOf(container), ...(op ? {__op:op} : {})};
    const {op: target} = this.target;
    const result = control.read(parts, state, {bounds:this.bounds, kind:this.ctx.manifest.kind(target.kind), readouts:target.readouts});
    const id = `${this.target.id}:${key}`;
    if (result.draft) {
      this.drafts.set(id, {parts:result.draft, error:result.error});
      this.showOp(this.ctx, this.target.op);
      return;
    }
    this.drafts.delete(id);
    if (result.reset) this.onEdit(this.target, field, {source:'calc'}, true);
    else if (result.value !== undefined) this.onEdit(this.target, field, result.value);
    else this.showOp(this.ctx, this.target.op);
  }

  // Which tab of the open toolpath is open. Opening a toolpath always opens
  // its first tab, the tool; a problem marks its tab but never moves you.
  stepState(op, groups, problem) {
    if (this.ostep?.op !== op.id) {
      const first = groups[0]?.step.id;
      this.ostep = {op:op.id, kind:op.kind, open:new Set(first ? [first] : []), problem, groups};
      return;
    }
    this.ostep.problem = problem;
    this.ostep.groups = groups;
  }

  stepOpen(id) { return this.target?.type === 'toolpath' && Boolean(this.ostep?.open.has(id)); }

  // A tab click opens that tab; the open one stays open.
  toggleStep(id) {
    if (!this.ostep || this.target?.type !== 'toolpath') return;
    if (this.ostep.open.has(id) && this.ostep.open.size === 1) return;
    this.ostep.open = new Set([id]);
    this.restep();
  }

  // Keys 1 to 5 jump straight to a step.
  openStepAt(index) {
    const id = this.ostep?.groups?.[index]?.step.id;
    if (!id || this.target?.type !== 'toolpath') return false;
    this.ostep.open = new Set([id]);
    this.restep();
    return true;
  }

  // A finishing act on a step folds it and opens the next one that still
  // needs something, or none when the rest are fine as planned.
  nextStep(id) {
    if (!this.ostep) return;
    const next = nextNeeding(this.ostep.groups, id, (step) => step === this.ostep.problem);
    this.ostep.open.delete(id);
    if (next) this.ostep.open.add(next);
    this.restep();
  }

  // Leaves the open step: no tab open.
  closeSteps() {
    if (!this.ostep || this.target?.type !== 'toolpath') return;
    this.ostep.open.clear();
    this.restep();
  }

  // Choosing a tool in the library is a finishing act on its step.
  toolChosen() {
    const group = this.ostep?.groups.find(({core}) => core.some(isTool));
    if (group && this.ostep.open.has(group.step.id)) this.nextStep(group.step.id);
  }

  // The field that holds the tool, for an edit made outside the pane.
  toolField() { return [...this.fields.values()].find(isTool); }

  restep() {
    this.showOp(this.ctx, this.target.op);
    this.onAction(this.target, 'section', {});
  }

  // Where an edit to this field goes: the entity that owns it, in a setup
  // step that shows fields of several; otherwise what is open.
  targetOf(key) { return this.routes?.get(key) ?? this.target; }

  // One step of the Setup stage: fields from the entities that own them.
  showStep(card, setupId, step) {
    this.target = {type:'step', id:`step:${setupId}:${step}`, setup:setupId, step};
    this.fields = new Map(card.fields.map(({key, field}) => [key, field]));
    this.routes = new Map(card.fields.map(({key, entity}) => [key, {type:entity.type, id:entity.id, entity}]));
    this.title(card.title);
    $('#rtime').textContent = card.count;
    this.render(card.html);
    this.open();
    this.syncToolStep();
  }

  // A job panel (machine, bodies, a setup): its own HTML, plus any entity
  // fields it borrows from a setup step, which edit as they do there.
  showPanel(title, html, fields = []) {
    this.target = {type:'panel'};
    this.fields = new Map(fields.map(({key, field}) => [key, field]));
    this.routes = new Map(fields.map(({key, entity}) => [key, {type:entity.type, id:entity.id, entity}]));
    this.title(title);
    this.render(html);
    this.open();
    this.syncToolStep();
  }

  open() {
    this.pane.classList.remove('shut','fold');
    $('#rfold').setAttribute('aria-expanded','true');
  }

  close() { this.pane.classList.add('shut'); this.target = null; this.syncToolStep(); }

  // Tells the viewport which toolpath has its Tool step open, and which
  // has the step that takes picks on the part open, if any.
  syncToolStep() {
    const toolpath = this.target?.type === 'toolpath';
    const group = this.ostep?.groups?.find(({core}) => core.some(isTool));
    const open = toolpath && group && this.ostep.open.has(group.step.id);
    this.onToolStep?.(open ? this.target.op : null);
    const picks = this.ostep?.groups?.find(({step}) => step.targets);
    this.onPickStep?.(toolpath && picks && this.ostep.open.has(picks.step.id) ? this.target.op : null);
  }

  title(text, time, op = null) {
    $('#rkind').hidden = !op;
    $('#roff').hidden = !op;
    $('#rdel').hidden = !op;
    if (op) {
      const label = op.enabled === false ? 'Switch on' : 'Switch off';
      $('#roff').setAttribute('aria-label', label);
      $('#roff').title = label;
      $('#roff').setAttribute('aria-pressed', String(op.enabled === false));
    }
    $('#rtitle').textContent = text;
    $('#rside').textContent = text;
    $('#rtime').textContent = time ? clock(time) : '';
  }

  // Keep focus and scroll when the same target re-renders after an edit.
  render(html) {
    const focused = document.activeElement?.dataset?.field;
    const scroll = this.body.scrollTop;
    const open = [...this.body.querySelectorAll('details[open]')].map((d) => d.dataset.id);
    this.body.innerHTML = html;
    for (const id of open) this.body.querySelector(`details[data-id="${CSS.escape(id)}"]`)?.setAttribute('open','');
    this.body.scrollTop = scroll;
    if (focused) this.body.querySelector(`[data-field="${focused}"]`)?.focus({preventScroll:true});
  }

  showOp(ctx, op) {
    const {manifest, job, features} = ctx;
    if (this.target?.id !== op.id) this.drafts.clear();
    this.ctx = ctx;
    this.target = {type:'toolpath', id:op.id, op};
    this.routes = null;
    this.title(op.name, op.playbackTime ?? op.time, op);
    const kind = manifest.kind(op.kind);
    const fields = manifest.fields(op.kind);
    this.fields = new Map(fields.map((f) => [f.key, f]));
    const values = {...op.params, toolId:{value:op.toolId, source:op.toolSource === 'override' ? 'override' : op.toolSource}};
    const bounds = job.setups?.find((s) => s.ops?.some((o) => o.id === op.id))?.partBounds;
    this.bounds = bounds;
    const widgets = {tool:(f, s, o) => toolPick(job, s, o)};
    for (const [name, control] of Object.entries(compound)) {
      widgets[name] = (f, s, o) => {
        const d = this.drafts.get(`${op.id}:${f.key}`);
        return control.render(f, s, {...o, draft:d?.parts, error:d?.error, ctx:{bounds, live:ctx.live, liveSlot:ctx.liveSlot, readouts:op.readouts, kind, pointName:(slot, point) => ctx.pointName?.(op.id, slot, point)}});
      };
    }
    const fctx = {scope:op.id, manifest, widgets, context:{kind:op.kind, openChain:chainsFor(op).some((c) => !c.closed), closedChain:chainsFor(op).some((c) => c.closed)}, valuePick:ctx.valuePick?.op === op.id ? ctx.valuePick.key : null};
    let out = '';
    // What went wrong sits under the settings, where it can grow without
    // moving the tabs and fields under the cursor.
    let status = '';
    const {available, why} = manifest.availability(op.kind);
    if (!available) status += `<div class="sec"><p class="note warn">${h(kind?.name ?? op.kind)} can't be planned here: ${h(why)}</p></div>`;
    if (op.enabled === false) status += `<div class="sec"><p class="note">This toolpath is switched off.</p></div>`;
    // What stopped the feeds being worked out (a stickout the tool can't
    // reach to, say) comes first: it is usually why the plan failed.
    const calcNotes = op.enabled === false || op.status === 'generated' ? [] : op.calculationNotes ?? [];
    if (calcNotes.length) status += `<div class="sec">${calcNotes.map((n) => `<p class="note warn">${h(n)}</p>`).join('')}</div>`;
    if (op.refusal && op.enabled !== false) {
      const r = op.refusal;
      // One plain line, where it happened on the part, and the planner's own
      // words only behind Details.
      const where = r.at?.xyz ? '<button class="btn" data-action="refusal-where">Show where</button>' : '';
      const fixes = (r.actions ?? []).map((a, i) => a.patch || a.setup ? `<button class="btn" data-action="patch" data-index="${i}">${h(a.label)}</button>` : '').join('');
      status += `<div class="sec"><p class="note warn"><b>${h(r.title)}</b>${r.detail ? `<br>${h(r.detail)}` : ''}</p>
        ${where || fixes ? `<div class="acts">${where}${fixes}</div>` : ''}
        ${r.technical ? `<details data-id="refusal-details"><summary>Details</summary><p class="note">${h(r.technical)}</p></details>` : ''}</div>`;
    } else if (op.reason && op.enabled !== false && op.status !== 'generated') {
      status += `<div class="sec"><p class="note warn">${h(op.reason)}</p></div>`;
    }
    // Collisions on a path it still made: one line each, which puts the
    // playhead on that move and lights its mark.
    if (op.errors?.length && op.enabled !== false) {
      status += `<div class="sec errs"><div class="stack">${op.errors.map((e, i) => `<button class="opt err" data-action="collision" data-index="${i}">
        <span class="n">!</span><span><b>${h(e.text)}</b></span></button>`).join('')}</div></div>`;
    }
    // What it cuts is the live field: clicks on the part add to it or take
    // away from it while this toolpath is open.
    const cuts = cutChips(manifest, features, op, ctx.geo);
    const t = kind?.schema?.targets;
    // A refused toolpath that cuts nothing picked points to what it cuts.
    const pickable = Boolean(t?.featureKinds?.length || t?.faces?.length || t?.edges?.length);
    const chains = chainsFor(op);
    // A toolpath that made a path from its automatic choice needs no pick.
    const needs = !cuts && !chains.length && t && op.status !== 'generated' && (t.minCount > 0 || t.picksTargetFaces || Boolean(op.refusal) && pickable);
    const what = t?.faces?.length && !t?.featureKinds?.length ? 'faces' : t?.edges?.length && !t?.featureKinds?.length ? 'edges' : 'features';
    // Holes only: the other holes of the same size, or those at the same start height.
    // Holes come with every hole of their size; this narrows that to one start height.
    const holes = t?.featureKinds?.length && t.featureKinds.every((k) => manifest.feature(k).dimensions?.includes('{dia}'));
    const grow = holes ? `<label class="check samestart"><input type="checkbox" data-same-start${ctx.sameStart ? ' checked' : ''}> Same start height only</label>` : '';
    // The pick lists: what it cuts, and where it stays off or inside. The
    // active one takes clicks on the part; a click on a list makes it active.
    const hasBoundary = fields.some((f) => widgetOf(f) === 'boundary' && f.editable) || Boolean(t?.chainKinds?.includes('closed'));
    // A rectangle to stay inside gives way to a boundary where the kind has one.
    const yields = (f) => widgetOf(f) === 'containment' && hasBoundary;
    const lists = fields.filter((f) => f.editable && compound[widgetOf(f)]?.chips && !yields(f));
    const inside = chains.some((c) => c.closed) ? `Auto, inside the ${chains.length === 1 ? 'loop' : 'loops'}` : '';
    const empty = needs ? `<span class="empty warn">No ${what} picked</span>` : `<span class="empty">${cuts ? '' : chains.length ? inside : 'Auto'}</span>`;
    // One list of what it cuts: picked features, loops and chains, and a
    // switch for what a click on the part takes next.
    const edgeIds = features?.length ? new Set(features.filter((f) => f.id?.startsWith('edge-')).map((f) => f.id)) : null;
    const cutDraft = ctx.chainDraft?.into === 'stock' ? null : ctx.chainDraft;
    const drafting = cutDraft && !cutDraft.paused ? cutDraft.mode : null;
    // What a click on the part takes, named as Fusion names its selection types.
    const closedOk = t?.chainKinds?.includes('closed');
    const holeOnly = t?.featureKinds?.length && t.featureKinds.every((k) => manifest.feature(k).dimensions?.includes('{dia}'));
    // A chamfer follows edges first, as Fusion's 2D chamfer takes a contour.
    const edgeFirst = t?.edges?.length && t.featureKinds?.some((k) => /chamfer/.test(k));
    // A surface finish takes faces first: any feature is only a set of them.
    const facesFirst = t?.faces?.length && t.featureKinds?.includes('any');
    const modes = [
      ...(edgeFirst ? [['edges', 'Edges']] : []),
      ...(facesFirst ? [['faces', 'Faces']] : []),
      ...(t?.featureKinds?.length ? [['pockets', holeOnly ? 'Holes' : 'Pockets']] : []),
      ...(t?.faces?.length && !facesFirst ? [['faces', 'Faces']] : []),
      ...(closedOk ? [['loop', 'Chain · closed']] : []),
      ...(t?.chainKinds?.includes('open') ? [['manual', 'Chain · open']] : []),
    ];
    const current = drafting ?? (modes.some(([key]) => key === ctx.pickType) ? ctx.pickType : modes[0]?.[0]);
    // Buttons, not a native list: a list's options fight the clicks that
    // the box around them takes.
    const modeSwitch = modes.length > 1 ? `<div class="picktype"><span>Select</span><div class="seg" role="group" aria-label="Select">${modes.map(([key, label]) =>
      `<button type="button" data-action="pick-type" data-value="${key}" aria-pressed="${key === current}">${label}</button>`).join('')}</div>${current === 'pockets' && !holeOnly
      ? `<label class="check"><input type="checkbox" data-same-plane${ctx.samePlane ? ' checked' : ''}> Same plane faces</label>` : ''}</div>` : '';
    // Stock contours: loops that stand in for the stock outline, as Fusion's.
    const stockChains = op.targets?.stockChains ?? [];
    const stockLive = ctx.chainDraft?.into === 'stock' && !ctx.chainDraft.paused;
    const stockBox = t?.chainClosures?.length ? `<div class="sec pick${stockLive ? ' live' : ''}" data-picklist="__stock"><span class="label">Stock contours</span><div class="chips">${stockChains.length
      ? stockChains.map((c, i) => `<span class="chip"><button>${h(ctx.geo?.chainName?.(c) ?? `Loop · ${c.edges.length} edges`)}</button><button class="x" data-action="stock-remove" data-index="${i}" aria-label="Remove stock contour" title="Remove stock contour">×</button></span>`).join('')
      : '<span class="empty">Setup stock</span>'}</div></div>` : '';
    const chainRows = chainEditor(t?.chainKinds, t?.chainClosures, op.targets, cutDraft, op.resolvedTargets, t?.chainKinds?.length ? chainSources(job, op, t.chainKinds) : [], t?.chainExtensions, op.id, edgeIds, ctx.geo?.chainName, true);
    // The box lit is the one clicks on the part go to; none is lit until clicked.
    let targets = `<div class="sec cuts pick${ctx.cutLive || drafting ? ' live' : ''}${drafting ? ' drafting' : ''}" data-picklist=""><span class="label">Cut</span><div class="chips">${cuts || empty}</div>${grow}${chainRows}${modeSwitch}</div>${stockBox}`;
    for (const f of lists) {
      const control = compound[widgetOf(f)];
      const chips = control.chips(f, stateOf(op.params?.[f.key]), {editable:true, geo:ctx.geo});
      const editor = control.editor && stateOf(values[f.key]).value != null ? '<details data-id="rect-limits"><summary>Setup XY limits</summary>'+
        widgets[widgetOf(f)](f,stateOf(values[f.key]),{editable:true})+'</details>' : '';
      targets += `<div class="sec pick${ctx.live === f.key ? ' live' : ''}" data-picklist="${h(f.key)}"><span class="label">${h(control.title)}</span>
        <div class="cmp" data-compound="${h(f.key)}"><div class="chips">${chips || '<span class="empty">None</span>'}</div></div>${editor}</div>`;
    }
    // Where the plan stopped short of what the settings ask for, and why.
    const stops = op.readouts?.limitNotes ?? [];
    // Where the plan fell short of the settings: one line, the words on demand.
    if (stops.length) targets += `<div class="sec"><details data-id="stops" class="stops"><summary class="warn">${stops.length === 1 ? '1 note' : `${stops.length} notes`} on this path</summary>${stops.map((n) => `<p class="note">${h(n)}</p>`).join('')}</details></div>`;
    // On a machine that turns the part, what it cuts can be divided among
    // the fewest fixed rotary positions that reach it.
    const tilts = Boolean(job.rotaryAxes?.length && indexes(kind));
    if (tilts && cuts) targets += '<div class="sec"><div class="acts"><button class="btn quiet" data-action="auto-index">Choose rotary positions</button></div></div>';
    // The settings, as stacked steps.
    const visible = fields.filter((f) => (f.editable || stateOf(values[f.key]).value != null) &&
      !(yields(f) && stateOf(values[f.key]).value == null) && !lists.includes(f));
    const groups = groupSteps(manifest.operationRoute, visible);
    const problem = problemStep(groups, op, {needsTargets:Boolean(needs)});
    this.stepState(op, groups, problem);
    const changed = changedFrom(values);
    const tool = op.toolNumber != null ? `T${op.toolNumber} · ${op.toolDescription ?? ''}` : '';
    const cutCount = (op.targets?.features?.length ?? 0) + (op.targets?.faces?.length ?? 0) + (op.targets?.edges?.length ?? 0);
    const cutLine = [cutCount ? `${cutCount} ${cutCount === 1 ? what.replace(/s$/, '') : what}` : '', chains.length ? `${chains.length} chain${chains.length === 1 ? '' : 's'}` : ''].filter(Boolean).join(' · ');
    out += methodRow(manifest, job, kindChoice(manifest, op));
    // The steps are tabs: one open at a time, its head the tab. A closed
    // tab's one-line summary is its tooltip; a dot marks changes and amber a problem.
    let tabs = '', panel = '';
    groups.forEach((group) => {
      const {step, core, more} = group;
      const open = this.ostep.open.has(step.id);
      const dot = [...core, ...more].some(changed) || core.some(isTool) && op.toolSource === 'override';
      const line = stepLine(group, values, {tool, cuts:cutLine, isTool, extra:core.some(isHeights) ? depthLine(op) : ''});
      tabs += `<button class="otab${open ? ' on' : ''}${problem === step.id ? ' warn' : dot ? ' dot' : ''}" data-ostep-toggle="${h(step.id)}" aria-selected="${open}" title="${h(line)}">${h(step.label)}</button>`;
      if (!open) return;
      let body = step.targets ? targets : '';
      const lead = core.filter(isTool);
      if (lead.length) body += `<div class="sec"><div class="fields">${renderFields(lead, values, fctx)}</div>
        <div class="acts"><button class="btn quiet" data-action="shop-tool" title="Change its size, stickout and holder">Edit this tool in the Shop</button></div></div>`;
      if (lead.length && tilts) body += directionRow(op, job.rotaryAxes, ctx.orientPick === op.id, ctx.axisAngles, ctx.anglesPending === op.id);
      const feeds = [...core, ...more].filter(inFeedTable);
      // The chip it actually cuts, after chip thinning: the feed per tooth it
      // programs reads heavier than it is on a light radial pass.
      const chip = op.readouts?.chipLoad;
      const chipLine = Number.isFinite(chip) ? `<p class="ro chipline">Chip ${h(num(chip, 3))} ${h(op.readouts.chipLoadUnit ?? 'mm/tooth')}</p>` : '';
      if (feeds.length) body += `<div class="sec">${feedTable(feeds, values, {scope:op.id})}${chipLine}</div>`;
      const rest = [...core.filter((f) => !lead.includes(f)), ...more].filter((f) => !feeds.includes(f));
      if (shownFields(rest, values, fctx).length) body += `<div class="sec"><div class="fields">${renderFields(rest, values, fctx)}</div></div>`;
      panel = `<section class="ostep open" data-ostep="${h(step.id)}"><div class="obody">${body}</div></section>`;
    });
    out += `<nav class="otabs" role="tablist">${tabs}</nav>${panel}${status}`;
    // The cut as the machine will see it, and what the plan says about this
    // toolpath. How the feeds were worked out stays out of the pane.
    const readouts = cutData(op.readouts);
    const notes = [...(op.readouts?.fixtureNote ? [op.readouts.fixtureNote] : []),
      ...(op.readouts?.operationNotes ?? []).filter((n) => !stops.includes(n))];
    if (readouts.length || notes.length) {
      out += `<div class="sec"><details data-id="why"><summary>Cutting data</summary><div class="stack">
        ${readouts.map(([label, value]) => `<div class="kv"><span>${h(label)}</span><span class="num">${h(value)}</span></div>`).join('')}
        ${notes.map((n) => `<p class="note">${h(n)}</p>`).join('')}</div></details></div>`;
    }
    this.render(out);
    this.open();
    this.syncToolStep();
  }

  showEntity(ctx, entity) {
    const {manifest} = ctx;
    this.target = {type:entity.type, id:entity.id, entity};
    this.routes = null;
    this.title(entity.label + (entity.type === 'setup' ? ` · ${entity.record.name}` : ''));
    // A setup may accept only some of its own settings (the server lists them).
    const {settable, settableReasons} = entity.record;
    // The rotary axis is set in the Setup route, where it can be picked.
    const fields = manifest.entity(entity.type).fields.filter((f) => !f.needs).map((f) => {
      const head = f.write?.route === 'command' ? f.write.path.split('.')[0] : null;
      return Array.isArray(settable) && head && !settable.includes(head) ? {...f, editable:false, hint:settableReasons?.[head]} : f;
    });
    this.fields = new Map(fields.map((f) => [f.key, f]));
    const values = Object.fromEntries(fields.map((f) => {
      const raw = get(entity.record, f.read);
      const state = stateOf(raw);
      const source = f.source ? get(entity.record, f.source) : state.source;
      const unsupported = f.unsupported ? get(entity.record, f.unsupported) : undefined;
      return [f.key, {...state, source:source === 'auto' ? 'calc' : source, unsupported}];
    }));
    const fctx = {scope:entity.id, manifest, setupScoped:entity.type === 'fixture' || entity.type === 'setup',
      widgets:{items:(f, state, {editable}) => itemsHtml(entity.record, ctx.items ?? ctx.job.fixtures?.items, editable)}};
    const shown = fields.filter((f) => f.editable || values[f.key].value != null || widgetOf(f));
    let out = entity.type === 'setup' ? setupLead(entity, ctx.focus === entity.record.id) : '';
    // Fields that name a group get a section each, in the order they appear.
    const groups = [...new Set(shown.map((f) => f.group).filter(Boolean))];
    for (const group of groups) {
      out += `<div class="sec"><span class="label">${h(group)}</span><div class="fields">${renderFields(shown.filter((f) => f.group === group), values, fctx)}</div></div>`;
    }
    const loose = shown.filter((f) => !f.group);
    if (loose.length) out += `<div class="sec"><div class="fields">${renderFields(loose, values, fctx)}</div></div>`;
    if (entity.type === 'setup') out += setupActions(ctx, entity);
    if (ctx.proposals?.length) {
      out += `<div class="sec sugg"><details data-id="sugg" open><summary>${ctx.proposals.length} suggestion${ctx.proposals.length > 1 ? 's' : ''}</summary>
        ${ctx.proposals.map((p, i) => `<button class="opt" data-action="proposal" data-index="${i}">${icon()}<span><b>${h(p.label)}</b><small>${h(p.summary ?? '')}</small></span></button>`).join('')}</details></div>`;
    }
    this.render(out);
    this.open();
    this.syncToolStep();
  }
}

// The top of a setup's pane: what goes into the machine and how to add work.
// Working in one setup only keeps playback and new toolpaths in it.
function setupLead(entity, focused) {
  const s = entity.record;
  const size = s.stockSize?.length === 3 ? `${s.stockSize.map((v) => num(v, 1)).join(' × ')} mm` : '';
  const count = s.ops?.length ?? 0;
  return `<div class="sec lead"><p class="note">${size ? `Stock going in: <b>${h(size)}</b> · ` : ''}${count} toolpath${count === 1 ? '' : 's'}</p>
    <div class="acts"><button class="btn primary" data-action="open-adder">+ Add a toolpath to this setup</button>
    <button class="btn" data-action="focus" aria-pressed="${focused}">${focused ? 'Work in the whole job' : 'Work in this setup only'}</button></div></div>`;
}

// A setup holds toolpaths: add any kind to it, bring back the suggested
// ones, or add another setup from the sides the manifest offers.
function setupActions({manifest, job}, entity) {
  let out = `<div class="sec"><div class="acts"><button class="btn" data-action="restore" title="Bring back toolpaths you deleted or switched off from the suggested plan">Restore suggested toolpaths</button></div></div>`;
  const create = manifest.entity('setup').create;
  const taken = new Set(job.setups.map((s) => s.side));
  const free = (create?.choices ?? []).filter((c) => !taken.has(c.value));
  if (free.length) {
    out += `<div class="sec"><span class="label">${h(create.label ?? 'Add a setup')}</span><div class="chips">${free.map((c) =>
      `<button class="chip" data-action="add-setup" data-value="${h(c.value)}">${h(c.label)}</button>`).join('')}</div></div>`;
  }
  return out;
}

// Chip load, surface speed and spindle load: the numbers a machinist checks
// a cut by. [label, value with unit] for those the plan reported.
const CUT_DATA = [
  ['chipLoad', 'Chip load', (r) => `${num(r.chipLoad, 3)} ${r.chipLoadUnit ?? 'mm/tooth'}`],
  ['surfaceSpeed', 'Surface speed', (r) => `${num(r.surfaceSpeed, 0)} m/min`],
  ['powerPct', 'Spindle load', (r) => `${num(r.powerPct, 0)}%`],
  ['peakPowerPct', 'Peak spindle load', (r) => `${num(r.peakPowerPct, 0)}%`],
  ['swarfMaxTiltDeg', 'Tool tilt', (r) => `up to ${num(r.swarfMaxTiltDeg, 1)}°`],
  ['swarfFlankFaces', 'Flank contact', (r) => `${num(r.swarfFlankFaces, 0)} face${r.swarfFlankFaces === 1 ? '' : 's'}`],
];
export function cutData(readouts = {}) {
  const out = CUT_DATA.filter(([key]) => Number.isFinite(readouts?.[key])).map(([, label, text]) => [label, text(readouts)]);
  // A drill's tip travels past the depth its full diameter reaches.
  const drill = readouts?.drillDepths;
  if (Number.isFinite(drill?.tipTravelMm) && Number.isFinite(drill?.fullDiameterMm)) {
    out.push(['Tip travel · full diameter', `${num(drill.tipTravelMm, 2)} · ${num(drill.fullDiameterMm, 2)} mm`]);
  }
  return out;
}

// The methods that carry out this toolpath's command, the one it uses
// chosen. Changing it carries the settings the new method shares over.
// Only methods this job's machine can plan are offered.
export function methodRow(manifest, job, current) {
  const id = manifest.kind(current)?.command;
  const command = (manifest.data?.commands ?? []).find((c) => c.id === id);
  if (!command) return '';
  const choices = (command.methods ?? []).filter((m) => {
    // A method kept out of the picker still shows on its own toolpaths.
    const kind = (m.available !== false || m.kind === current) && manifest.kind(m.kind);
    return kind && (m.kind === current || manifest.availability(m.kind).available && !machineNeed(kind, job.rotaryAxes));
  });
  if (choices.length < 2) return '';
  return `<div class="sec method"><div class="fields"><div class="fld wide"><label for="method-pick">${h(command.label)}</label>
    <select id="method-pick" data-method="">${choices.map((m) => `<option value="${h(m.kind)}" ${m.kind === current ? 'selected' : ''}>${h(m.label)}</option>`).join('')}</select></div></div></div>`;
}

// Which way the tool points while this toolpath cuts: setup Z, along a face
// or edge picked on the part (kept linked to it, and flippable), or typed
// rotary angles. Under it, the rotary position the plan used.
export function directionRow(op, rotaryAxes, picking, picked = null, anglesPending = false) {
  const o = op.orientation;
  // Angles shows at once; the edit that turns the part follows.
  const mode = picking ? 'part' : anglesPending || o?.kind === 'rotary' ? 'angles' : !o ? 'setup' : 'part';
  const seg = [['setup', 'Setup Z'], ['part', 'From part'], ['angles', 'Angles']].map(([value, label]) =>
    `<button data-action="direction" data-value="${value}" aria-pressed="${mode === value}">${label}</button>`).join('');
  // The angles it turns to: the plan's, else those the pick was checked at.
  const index = op.readouts?.rotaryIndex ?? (picked && Object.keys(picked).length ? picked : null);
  const angles = index ? Object.entries(index).map(([axis, v]) => `${axis.toUpperCase()} ${num(v, 1)}°`).join(' · ') : '';
  let detail = '';
  let at = angles;
  if (picking) detail = '<div class="chips"><span class="empty">None picked</span></div>';
  else if (mode === 'part') {
    const [what, id] = Object.entries(o.from ?? {})[0] ?? [];
    // A direction with no pick behind it reads as the angles it turns to.
    const label = what ? `${sentence(what)} ${id}` : angles || `Along ${o.axis.map((v) => num(v, 3)).join(', ')}`;
    if (!what && angles) at = '';
    // Pointing at the chip lights the face or edge it came from.
    const source = what ? `${what}-${String(id).replace(/^\D+-/, '')}` : '';
    detail = `<div class="chips"><span class="chip"${source ? ` data-ids="${h(source)}"` : ''}><button tabindex="-1"${source ? ` data-feature="${h(source)}"` : ''}>${h(label)}</button><button class="x" data-action="direction-flip" aria-label="Flip" title="Flip">⇅</button></span></div>`;
  } else if (mode === 'angles') {
    const lower = Object.fromEntries(Object.entries(index ?? {}).map(([axis, v]) => [axis.toLowerCase(), v]));
    detail = `<div class="fields">${rotaryAxes.map((axis) => {
      const value = o?.kind === 'rotary' ? o[axis.toLowerCase()] ?? 0 : lower[axis.toLowerCase()] ?? 0;
      return `<div class="fld"><label for="dir-${h(axis)}">${h(axis)}</label><div class="box unit"><input type="text" inputmode="decimal" id="dir-${h(axis)}" data-angle="${h(axis)}" value="${h(num(value, 3))}"><span class="u">°</span></div></div>`;
    }).join('')}</div>`;
    at = '';
  }
  return `<div class="sec dir"><span class="label">Tool direction</span><div class="seg" role="group" aria-label="Tool direction">${seg}</div>${detail}${at ? `<p class="ro">${h(at)}</p>` : ''}</div>`;
}

// Whether the app plans this kind at a fixed rotary index away from the setup's axis.
const indexes = (kind) => kind?.schema?.app_supported?.some((c) => c.chart === 'tilted' && c.axis === 'fixed');

const icon = () => '<svg viewBox="0 0 34 34" aria-hidden="true"><rect x="8" y="11" width="18" height="13" rx="1.5" stroke-dasharray="3 3"/></svg>';

// The kind of toolpath, changeable in place from the same list "Add a
// toolpath" offers, grouped by stage, with the kinds that can't be planned
// here shown but off.

// The toolpath's tool as one row; choosing another opens the tool library.
function toolPick(job, state, {id, editable}) {
  const t = (job.toolLibrary ?? []).find((tool) => tool.id === state.value);
  const name = t ? `T${t.number} · ${t.description ?? t.name}` : 'No tool yet';
  return `<button id="${id}" class="toolpick" data-action="tool-drawer" ${editable ? '' : 'disabled'} title="Choose from the tool library">
    <span>${h(name)}</span><em>${t ? 'Change' : 'Choose'}</em></button>`;
}

export function featureLabel(manifest, feature) {
  const kind = manifest.feature(feature.kind);
  return {name:feature.name || kind.label, dims:template(kind.dimensions, feature)};
}

function cutChips(manifest, features, op, geo) {
  if (!features) return '';
  const byId = new Map(features.map((f) => [f.id, f]));
  const faceOwner = new Map();
  for (const f of features) if (manifest.feature(f.kind).address === 'faces') for (const face of f.faces ?? []) faceOwner.set(String(face), f);
  // Faces that make up a whole region read as that region.
  const faces = new Set((op.targets?.faces ?? []).map(String));
  const regions = [];
  for (const face of faces) {
    const region = geo?.region(face);
    if (!region || regions.includes(region) || !region.faces.every((f) => faces.has(String(f)))) continue;
    regions.push(region);
  }
  for (const region of regions) for (const f of region.faces) faces.delete(String(f));
  const picked = [
    ...(op.targets?.features ?? []).map((id) => byId.get(id)),
    ...(op.targets?.edges ?? []).map((id) => byId.get(id)),
    ...[...faces].map((face) => faceOwner.get(face)),
  ].filter(Boolean);
  const regionChips = regions.map((r) => `<span class="chip" data-ids="${h(r.faces.join(' '))}"><button data-feature="${h(r.faces[0])}">${h(`Region ×${r.faces.length}`)}</button><button class="x" data-action="untarget" data-ids="${h(r.faces.join(' '))}" aria-label="Stop cutting this region" title="Stop cutting this region">×</button></span>`).join('');
  const seen = new Map();
  // Picks of one kind and size share a chip: two Ø6 holes, not a Ø6 and a Ø20 as "Hole ×2".
  for (const f of new Set(picked)) {
    const {name: base, dims} = featureLabel(manifest, f);
    const name = dims ? `${base} ${dims}` : base;
    if (!seen.has(name)) seen.set(name, []);
    seen.get(name).push(f.id);
  }
  return regionChips + [...seen].slice(0, 12).map(([name, ids]) =>
    `<span class="chip" data-ids="${h(ids.join(' '))}"><button data-feature="${h(ids[0])}">${h(name)}${ids.length > 1 ? ` ×${ids.length}` : ''}</button><button class="x" data-action="untarget" data-ids="${h(ids.join(' '))}" aria-label="Stop cutting ${h(name)}" title="Stop cutting ${h(name)}">×</button></span>`).join('');
}

// The server advertises exactly the chain forms an operation consumes.
// `inline` draws only the chains and the draft, for the Cut list: the
// Feature / Loop / Chain switch there starts and stops picking.
export function chainEditor(kinds, closures, targets, draft, resolvedTargets, sources = [], extensions = false, opId = '', known = null, name = null, inline = false) {
  const saved = chainsFor({targets, resolvedTargets});
  if (!kinds?.length && !saved.length) return '';
  const action = (cmd, label, extra = '') => '<button type="button" class="btn quiet" data-action="chain-' + cmd + '" ' + extra + '>' + h(label) + '</button>';
  const count = chain => chain.edges.length + (chain.edges.length === 1 ? ' edge' : ' edges');
  const describe = chain => {
    const named = name?.(chain);
    return named ? named + ' · ' + count(chain) : (chain.closed ? 'Closed loop' : targets?.openClosure === 'join' ? 'Chain closed by a line' : 'Open chain') + ' · ' + count(chain);
  };
  // An area loop bounds material; only a followed or open chain has a direction.
  const directed = chain => !chain.closed || !closures?.length;
  const rows = saved.map((chain, i) => {
    const index = 'data-index="' + i + '"';
    // A saved chain whose edges the model no longer has needs a repair.
    const lost = missingEdges(chain, known);
    const state = lost ? ' · <span class="warn">' + (lost === 1 ? '1 edge' : lost + ' edges') + ' no longer in the model</span>' : '';
    // The chip shows the chain on the part; its × takes just that chain away.
    const label = describe(chain) + (chain.reversed && directed(chain) ? ' · reversed' : '');
    const x = '<button class="x" data-action="chain-remove" ' + index + ' aria-label="Remove ' + h(label) + '" title="Remove ' + h(label) + '">×</button>';
    return '<div class="chain-saved' + (lost ? ' broken' : '') + '"><span class="chip"><button data-action="chain-show" ' + index + '>' + h(label) + '</button>' + x + '</span>' + state +
      '<div class="acts">' + action('edit', lost ? 'Re-pick' : 'Edit',index) + (directed(chain) && !lost ? action('reverse','Reverse',index) : '') + '</div></div>';
  });
  const link = targets?.chainSource;
  if (sources.length || link) {
    const listed = sources.some(source => source.id === link);
    const options = sources.map(source => '<option value="'+h(source.id)+'"'+(source.id === link ? ' selected' : '')+'>'+h(source.label)+'</option>');
    if (link && !listed) options.push('<option selected value="'+h(link)+'">Missing toolpath</option>');
    rows.push('<label>Use chains from <select data-chain-source><option value="">This toolpath</option>'+options.join('')+'</select></label>');
    if (link && saved.length) rows.push(action('detach','Make local copy'));
  }
  if (!link && saved.length && hasChainSource(targets) && targets.chains?.length) rows.push(action('feature','Use feature geometry'));
  if (link || saved.length > 1) rows.push('<div class="acts">'+action('clear','Reset to automatic')+'</div>');
  if (saved.some(c => !c.closed) && closures?.length) {
    const labels = {tangent:'Tangent', closest:'Closest boundary', parallel:'Parallel', join:'Join the ends'};
    rows.push('<label>Extension method <select data-chain-closure>' + closures.map(key =>
      '<option value="'+ h(key) +'"' + ((targets.openClosure ?? closures[0]) === key ? ' selected' : '') + '>' + h(labels[key] ?? key) + '</option>').join('')+'</select></label>');
  }
  if (inline && (!draft || draft.paused)) {
    // The switch above starts picking.
  } else if (!draft) {
    if (kinds?.length) rows.push('<div class="acts"><button type="button" class="btn" data-action="chain-start">'+(kinds.includes('closed') ? 'Pick a loop' : 'Pick a chain')+'</button></div>');
  } else if (draft.paused) {
    rows.push('<div class="acts">'+action('resume','Resume chain edit')+action('cancel','Discard draft')+'</div>');
  } else {
    const modes = [['loop','Loop'],['manual','Chain'],['range','Edge range']].filter(([mode]) => mode !== 'loop' || kinds?.includes('closed'));
    const modesHtml = modes.map(([key,label]) => action('pick-style',label,'data-value="'+key+'" aria-pressed="'+(draft.mode === key)+'"')).join('');
    const path = draft.path;
    const valid = path && !draft.saving && !draft.invalid && kinds?.includes(path.closed ? 'closed' : 'open');
    if (!inline) rows.push('<div class="acts chain-modes">'+modesHtml+'</div>');
    if (draft.message && !inline) rows.push('<p class="note'+(draft.invalid ? ' warn' : '')+'" role="status">'+h(draft.message)+'</p>');
    else if (draft.mode === 'loop' && !path && !inline) rows.push('<p class="note" role="status">'+(draft.saving ? 'Saving loop…' : 'Click a floor or a rim edge.')+'</p>');
    // Inline, the draft's state and actions live in the picking chip.
    if (path && !inline) rows.push('<div class="chain-draft">'+h(draft.join && !path.closed ? 'Closed by a line · ' + count(path) : describe(path))+'</div>');
    // An open chain closes by a line between its ends, where the toolpath can take that.
    if (path && !path.closed && closures?.includes('join') && !inline) rows.push('<div class="acts">'+action('join', draft.join ? 'Leave open' : 'Close', 'aria-pressed="'+Boolean(draft.join)+'"')+'</div>');
    if (extensions && path && !path.closed) {
      rows.push('<div class="fields">' + [['startExtension','Start extension'],['endExtension','End extension']].map(([key,label]) =>
        '<label>'+label+' (mm)<input type="number" min="0" step="any" data-chain-extension="'+key+'" value="'+h(path[key] ?? 0)+'"></label>').join('')+'</div>');
    }
    if (draft.ranges?.length > 1) rows.push(action('arc','Use other arc'));
    if (path && !inline && !draft.join && !kinds?.includes(path.closed ? 'closed' : 'open')) rows.push('<p class="note warn">'+h(path.closed ? 'Needs an open chain' : 'Needs a closed loop')+'</p>');
    const add = draft.mode === 'loop' && draft.index == null ? '' : action('apply', draft.index == null ? 'Add chain' : 'Save chain',valid ? '' : 'disabled');
    if (add && !inline) rows.push('<div class="acts">'+add+action('cancel','Cancel')+'</div>');
  }
  const controls = '<fieldset class="chain-controls"'+(draft?.saving ? ' disabled' : '')+'>'+rows.join('')+'</fieldset>';
  const fromFeature = saved.length && !link && !targets?.chains?.length && !targets?.edges?.length && hasChainSource(targets);
  // In the Cut list a feature's own loops are the feature's chip.
  if (inline) return fromFeature || !rows.length ? '' : '<div class="chain-editor inline">'+controls+'</div>';
  if (fromFeature) {
    const loops = saved.filter(chain => chain.closed).length;
    const open = saved.length - loops;
    const counts = [loops && (loops === 1 ? '1 loop' : loops + ' loops'),
      open && (open === 1 ? '1 open chain' : open + ' open chains')].filter(Boolean);
    return '<details class="sec chain-editor" data-id="chains-'+h(opId)+'"'+(draft ? ' open' : '')+'>'+
      '<summary>Edge chains · '+counts.join(', ')+'</summary>'+controls+'</details>';
  }
  return '<section class="sec chain-editor"><span class="label">Edge chains</span>'+controls+'</section>';
}
