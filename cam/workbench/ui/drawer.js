// The tool library as a drawer over the left pane, opened from a toolpath's
// Tool step while the viewport stays live. Every tool is drawn to one scale,
// so a 3 mm and a 12 mm look different at a glance. Tools this job already
// uses come first, then the rest of the job's library, then the shop's.
// Choosing one is a finishing act: the drawer closes and the Tool step folds.
// When the plan says which tools fit the toolpath, the drawer opens on just
// those, best first; one chip shows the whole library.
import { h, num, scrollStrips, template } from '../format.js';
import { choicesOf, cutterPath, dims, holderPath } from './shop.js';

// Where a record sits in the drawer: used by a toolpath, in the job, or only
// kept in the shop.
const rank = (record, used) => used.has(record.id) ? 0 : record.mine ? 2 : 1;

// The tools that fit, in the plan's order (best first), with the one in use
// kept at the end when it is not among them.
export function fitting(records, fits, current) {
  const at = new Map(fits.map((id, i) => [id, i]));
  const out = records.filter((r) => at.has(r.id)).sort((a, b) => at.get(a.id) - at.get(b.id));
  const mine = records.find((r) => r.id === current && !at.has(r.id));
  return mine ? [...out, mine] : out;
}

// The toolpath's own tool types come first, in its order (a drill before an
// end mill for holes), then by where each sits.
export function rankTools(records, used, types = []) {
  const kind = (r) => types.includes(r.type) ? types.indexOf(r.type) : types.length;
  return records.map((r, i) => [r, i]).sort(([a, i], [b, j]) => kind(a) - kind(b) || rank(a, used) - rank(b, used) || i - j).map(([r]) => r);
}

// The fields a drawer offers as filter chips: the section's choice fields,
// with only the values its records carry.
export function chipFields(section, records) {
  const fields = section.groups.flatMap((g) => g.fields).filter((f) => f.type === 'choice');
  return fields.map((f) => ({key:f.key, label:f.label,
    choices:choicesOf(f, records).filter((c) => records.some((r) => r[f.key] === c.value))})).filter((f) => f.choices.length > 1);
}

// The words a record can be found by: its title, summary and every word it
// carries, split at spaces and punctuation. Bare numbers such as a tool's
// slot or flute count are left out, so "6" means the size named in the name.
function words(section, record) {
  const text = [template(section.title, record), template(section.summary, record),
    ...Object.values(record).filter((v) => typeof v === 'string')];
  return text.join(' ').toLowerCase().split(/[^a-z0-9.]+/).filter(Boolean);
}

// A record matches when every word of the query starts one of its words; a
// number matches only that number, so "6" finds 6 mm tools and not 60 mm ones.
export function matches(section, record, query, filters = {}, used = new Set()) {
  for (const [key, values] of Object.entries(filters)) {
    if (key === '' ? values.size && !used.has(record.id) : values.size && !values.has(record[key])) return false;
  }
  const mine = words(section, record);
  return query.toLowerCase().split(/[^a-z0-9.]+/).filter(Boolean).every((w) =>
    /^[\d.]+$/.test(w) ? mine.some((m) => m === w || Number(m) === Number(w)) : mine.some((m) => m.startsWith(w)));
}

// The rack: every tool at one scale, holders level at the gauge line.
export function rackHtml(records, current) {
  if (!records.length) return '';
  const all = records.map((r) => ({r, ...dims(r)}));
  const len = Math.max(...all.map((t) => t.hl + t.stick));
  const k = Math.min(1.4, 112/len);
  return all.map(({r, hd, hl, stick}) => {
    const w = Math.max(hd*k + 8, 26);
    return `<button data-dpick="${h(r.id)}" aria-pressed="${r.id === current}" aria-label="${h(r.name ?? r.id)}" style="width:${w.toFixed(0)}px">
      <svg viewBox="${(-w/2).toFixed(1)} -2 ${w.toFixed(1)} 118" aria-hidden="true">${holderPath(hd, hl, k)}${cutterPath(r, k, hl*k, (hl+stick)*k)}</svg>
      <b>${r.mine ? '·' : `T${h(r.number ?? '')}`}</b></button>`;
  }).join('');
}

export class ToolDrawer {
  constructor(el, {onUse, onNew, onShop, onClose}) {
    this.el = el;
    scrollStrips(el, '.drack');
    this.query = '';
    this.filters = {};
    this.on = {onUse, onNew, onShop, onClose};
    el.addEventListener('input', (e) => {
      if (e.target.id !== 'dsearch') return;
      this.query = e.target.value;
      this.render();
    });
    el.addEventListener('click', (e) => {
      const b = e.target.closest('button');
      if (!b) return;
      if (b.dataset.dpick) { this.current = b.dataset.dpick; this.render(); }
      else if (b.dataset.dfit != null) { this.fitOnly = !this.fitOnly; this.render(); }
      else if (b.dataset.dchip != null) this.toggle(b.dataset.dchip, b.dataset.value);
      else if (b.dataset.duse != null) this.use();
      else if (b.dataset.dnew != null) onNew();
      else if (b.dataset.dshop != null) onShop(this.record());
      else if (b.id === 'dclose') onClose();
    });
    el.addEventListener('dblclick', (e) => { if (e.target.closest('[data-dpick]')) this.use(); });
    el.addEventListener('keydown', (e) => {
      if (e.key === 'Escape') { e.stopPropagation(); onClose(); return; }
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { e.preventDefault(); this.move(e.key === 'ArrowDown' ? 1 : -1); return; }
      if (e.key === 'Enter' && !e.target.closest('button')) { e.preventDefault(); this.use(); }
      // Every other key goes to the job, not the viewport behind.
      e.stopPropagation();
    });
  }

