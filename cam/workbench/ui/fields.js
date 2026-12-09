// One control per field, drawn from its schema. A field with a widget uses
// that widget; every other field renders from its type.
import { h, num } from '../format.js';

// Until the spec ships `widget`, panel and compound fields name their control
// by their native value type (tool, boundary, height, avoid, containment).
export function widgetOf(field) {
  if (field.widget) return field.widget;
  if ((field.type === 'panel' || field.type === 'compound') && field.native) return field.native;
  return null;
}

export function stateOf(raw) {
  if (raw && typeof raw === 'object' && !Array.isArray(raw) && ('value' in raw || 'source' in raw)) return raw;
  return {value:raw};
}

function options(field, manifest, current) {
  // A copy: the current value added below must not stay in the manifest's own list.
  const list = field.library ? manifest.library(field.library).map((r) => ({value:r.id, label:r.name})) : [...(field.choices ?? [])];
  if (current != null && current !== '' && !list.some((o) => o.value === current)) list.unshift({value:current, label:String(current)});
  return list;
}

// A spec visibility predicate over sibling values: {key, equals}, {key, in},
// {key, truthy} or {all:[...]}.
export function matchesVisibility(predicate, valueFor) {
  if (!predicate) return true;
  if (predicate.all) return predicate.all.every((term) => matchesVisibility(term, valueFor));
  const value = valueFor(predicate.key);
  if ('equals' in predicate) return value === predicate.equals;
  if ('in' in predicate) return [predicate.in].flat().includes(value);
  return predicate.truthy === true && Boolean(value);
}

// The fields whose visibility predicates hold for these values.
export function shownFields(fields, values, ctx) {
  const valueFor = (key) => key in values ? stateOf(values[key]).value : ctx.context?.[key];
  return fields.filter((f) => matchesVisibility(f.visibleWhen, valueFor));
}

export const CROSSHAIR = '<svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true"><circle cx="8" cy="8" r="5"/><path d="M8 0v4M8 12v4M0 8h4M12 8h4"/></svg>';

const PICKS = {edgeAngle:'Pick an edge on the part', faceSlope:'Pick a face on the part', startPoint:'Pick the start point on an edge of the part',
  faceRadius:'Pick a round face on the part', faceDiameter:'Pick a round face on the part', chamferFace:'Pick a chamfer face on the part',
  depthBelow:'Pick an edge or face as deep as the cut', reachPoint:'Pick the deepest face the tool reaches (Alt: the point)'};

// A value kept linked to a pick reads as what was picked.
function linkedText(value) {
  if (!value || typeof value !== 'object') return null;
  if (value.edge != null && value.at != null) return `${String(value.edge).replace('edge-', 'Edge ')}, ${Math.round(value.at * 100)}% along`;
  if (value.face != null) return String(value.face).replace('face-', 'Face ');
  if (Array.isArray(value.point)) return `Point ${value.point.map((v) => num(v, 2)).join(', ')}`;
  return null;
}

// The button that reads a field's value off the part.
function pickButton(field, ctx) {
  const on = ctx.valuePick === field.key;
  return `<button class="btn pick${on ? ' on' : ''}" data-action="value-pick" data-key="${h(on ? '' : field.key)}"
    data-pick="${h(field.pick)}" title="${PICKS[field.pick]}" aria-label="${PICKS[field.pick]}">${CROSSHAIR}</button>`;
}

export function renderFields(fields, values, ctx) {
  const shown = shownFields(fields, values, ctx);
  return shown.map((f) => renderField(f, stateOf(values[f.key]), ctx)).join('');
}

