// The left pane: job-level rows (stock, machine), then each setup with its
// own workholding row and its toolpaths. Setups collapse.
import { $, clock, h } from '../format.js';

export class Tree {
  constructor(pane, {onSelect, onSetup, onReorder, onAdd}) {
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
      // "Add toolpath" opens the kinds this setup can take, under its toolpaths.
      const add = e.target.closest('[data-addop]');
      if (add) {
        this.adding = this.adding === add.dataset.addop ? null : add.dataset.addop;
        onSetup?.(add.dataset.addop);
        this.render(...this.last);
        if (this.adding) this.list.querySelector('.addlist')?.scrollIntoView({block:'nearest'});
        return;
      }
      const kind = e.target.closest('[data-addkind]');
      if (kind) {
        const setup = this.adding;
        this.adding = null;
        this.render(...this.last);
        onAdd?.(setup, kind.dataset.addkind);
        return;
      }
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
        if (!fold) onSelect(`setup:${id}`, 'setup');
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

  // Closes the "Add toolpath" list; true when it was open.
  closeAdd() {
    if (!this.adding) return false;
    this.adding = null;
    if (this.last) this.render(...this.last);
    return true;
  }

  render(doc, opts) {
    this.last = [doc, opts];
    const {selected, current, done, total, kinds = []} = opts;
    const ent = (e, amber) => `<button class="ent${selected === e.id ? ' on' : ''}" data-select="${h(e.id)}" data-type="${h(e.type)}">
      <i${amber ? ' class="amber"' : ''}></i><span class="fade"><b>${h(e.label)}</b><small>${h(e.summary || '')}</small></span></button>`;
    let out = ent(doc.stock, true) + ent(doc.machine);
    this.orders = new Map(doc.setups.map((s) => [s.id, s.ops.map((op) => op.id)]));
    for (const setup of doc.setups) {
      const shut = this.shut.has(setup.id);
      out += `<button class="setup${selected === setup.entity.id ? ' on' : ''}" data-setup="${h(setup.id)}" aria-expanded="${!shut}">
        <span class="sq">S${setup.index+1}</span><span class="label t fade">Setup ${setup.index+1} · ${h(setup.name)}</span>
        <span class="num fade">${clock(setup.time)}</span>
        <span class="chev fade" title="Fold"><svg viewBox="0 0 12 12" aria-hidden="true"><path d="M4.5 2.5 8 6l-3.5 3.5"/></svg></span></button>
        <div class="kids${shut ? ' shut' : ''}"><div>${ent(setup.fixture)}${setup.ops.map((op) => opRow(op, {selected, current, done})).join('')}${addRow(setup, this.adding === setup.id, kinds)}</div></div>`;
    }
    this.list.innerHTML = out;
    $('#total').textContent = total ? clock(total) : '';
    // Follow the playhead only when the current row changes, so a re-render
    // never pulls the job rows out of view under the reader.
    const on = current ?? selected;
    if (on !== this.followed) {
      this.followed = on;
      this.list.querySelector('.op.on')?.scrollIntoView({block:'nearest'});
    }
  }
}

function opRow(op, {selected, current, done}) {
  const off = op.enabled === false;
  const refused = !off && (op.refusal || op.status === 'refused' || op.status === 'unavailable');
  const cls = ['op', current === op.id || selected === op.id ? 'on' : '', done.has(op.id) ? 'done' : '', off ? 'off' : '', refused ? 'warn' : ''];
  const time = op.playbackTime ?? (op.time > 0 ? op.time : null);
  const sub = refused ? `<small class="why">${h(op.refusal?.title ?? op.reason ?? 'No toolpath')}</small>`
    : `<small>${op.toolNumber != null ? `T${h(op.toolNumber)} · ` : ''}${h(op.toolDescription ?? '')}</small>`;
  return `<button class="${cls.filter(Boolean).join(' ')}" data-select="${h(op.id)}" data-type="toolpath" aria-current="${current === op.id}" draggable="true" title="Drag to change the order">
    <span class="n">${h(op.n)}</span><span class="fade" style="min-width:0"><b>${h(op.name)}${op.isNew ? '<span class="new">NEW</span>' : ''}</b>${sub}</span>
    <span class="num fade">${off ? 'off' : time ? clock(time) : ''}</span></button>`;
}

// The last row of a setup: add a toolpath of any kind to this setup. Kinds
// that need something to cut start empty and ask for faces or features.
function addRow(setup, open, kinds) {
  const button = `<button class="addop${open ? ' on' : ''}" data-addop="${h(setup.id)}" aria-expanded="${open}" title="Add a toolpath to Setup ${setup.index+1}">
    <span class="plus"><svg viewBox="0 0 12 12" aria-hidden="true"><path d="M6 2v8M2 6h8"/></svg></span><span class="fade">Add toolpath</span></button>`;
  if (!open) return button;
  const groups = new Map();
  for (const k of kinds) {
    const g = k.family ?? '';
    if (!groups.has(g)) groups.set(g, []);
    groups.get(g).push(k);
  }
  const list = [...groups].map(([family, list]) => `${family ? `<div class="group">${h(family)}</div>` : ''}${list.map((k) =>
    `<button class="addkind" data-addkind="${h(k.id)}" ${k.available ? '' : `disabled title="${h(k.why)}"`}><b>${h(k.label)}</b>${k.available ? '' : `<small>${h(k.why)}</small>`}</button>`).join('')}`).join('');
  return `${button}<div class="addlist fade"><p class="note">Pick a toolpath, then choose what it cuts. Or click a feature on the part to add one that cuts it.</p>${list}</div>`;
}
