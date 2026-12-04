// The right pane: settings for whatever is selected, drawn from the manifest
// schema of its kind. Toolpaths, stock, workholding, machine and setups all
// use this one component.
import { $, clock, get, h, num, sentence, template } from '../format.js';
import { readField, renderFields, stateOf, widgetOf } from './fields.js';
import { compound, partsOf } from './compound.js';
import { itemsHtml } from './items.js';

const words = (key) => sentence(key.replace(/([a-z])([A-Z])/g, '$1 $2').toLowerCase());

export class Inspector {
  constructor(pane, {onEdit, onAction, onFeature}) {
    this.pane = pane;
    this.body = $('#rbody', pane);
    this.onEdit = onEdit;
    this.onAction = onAction;
    this.onFeature = onFeature;
    this.fields = new Map();
    this.drafts = new Map();
    this.body.addEventListener('change', (e) => {
      if (e.target.dataset.part != null) return this.compound(e.target.closest('[data-compound]'));
      if (e.target.id === 'opkind') return this.onAction(this.target, 'change-kind', {kind:e.target.value});
      const key = e.target.dataset.field;
      if (!key || !this.fields.has(key)) return;
      this.onEdit(this.targetOf(key), this.fields.get(key), readField(this.fields.get(key), e.target));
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
      if (!b) return;
      if (b.dataset.cmpOp) this.compound(b.closest('[data-compound]'), b.dataset.cmpOp);
      else if (b.dataset.reset) this.onEdit(this.targetOf(b.dataset.reset), this.fields.get(b.dataset.reset), {source:'calc'}, true);
      else if (b.dataset.suggest) this.onEdit(this.target, this.fields.get(b.dataset.suggest), Number(b.dataset.value));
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
  }

  open() {
    this.pane.classList.remove('shut','fold');
    $('#rfold').setAttribute('aria-expanded','true');
  }

  close() { this.pane.classList.add('shut'); this.target = null; }

  title(text, time) {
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
    for (const id of open) this.body.querySelector(`details[data-id="${id}"]`)?.setAttribute('open','');
    this.body.scrollTop = scroll;
    if (focused) this.body.querySelector(`[data-field="${focused}"]`)?.focus({preventScroll:true});
  }

  showOp(ctx, op) {
    const {manifest, job, features} = ctx;
    if (this.target?.id !== op.id) this.drafts.clear();
    this.ctx = ctx;
    this.target = {type:'toolpath', id:op.id, op};
    this.routes = null;
    this.title(op.name, op.playbackTime ?? op.time);
    const kind = manifest.kind(op.kind);
    const fields = manifest.fields(op.kind);
    this.fields = new Map(fields.map((f) => [f.key, f]));
    const values = {...op.params, toolId:{value:op.toolId, source:op.toolSource === 'override' ? 'override' : op.toolSource}};
    const bounds = job.setups?.find((s) => s.ops?.some((o) => o.id === op.id))?.partBounds;
    this.bounds = bounds;
    const widgets = {tool:(f, s, o) => toolSelect(job, s, o)};
    for (const [name, control] of Object.entries(compound)) {
      widgets[name] = (f, s, o) => {
        const d = this.drafts.get(`${op.id}:${f.key}`);
        return control.render(f, s, {...o, draft:d?.parts, error:d?.error, ctx:{bounds, live:ctx.live, liveSlot:ctx.liveSlot, readouts:op.readouts, kind}});
      };
    }
    const fctx = {scope:op.id, manifest, widgets, context:{kind:op.kind}};
    const tiers = (list) => fields.filter((f) => list.includes(f.tier) && (f.editable || stateOf(values[f.key]).value != null));
    let out = '';
    const {available, why} = manifest.availability(op.kind);
    if (!available) out += `<div class="sec"><p class="note warn">${h(kind?.name ?? op.kind)} can't be planned here: ${h(why)}</p></div>`;
    if (op.enabled === false) out += `<div class="sec"><p class="note">This toolpath is switched off.</p></div>`;
    if (op.refusal && op.enabled !== false) {
      const r = op.refusal;
      out += `<div class="sec"><p class="note warn"><b>${h(r.title)}</b><br>${h(r.detail ?? op.reason ?? '')}</p>
        ${r.actions?.length ? `<div class="acts">${r.actions.map((a, i) => a.patch
          ? `<button class="btn" data-action="patch" data-index="${i}">${h(a.label)}</button>` : '').join('')}</div>` : ''}</div>`;
    } else if (op.reason && op.enabled !== false && op.status !== 'generated') {
      out += `<div class="sec"><p class="note warn">${h(op.reason)}</p></div>`;
    }
    out += kindPicker(manifest, op);
    // What it cuts is the live field: clicks on the part add to it or take
    // away from it while this toolpath is open.
    const cuts = cutChips(manifest, features, op);
    const t = kind?.schema?.targets;
    const needs = !cuts && t && (t.minCount > 0 || t.picksTargetFaces);
    const what = t?.faces?.length && !t?.featureKinds?.length ? 'faces' : t?.edges?.length && !t?.featureKinds?.length ? 'edges' : 'features';
    // At most one quiet way to grow it, from what recognition found.
    const grow = !ctx.live && ctx.grow ? `<div class="acts"><button class="btn quiet" data-action="grow">${h(ctx.grow.text)}</button></div>` : '';
    out += `<div class="sec cuts${ctx.live ? '' : ' live'}"><span class="label">Cuts</span>${cuts ? `<div class="chips">${cuts}</div>` : ''}${grow}
      ${ctx.live ? '<div class="acts"><button class="btn quiet" data-action="live-field" data-key="">Pick what it cuts</button></div>'
        : `<p class="note${needs ? ' warn' : ''}">${cuts ? `Click ${what} on the part to add them, or a picked one to take it away. Tab picks a bigger or smaller piece.`
        : needs ? `Click the ${what} it should cut on the part.` : `Whatever the plan needs. Click ${what} on the part to aim it.`}</p>`}</div>`;
    // Where the plan stopped short of what the settings ask for, and why.
    const stops = op.readouts?.limitNotes ?? [];
    if (stops.length) out += `<div class="sec">${stops.map((n) => `<p class="note warn">${h(n)}</p>`).join('')}</div>`;
    // On a machine that turns the part, what it cuts can be divided among
    // the fewest fixed rotary positions that reach it.
    if (cuts && job.rotaryAxes?.length && indexes(kind)) {
      out += `<div class="sec"><span class="label">Rotary</span><p class="note">Turn the part to reach what it cuts: one toolpath per rotary position, visited in the order with the least turning.</p>
        <div class="acts"><button class="btn quiet" data-action="auto-index">Choose rotary positions</button></div></div>`;
    }
    const lead = tiers(['panel']).filter((f) => widgetOf(f) === 'tool');
    if (lead.length) out += `<div class="sec"><span class="label">Tool</span><div class="fields">${renderFields(lead, values, fctx)}</div>
      <div class="acts"><button class="btn quiet" data-action="shop-tool" title="Change its size, stickout and holder">Edit this tool in the Shop</button></div></div>`;
    const essential = tiers(['essential']);
    if (essential.length) out += `<div class="sec"><div class="fields">${renderFields(essential, values, fctx)}</div></div>`;
    const more = tiers(['standard','advanced']);
    if (more.length) out += `<div class="sec"><details data-id="more"><summary>More settings</summary><div class="fields">${renderFields(more, values, fctx)}</div></details></div>`;
    // Heights get their own section, named the way Fusion names it.
    const heightFields = tiers(['panel']).filter((f) => compound[widgetOf(f)] === compound.heights);
    if (heightFields.length) {
      out += `<div class="sec"><details data-id="height-settings"><summary>Heights</summary><div class="fields">${renderFields(heightFields, values, fctx)}</div></details></div>`;
    }
    const hasBoundary = fields.some((f) => widgetOf(f) === 'boundary' && f.editable);
    const limits = tiers(['panel']).filter((f) => !lead.includes(f) && !heightFields.includes(f) &&
      !(widgetOf(f) === 'containment' && hasBoundary && stateOf(values[f.key]).value == null));
    if (limits.length) out += `<div class="sec"><details data-id="limits"><summary>Cutting area and limits</summary><div class="fields">${renderFields(limits, values, fctx)}</div></details></div>`;
    const readouts = Object.entries(op.readouts ?? {}).filter(([k, v]) => typeof v === 'number' && !k.endsWith('Unit'));
    const notes = [...(op.calculationNotes ?? []), ...(op.readouts?.fixtureNote ? [op.readouts.fixtureNote] : []),
      ...(op.readouts?.operationNotes ?? []).filter((n) => !stops.includes(n))];
    if (readouts.length || notes.length) {
      out += `<div class="sec"><details data-id="why"><summary>Cutting data and notes</summary><div class="stack">
        ${readouts.map(([k, v]) => `<div class="kv"><span>${h(words(k))}</span><span class="num">${h(num(v,2))}${op.readouts[k+'Unit'] ? ' '+h(op.readouts[k+'Unit']) : ''}</span></div>`).join('')}
        ${notes.map((n) => `<p class="note">${h(n)}</p>`).join('')}</div></details></div>`;
    }
    out += `<div class="sec"><div class="acts">
      <button class="btn" data-action="toggle">${op.enabled === false ? 'Switch on' : 'Switch off'}</button>
      <button class="btn" data-action="duplicate">Duplicate</button>
      <button class="btn danger" data-action="delete">Delete</button></div></div>`;
    this.render(out);
    this.open();
  }

  showEntity(ctx, entity) {
    const {manifest} = ctx;
    this.target = {type:entity.type, id:entity.id, entity};
    this.routes = null;
    this.title(entity.label + (entity.type === 'setup' ? ` · ${entity.record.name}` : ''));
    // A setup may accept only some of its own settings (the server lists them).
    const {settable, settableReasons} = entity.record;
    const fields = manifest.entity(entity.type).fields.map((f) => {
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
    const essential = loose.filter((f) => f.tier !== 'standard');
    const more = loose.filter((f) => f.tier === 'standard');
    if (essential.length) out += `<div class="sec"><div class="fields">${renderFields(essential, values, fctx)}</div></div>`;
    if (more.length) out += `<div class="sec"><details data-id="more"><summary>More settings</summary><div class="fields">${renderFields(more, values, fctx)}</div></details></div>`;
    if (entity.type === 'setup') out += setupActions(ctx, entity);
    if (ctx.proposals?.length) {
      out += `<div class="sec sugg"><details data-id="sugg" open><summary>${ctx.proposals.length} suggestion${ctx.proposals.length > 1 ? 's' : ''}</summary>
        ${ctx.proposals.map((p, i) => `<button class="opt" data-action="proposal" data-index="${i}">${icon()}<span><b>${h(p.label)}</b><small>${h(p.summary ?? '')}</small></span></button>`).join('')}</details></div>`;
    }
    this.render(out);
    this.open();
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

// Whether the app plans this kind at a fixed rotary index away from the setup's axis.
const indexes = (kind) => kind?.schema?.app_supported?.some((c) => c.chart === 'tilted' && c.axis === 'fixed');

const icon = () => '<svg viewBox="0 0 34 34" aria-hidden="true"><rect x="8" y="11" width="18" height="13" rx="1.5" stroke-dasharray="3 3"/></svg>';

// The kind of toolpath, changeable in place: by family where the manifest
// gives one, with the kinds that can't be planned here shown but disabled.
function kindPicker(manifest, op) {
  const groups = new Map();
  for (const k of manifest.kinds.values()) {
    const family = k.family ?? k.schema?.family ?? '';
    if (!groups.has(family)) groups.set(family, []);
    groups.get(family).push(k);
  }
  const option = (k) => {
    const {available, why} = manifest.availability(k.id);
    return `<option value="${h(k.id)}"${k.id === op.kind ? ' selected' : ''}${available || k.id === op.kind ? '' : ` disabled title="${h(why)}"`}>${h(k.name)}</option>`;
  };
  const list = [...groups].map(([family, kinds]) => family ? `<optgroup label="${h(family)}">${kinds.map(option).join('')}</optgroup>` : kinds.map(option).join('')).join('');
  return `<div class="sec"><div class="fields"><div class="fld wide"><label for="opkind">Toolpath</label><div class="box"><select id="opkind" title="Change the kind of toolpath. What it cuts, its tool and matching settings carry over.">${list}</select></div></div></div></div>`;
}

function toolSelect(job, state, {id, editable}) {
  const tools = job.toolLibrary ?? [];
  const current = state.value;
  return `<select id="${id}" data-field="toolId" ${editable ? '' : 'disabled'}>${tools.map((t) =>
    `<option value="${h(t.id)}" ${t.id === current ? 'selected' : ''}>T${h(t.number)} · ${h(t.description ?? t.name)}</option>`).join('')}</select>`;
}

export function featureLabel(manifest, feature) {
  const kind = manifest.feature(feature.kind);
  return {name:feature.name || kind.label, dims:template(kind.dimensions, feature)};
}

function cutChips(manifest, features, op) {
  if (!features) return '';
  const byId = new Map(features.map((f) => [f.id, f]));
  const faceOwner = new Map();
  for (const f of features) if (manifest.feature(f.kind).address === 'faces') for (const face of f.faces ?? []) faceOwner.set(String(face), f);
  const picked = [
    ...(op.targets?.features ?? []).map((id) => byId.get(id)),
    ...(op.targets?.edges ?? []).map((id) => byId.get(id)),
    ...(op.targets?.faces ?? []).map((face) => faceOwner.get(String(face))),
  ].filter(Boolean);
  const seen = new Map();
  for (const f of new Set(picked)) {
    const {name} = featureLabel(manifest, f);
    if (!seen.has(name)) seen.set(name, []);
    seen.get(name).push(f.id);
  }
  return [...seen].slice(0, 12).map(([name, ids]) =>
    `<span class="chip" data-ids="${h(ids.join(' '))}"><button data-feature="${h(ids[0])}">${h(name)}${ids.length > 1 ? ` ×${ids.length}` : ''}</button><button class="x" data-action="untarget" data-ids="${h(ids.join(' '))}" aria-label="Stop cutting ${h(name)}" title="Stop cutting ${h(name)}">×</button></span>`).join('');
}
