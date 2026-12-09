// The left pane's job list: each setup with its toolpaths, then a row that
// adds a setup. A setup row opens that setup; setups collapse.
import { $, clock, h } from '../format.js';
import { elapsed, rowText } from '../contracts/progress.js';
import { badgeHtml } from './adder.js';

export class Tree {
  constructor(pane, {onSelect, onSetup, onOpen, onReorder, onAdd, onAddSetup, onFocus}) {
    this.pane = pane;
    this.list = $('#tree', pane);
    this.shut = new Set();
    // Drag a toolpath within its setup to change the cutting order.
    let dragged = null;
    this.list.addEventListener('dragstart', (e) => {
      const row = e.target.closest('.op');
      if (!row) return;
      dragged = row;
      row.classList.add('dragging');
      e.dataTransfer.effectAllowed = 'move';
      e.dataTransfer.setData('text/plain', row.dataset.select);
    });
    this.list.addEventListener('dragover', (e) => {
      const row = e.target.closest('.op');
      if (!dragged || !row || row === dragged || row.parentElement !== dragged.parentElement) return;
      e.preventDefault();
      const r = row.getBoundingClientRect();
      const after = e.clientY > r.top + r.height/2;
      row.parentElement.insertBefore(dragged, after ? row.nextSibling : row);
    });
    this.list.addEventListener('dragend', () => {
      if (!dragged) return;
      const kids = dragged.parentElement;
      const order = [...kids.querySelectorAll('.op')].map((r) => r.dataset.select);
      const setup = kids.closest('.kids')?.previousElementSibling?.dataset.setup;
      dragged.classList.remove('dragging');
      dragged = null;
      if (setup && order.join() !== this.orders.get(setup)?.join()) onReorder?.(setup, order);
    });
    this.list.addEventListener('click', (e) => {
      // "Add toolpath" opens the add pane for that setup.
      const add = e.target.closest('[data-addop]');
      if (add) { onAdd?.(add.dataset.addop); return; }
      if (e.target.closest('[data-addsetup]')) { onAddSetup?.(); return; }
      // The lock works in one setup only, or back in the whole job.
      const lock = e.target.closest('[data-focus]');
      if (lock) { onFocus?.(lock.dataset.focus); return; }
      // The chevron folds a setup; the rest of its row opens the setup itself.
      const setup = e.target.closest('.setup');
      if (setup) {
        const id = setup.dataset.setup;
        const fold = e.target.closest('.chev');
        if (fold || !this.shut.has(id)) {
          if (fold) { if (this.shut.has(id)) this.shut.delete(id); else this.shut.add(id); }
        } else this.shut.delete(id);
        setup.setAttribute('aria-expanded', String(!this.shut.has(id)));
        setup.nextElementSibling.classList.toggle('shut', this.shut.has(id));
        if (!fold) onOpen?.(id);
        onSetup?.(id);
        return;
      }
      const row = e.target.closest('[data-select]');
      if (row) onSelect(row.dataset.select, row.dataset.type);
    });
    $('#lfold').addEventListener('click', () => {
      const folded = pane.classList.toggle('fold');
      $('#lfold').setAttribute('aria-expanded', String(!folded));
    });
  }