export function renderField(field, state, ctx) {
  const id = `f-${ctx.scope}-${field.key}`;
  const value = state.value;
  const editable = field.editable !== false && !ctx.readOnly;
  const unit = field.unit || state.unit || '';
  const override = state.source === 'override';
  const invalid = state.valid === false;
  const widget = widgetOf(field);
  // A menu whose labels would be cut off at half width takes the full row.
  const longChoice = field.type === 'choice' && (field.choices ?? []).some((o) => (o.label?.length ?? 0) > 16);
  const cls = ['fld', field.wide || widget || longChoice || field.type === 'compound' || field.type === 'text' && (value?.length ?? 0) > 18 ? 'wide' : '',
    override ? 'override' : '', invalid ? 'invalid' : ''].filter(Boolean).join(' ');
  let control;
  if (widget && ctx.widgets?.[widget]) control = ctx.widgets[widget](field, state, {id, editable});
  else if (field.type === 'bool') {
    return `<div class="${cls} wide"><label class="check"><input type="checkbox" id="${id}" data-field="${h(field.key)}" ${value ? 'checked' : ''} ${editable ? '' : 'disabled'}> ${h(field.label)}</label>${extras(field, state, unit)}</div>`;
  } else if (field.type === 'choice' || field.library) {
    const list = options(field, ctx.manifest, value);
    // Choices the server says the job cannot use stay visible, marked and off.
    const off = state.unsupported ?? {};
    // With nothing else this job can use, the choice is a fact, not a menu.
    const others = list.filter((o) => o.value !== value);
    if (others.length && others.every((o) => off[o.value])) {
      const shown = list.find((o) => o.value === value)?.label ?? String(value ?? '');
      return `<div class="${cls}"><label>${h(field.label)}</label><p class="ro" id="${id}" title="${h(off[others[0].value])}">${h(shown)}</p></div>`;
    }
    control = `<select id="${id}" data-field="${h(field.key)}" ${editable ? '' : 'disabled'}>${list.map((o) =>
      `<option value="${h(o.value)}" ${o.value === value ? 'selected' : ''} ${off[o.value] && o.value !== value ? 'disabled' : ''}
        ${off[o.value] ? `title="${h(off[o.value])}"` : ''}>${h(o.label)}${off[o.value] ? ' · not supported' : ''}</option>`).join('')}</select>`;
  } else if (field.type === 'number') {
    // A length linked to a pick (a depth or reach) reads as the pick.
    const shown = value == null ? '' : linkedText(value) ?? num(value, 3);
    const placeholder = state.calc != null ? num(state.calc, 3) : field.default != null ? num(field.default, 3) : '';
    // The plan's own value reads "auto" in the box; one you set carries ↺ to hand it back.
    const back = override && editable ? `<button class="ureset" data-reset="${h(field.key)}" title="Back to ${h(state.calc != null ? num(state.calc, 3) : 'the plan')}" aria-label="Hand back to the plan">↺</button>` : '';
    const tail = [unit, !override && state.calc != null ? 'auto' : ''].filter(Boolean).join(' · ');
    control = `<div class="box${tail ? ' unit' : ''}"><input type="text" inputmode="decimal" id="${id}" data-field="${h(field.key)}"
      value="${h(shown)}" placeholder="${h(placeholder)}" ${editable ? '' : 'disabled'}>${tail ? `<span class="u">${h(tail)}</span>` : ''}</div>${back}`;
    // An angle can be read off an edge picked on the part, a slope off a face.
    if (PICKS[field.pick] && editable) control = `<div class="pickrow">${control}${pickButton(field, ctx)}</div>`;
  } else if (!editable && field.type === 'text') {
    // Read-only words read as words, not as a greyed-out box.
    control = `<p class="ro" id="${id}">${h(value ?? '')}</p>`;
  } else {
    // A place picked along an edge reads as words; typing over it gives a new value.
    const text = value == null ? '' : linkedText(value) ?? (typeof value === 'object' ? JSON.stringify(value) : String(value));
    control = `<input type="text" id="${id}" data-field="${h(field.key)}" data-kind="${field.type === 'compound' ? 'json' : 'text'}"
      value="${h(text)}" ${editable ? '' : 'disabled'}>`;
    // A start point can be picked on an edge of the part.
    if (PICKS[field.pick] && editable) control = `<div class="pickrow">${control}${pickButton(field, ctx)}</div>`;
  }
  return `<div class="${cls}"><label for="${id}" title="${h(field.hint ?? field.label)}">${h(field.label)}${field.scope === 'job' && ctx.setupScoped ? ' <span class="note">· all setups</span>' : ''}</label>${control}${extras(field, state, unit)}</div>`;
}

function extras(field, state, unit) {
  // A field's hint is its label's tooltip, not text in the pane.
  let out = '';
  const off = state.unsupported?.[state.value];
  if (off) out += `<div class="msg">${h(off)}. Choose a supported option.</div>`;
  if (state.valid === false) {
    out += `<div class="msg">${h(state.message || 'This value is not valid.')}${state.suggested != null
      ? ` <button class="link" data-suggest="${h(field.key)}" data-value="${h(state.suggested)}">Use ${h(num(state.suggested,3))}</button>` : ''}</div>`;
  }
  // A value you set hands back to the plan from the corner of its label, so
  // setting one never pushes the fields below it down.
  if (state.source === 'override' && !(field.type === 'number' && !widgetOf(field))) {
    const back = state.calc != null ? `Back to ${num(state.calc, 3)}${unit ? ' ' + unit : ''}` : 'Back to the plan';
    out += `<button class="ureset" data-reset="${h(field.key)}" title="${h(back)}" aria-label="${h(back)}">↺</button>`;
  }
  return out;
}

// Reads a control back into a typed value for its field.
export function readField(field, element) {
  if (element.type === 'checkbox') return element.checked;
  const raw = element.value.trim();
  if (field.type === 'number') {
    if (raw === '') return {source:'calc'};
    const n = Number(raw.replace(',', '.'));
    return Number.isFinite(n) ? n : raw;
  }
  if (element.dataset.kind === 'json') {
    if (raw === '') return null;
    try { return JSON.parse(raw); } catch { return raw; }
  }
  return raw;
}