  get open() { return !this.el.hidden; }

  // Opens for one toolpath: `source` gives the section, its records and the
  // tools the job uses, read again on every render so news shows at once.
  show(source, {current, label, types = []}) {
    this.source = source;
    this.fitOnly = Boolean(source().fits?.length);
    // Each toolpath opens on its own tools: without a fitting list, on the
    // tool types its kind takes; filters never carry over from another.
    this.filters = !this.fitOnly && types.length ? {type:new Set(types)} : {};
    this.types = types;
    this.query = '';
    this.current = current;
    this.chosen = current;
    this.label = label;
    this.el.hidden = false;
    this.render();
    this.el.querySelector('#dsearch')?.focus({preventScroll:true});
  }

  hide() { this.el.hidden = true; }

  refresh() { if (this.open) this.render(); }

  toggle(key, value) {
    const set = this.filters[key] ??= new Set();
    if (set.has(value)) set.delete(value); else set.add(value);
    this.render();
  }

  shown() {
    const {section, records, used, fits} = this.source();
    const found = records.filter((r) => matches(section, r, this.query, this.filters, used));
    // A search looks through the whole library: the short list is where it
    // opens, not a wall round what can be found.
    if (!this.fitOnly || !fits?.length || this.query.trim()) return rankTools(found, used, this.types);
    return fitting(found, fits, this.chosen);
  }

  record() { return this.source().records.find((r) => r.id === this.current); }

  move(step) {
    const list = this.shown();
    if (!list.length) return;
    const at = list.findIndex((r) => r.id === this.current);
    this.current = list[Math.max(0, Math.min(list.length - 1, at < 0 ? 0 : at + step))].id;
    this.render();
  }

  use() {
    const record = this.record();
    if (record && this.shown().includes(record)) this.on.onUse(record, record.id === this.chosen);
  }

  render() {
    const {section, records, used} = this.source();
    const list = this.shown();
    if (!list.some((r) => r.id === this.current)) this.current = list[0]?.id ?? this.current;
    const cur = list.find((r) => r.id === this.current);
    const chip = (key, value, label, on) => `<button class="chip${on ? ' lit' : ''}" data-dchip="${h(key)}" data-value="${h(value)}" aria-pressed="${on}">${h(label)}</button>`;
    const {fits} = this.source();
    // The chip keeps its place while the plan works out what fits, so the
    // chips after it never move under a click.
    const fitChip = `<button class="chip${this.fitOnly ? ' lit' : ''}" data-dfit aria-pressed="${Boolean(this.fitOnly)}"${fits?.length ? '' : ' disabled'}>Fits this toolpath${fits?.length ? ` · ${fits.length}` : ''}</button>`;
    // On the short list the type chips have nothing to narrow.
    const chips = this.fitOnly && fits?.length ? fitChip : [fitChip, ...chipFields(section, records).flatMap((f) => f.choices.map((c) => chip(f.key, c.value, c.label, this.filters[f.key]?.has(c.value)))),
      used.size ? chip('', '', 'In this job', this.filters['']?.size > 0) : ''].join('');
    const row = (r) => {
      const {stick} = dims(r);
      const tag = used.has(r.id) ? '<em class="injob">IN THIS JOB</em>' : r.mine ? '<em class="mine">YOURS</em>' : '';
      return `<button class="drow" data-dpick="${h(r.id)}" aria-pressed="${r.id === this.current}">
        <b class="num">${r.mine ? '' : `T${h(r.number ?? '')}`}</b><span>${h(r.name ?? r.id)}${tag}<small>${h(template(section.summary, r))}</small></span>
        <span class="num" title="Stickout">${h(num(stick, 1))}</span></button>`;
    };
    const verb = cur?.id === this.chosen ? 'Keep' : cur?.mine ? 'Add and use' : 'Use';
    const name = cur ? (cur.mine ? cur.name : `T${cur.number}`) : '';
    const focus = document.activeElement?.id;
    this.el.innerHTML = `<div class="dhead"><h2>Tool library</h2><span>${h(this.label ?? '')}</span>
        <button class="btn quiet" data-dnew>+ New tool</button><button class="ico" id="dclose" aria-label="Close the tool library" title="Close (Esc)"><svg viewBox="0 0 12 12" aria-hidden="true"><path d="M3 3l6 6M9 3 3 9"/></svg></button></div>
      <div class="dsearch"><input id="dsearch" type="search" placeholder="Search by size, type or name" aria-label="Search tools" value="${h(this.query)}"><span class="num">${list.length} of ${records.length}</span></div>
      ${chips ? `<div class="dchips">${chips}</div>` : ''}
      <div class="drack" aria-label="Tools drawn to scale">${rackHtml(list, this.current)}</div>
      <div class="dlist" role="listbox" aria-label="Tools">${list.length ? `<div class="dcols"><span></span><span></span><span>Stickout mm</span></div>${list.map(row).join('')}` : '<p class="snote">No tool matches. Clear the search or a filter, or make a new tool.</p>'}</div>
      <div class="dfoot">${cur ? `<small>${h(template(section.summary, cur) || cur.name || '')}</small>
        <button class="btn quiet" data-dshop title="Change its size, stickout and holder">Edit in the Shop</button>
        <button class="btn primary" data-duse>${h(`${verb} ${name}`)}</button>` : ''}</div>`;
    if (focus === 'dsearch') {
      const input = this.el.querySelector('#dsearch');
      input.focus({preventScroll:true});
      input.setSelectionRange(input.value.length, input.value.length);
    }
    this.el.querySelectorAll('[aria-pressed=true][data-dpick]').forEach((b) => b.scrollIntoView({block:'nearest', inline:'nearest'}));
  }
}
