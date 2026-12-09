// A toolpath's feeds as one aligned table under its cutter: the label, the
// number in a right-aligned box, the unit outside the box, and whether the
// plan chose it (a quiet "auto") or you did (↺ hands it back). The server
// says which fields belong here and in what order; a toolpath that has no
// ramp or plunge simply sends no such row.
import { h, num } from '../format.js';
import { readField, stateOf } from './fields.js';

export const inFeedTable = (field) => field.table === 'feeds';

export function feedTable(fields, values, {scope = '', readOnly = false} = {}) {
  if (!fields.length) return '';
  const rows = fields.map((field) => {
    const state = stateOf(values[field.key]);
    const set = state.source === 'override';
    const invalid = state.valid === false;
    const editable = field.editable !== false && !readOnly;
    const id = `f-${scope}-${field.key}`;
    const unit = field.unit || state.unit || '';
    const chip = set && editable
      ? `<button class="fchip set" data-reset="${h(field.key)}" title="Back to ${h(num(state.calc, 1))}${unit ? ` ${h(unit)}` : ''}" aria-label="Hand back to the plan">↺</button>`
      : `<span class="fchip">${set ? '' : 'auto'}</span>`;
    const message = invalid ? `<div class="msg">${h(state.message || 'This value is not valid.')}</div>` : '';
    return `<div class="frow${set ? ' set' : ''}${invalid ? ' invalid' : ''}">
      <label for="${h(id)}" title="${h(field.hint ?? field.label)}">${h(field.label)}</label>
      <input type="text" inputmode="decimal" id="${h(id)}" data-field="${h(field.key)}" value="${h(num(state.value, 1))}"
        placeholder="${h(num(state.calc, 1))}" ${editable ? '' : 'disabled'}>
      <span class="u">${h(unit)}</span>${chip}${message}</div>`;
  }).join('');
  return `<div class="ftable" role="group" aria-label="Feeds">${rows}</div>`;
}

// A typed share such as "50%" becomes mm/min: a share of the row the server
// names in shareOf (ramp and plunge take a share of cutting), or else of the
// row's own automatic value. It is then a plain number, shown as what it
// came to.
export function readFeed(field, element, params = {}) {
  const raw = element.value.trim();
  const share = /^(\d+(?:[.,]\d+)?)\s*%$/.exec(raw);
  if (!share) return readField(field, element);
  const pct = Number(share[1].replace(',', '.')) / 100;
  const own = stateOf(params[field.key]);
  const base = field.shareOf ? stateOf(params[field.shareOf]).value : own.calc ?? (own.source === 'override' ? null : own.value);
  if (!(base > 0) || !(pct > 0)) return raw;
  return Math.round(base * pct * 10) / 10;
}