  render(doc, opts) {
    const {selected, current, done, total, setupTimes = new Map(), planning = null, focus = null, open = null, sub = () => '', canAdd = true, experimental = () => false, shown = null} = opts;
    let out = '';
    this.orders = new Map(doc.setups.map((s) => [s.id, s.ops.map((op) => op.id)]));
    for (const setup of doc.setups) {
      const shut = this.shut.has(setup.id);
      const mode = focus === setup.id ? ' focus' : focus ? ' away' : '';
      const lock = focus === setup.id ? `Work in the whole job again` : `Work in Setup ${setup.index+1} only`;
      out += `<button class="setup${open === setup.id ? ' on' : ''}${mode}" data-setup="${h(setup.id)}" aria-expanded="${!shut}">
        <span class="sq">S${setup.index+1}</span><span class="t fade"><b>Setup ${setup.index+1}</b><small>${h(sub(setup.id))}</small></span>
        <span class="num fade">${setupTimes.get(setup.id) ?? setup.time ? clock(setupTimes.get(setup.id) ?? setup.time) : ''}</span>
        <span class="lock fade" role="button" data-focus="${h(setup.id)}" title="${lock}" aria-label="${lock}" aria-pressed="${focus === setup.id}">${LOCK}</span>
        <span class="chev fade" title="Fold"><svg viewBox="0 0 12 12" aria-hidden="true"><path d="M4.5 2.5 8 6l-3.5 3.5"/></svg></span></button>
        <div class="kids${shut ? ' shut' : ''}"><div>${setup.ops.map((op) => opRow(shown ? shown(op) : op, {selected, current, done, plan:planning?.state.get(op.id), took:elapsed(planning), lab:experimental(op)})).join('')}${addRow(setup, selected === `add:${setup.id}`)}</div></div>`;
    }
    if (canAdd) out += `<button class="addsetup fade" data-addsetup><span class="plus"><svg viewBox="0 0 12 12" aria-hidden="true"><path d="M6 2v8M2 6h8"/></svg></span>Setup</button>`;
    this.list.innerHTML = out;
    $('#total').textContent = total ? clock(total) : '';
    // Follow the playhead only when the current row changes, so a re-render
    // never pulls the job rows out of view under the reader. Planning does
    // not move the list: its progress shows in place on each row.
    const on = current ?? selected;
    if (on !== this.followed) {
      this.followed = on;
      this.list.querySelector('.op.on')?.scrollIntoView({block:'nearest'});
    }
  }
}

const LOCK = '<svg viewBox="0 0 12 12" aria-hidden="true"><circle cx="6" cy="6" r="3.6"/><path d="M6 .8v2M6 9.2v2M.8 6h2M9.2 6h2"/></svg>';

function opRow(op, {selected, current, done, plan, took, lab}) {
  const off = op.enabled === false;
  if (plan && !off) return planRow(op, plan, selected === op.id, took);
  const refused = !off && (op.refusal || op.status === 'refused' || op.status === 'unavailable');
  const errors = off ? 0 : op.errors?.length ?? 0;
  const cls = ['op', lab ? 'exp' : '', current === op.id || selected === op.id ? 'on' : '', done.has(op.id) ? 'done' : '', off ? 'off' : '', refused ? 'warn' : '', errors ? 'err' : ''];
  const time = op.playbackTime ?? (op.time > 0 ? op.time : null);
  const sub = refused ? `<small class="why">${h(op.refusal?.title ?? op.reason ?? 'No toolpath')}</small>`
    : errors ? `<small class="why">${errors === 1 ? h(op.errors[0].text) : `${errors} collisions`}</small>`
    : op.warning && !off ? `<small class="why" title="${h(op.warning.text)}">${h(op.warning.text)}</small>`
    : `<small>${lab ? badgeHtml() : ''}${op.toolNumber != null ? `T${h(op.toolNumber)} · ` : ''}${h(op.toolDescription ?? '')}</small>`;
  return `<button class="${cls.filter(Boolean).join(' ')}" data-select="${h(op.id)}" data-type="toolpath" aria-current="${current === op.id}" draggable="true" title="Drag to change the order">
    <span class="n">${h(op.n)}</span><span class="fade" style="min-width:0"><b>${h(op.name)}${op.isNew ? '<span class="new">NEW</span>' : ''}</b>${sub}</span>
    <span class="num fade">${off ? 'off' : time ? clock(time) : ''}</span></button>`;
}

// The last row of a setup: add a toolpath to this setup.
function addRow(setup, on) {
  return `<button class="addop${on ? ' on' : ''}" data-addop="${h(setup.id)}" title="Add a toolpath to Setup ${setup.index+1}">
    <span class="plus"><svg viewBox="0 0 12 12" aria-hidden="true"><path d="M6 2v8M2 6h8"/></svg></span><span class="fade">Add toolpath to Setup ${setup.index+1}</span></button>`;
}

// A toolpath while the plan is being made: a spinning ring on the one being
// calculated, a check on the ones finished, the rest waiting their turn.
function planRow(op, plan, on, took) {
  const label = rowText(plan, plan === 'calc' ? took : '');
  return `<button class="op plan-${plan}${on ? ' on' : ''}" data-select="${h(op.id)}" data-type="toolpath" draggable="true">
    <span class="n">${plan === 'built' ? '<svg viewBox="0 0 12 12" aria-hidden="true"><path d="M2.5 6.4 5 8.8l4.5-5.3"/></svg>' : h(op.n)}</span>
    <span class="fade" style="min-width:0"><b>${h(op.name)}</b><small>${label}</small></span><span class="num fade"></span></button>`;
}
