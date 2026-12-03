// A toolpath option: one button that adds a toolpath of a kind, aimed at
// the selection. Used by the selection pane's suggestions.
import { h } from '../format.js';

export const OPTION_ICON = '<svg viewBox="0 0 34 34" aria-hidden="true"><circle cx="17" cy="17" r="10"/><path d="M17 7v20M7 17h20" stroke-dasharray="2 3"/></svg>';

export function optionButton(p) {
  return `<button class="opt" data-pick="add" data-id="${h(p.id)}" ${p.available ? '' : `disabled title="${h(p.why)}"`}>
    ${OPTION_ICON}<span><b>${h(p.label)}${p.score >= 100 ? '<em>SUGGESTED</em>' : ''}</b><small>${h(p.available ? p.hint ?? '' : p.why)}</small></span></button>`;
}

// The settings pane for a selection made on the part with nothing open:
// what is picked, which toolpaths already cut it, and the planner's
// suggestions for it, best first. Replaces the old pop-out feature card.
export function selectionHtml({picked, by, options, checking}) {
  let out = `<div class="sec cuts live"><span class="label">Selected</span><div class="chips">${picked.map(({id, name}) =>
    `<span class="chip" data-ids="${h(id)}"><button data-feature="${h(id)}">${h(name)}</button><button class="x" data-unpick="${h(id)}" aria-label="Take ${h(name)} out" title="Take it out">×</button></span>`).join('')}</div>
    <p class="note">Shift-click adds more. Esc clears.</p></div>`;
  if (by.length) {
    out += `<div class="sec"><span class="label">Machined by</span><div class="stack">${by.map((op) => `<button class="opt" data-pick="go" data-op="${h(op.id)}">
      <span class="n">${h(op.n)}</span><span><b>${h(op.name)}</b><small>${h(op.toolDescription ?? '')}</small></span></button>`).join('')}</div></div>`;
  }
  const suggested = options.filter((o) => o.available && o.score > 0);
  const fits = options.filter((o) => o.available && !(o.score > 0));
  const unfit = options.filter((o) => !o.available);
  out += `<div class="sec"><span class="label">${by.length ? 'Add a toolpath' : 'Not machined yet · add a toolpath'}</span><div class="stack">${suggested.map(optionButton).join('')}</div>`;
  if (fits.length) out += `<details data-id="fits"${suggested.length ? '' : ' open'}><summary>${suggested.length ? 'Other toolpaths' : 'Choose a toolpath'}</summary><div class="stack">${fits.map(optionButton).join('')}</div></details>`;
  if (unfit.length && !checking) out += `<details data-id="unfit"><summary>Won't fit (${unfit.length})</summary><div class="stack">${unfit.map(optionButton).join('')}</div></details>`;
  out += `<p class="note">${checking ? 'Checking which toolpaths fit…' : 'Adding plans it right away. Undo takes it back.'}</p></div>`;
  return out;
}
