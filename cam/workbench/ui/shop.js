// The Shop: machines, tools, materials and posts on hand. Every section is
// drawn from the manifest's description of it: where its records come from,
// which fields to show in which groups, and how a record is chosen for the
// job or edited.
import { get, h, num, scrollStrips, sentence, template } from '../format.js';

const n1 = (x) => num(x, 1);

export class Shop {
  constructor(el, {manifest, onUse, onSave, onCreate, onClose, onStore, onCopy, onRemove, onAdd, onShopOnly}) {
    this.el = el;
    scrollStrips(el, '.rack, .slist');
    this.manifest = manifest;
    this.sections = manifest.data.shop ?? [];
    this.tab = this.sections.find((s) => s.rack)?.id ?? this.sections[0]?.id;
    this.sel = {};
    this.job = null;
    this.store = {};
    el.addEventListener('click', (e) => {
      const b = e.target.closest('button');
      if (!b) return;
      if (b.dataset.tab) { this.tab = b.dataset.tab; this.render(); }
      else if (b.dataset.pick != null) { this.sel[this.tab] = b.dataset.pick; this.render(); }
      else if (b.dataset.use != null) onUse(this.section, this.current());
      else if (b.dataset.create != null) onCreate(this.section, this.current());
      else if (b.dataset.copy != null) onCopy?.(this.section, this.current());
      else if (b.dataset.remove != null) onRemove?.(this.section, this.current());
      else if (b.dataset.add != null) onAdd?.(this.section, this.current());
      else if (b.dataset.shoponly != null) onShopOnly?.(b.getAttribute('aria-pressed') !== 'true');
      else if (b.id === 'shopx') onClose();
    });
    el.addEventListener('change', (e) => {
      const key = e.target.dataset.k;
      if (!key) return;
      const field = this.section.groups.flatMap((g) => g.fields).find((f) => f.key === key);
      const raw = e.target.value;
      const value = field.type === 'bool' ? e.target.checked : field.type === 'number' ? (raw.trim() === '' ? null : Number(raw)) : raw;
      if (field.type === 'number' && value != null && !(Number.isFinite(value) && value >= 0)) { this.render(); return; }
      const record = this.current();
      (record?.mine && this.section.store ? onStore : onSave)?.(this.section, record, {[key]:value});
    });
    el.addEventListener('focusout', () => setTimeout(() => {
      if (!this.stale || this.el.contains(document.activeElement?.closest?.('[data-k]') ?? null)) return;
      this.stale = false;
      this.render();
    }));
    el.addEventListener('keydown', (e) => {
      if (e.key === 'Escape') { e.stopPropagation(); onClose(); }
      if (e.key === 'Enter' && e.target.dataset.k) e.target.blur();
    });
  }

  get open() { return !this.el.hidden; }
  get section() { return this.sections.find((s) => s.id === this.tab) ?? this.sections[0]; }

  show(tab, select) {
    if (tab) this.tab = tab;
    if (select != null) this.sel[this.tab] = select;
    this.el.hidden = false;
    this.render();
    this.el.focus({preventScroll:true});
  }

  hide() { this.el.hidden = true; }

  // Records of a section, from a library or from the job.
  // Records saved in the shop come first, then the library's.
  records(section = this.section) {
    const mine = section.list?.store ? this.store[section.list.store] ?? [] : [];
    if (section.list?.library) return [...mine, ...this.manifest.library(section.list.library)];
    if (section.list?.job) return [...get(this.job, section.list.job) ?? [], ...mine];
    return mine;
  }

  setStore(store) {
    this.store = store ?? {};
    if (this.open) this.render();
  }

  current() {
    const list = this.records();
    const id = this.sel[this.tab] ?? this.inJob(this.section)[0];
    return list.find((r) => r.id === id) ?? list[0];
  }

  // Which records this job uses: the chosen one, or tools its toolpaths pick.
  inJob(section) {
    if (!this.job) return [];
    if (section.current) return this.chosen(section);
    const used = new Set();
    for (const setup of this.job.setups) for (const op of setup.ops) if (op.enabled !== false && op.toolId) used.add(op.toolId);
    return this.records(section).filter((r) => used.has(r.id)).map((r) => r.id);
  }

  // The record this job uses. With overrides, a saved record matches when the
  // job carries exactly its base and overrides; a library record when it
  // carries none.
  chosen(section) {
    const id = get(this.job.settings, section.current);
    const over = section.use?.overrides;
    if (!over) return [id].filter(Boolean);
    const carried = get(this.job.settings, over.path) ?? {};
    const same = (r) => over.fields.every((f) => (r?.[f] ?? null) === (carried[f] ?? null));
    if (over.fields.every((f) => carried[f] == null)) return [id].filter(Boolean);
    return this.records(section).filter((r) => r.mine && r[section.use.base] === id && same(r)).map((r) => r.id).slice(0, 1);
  }

  title(section, record) {
    const pattern = record.mine && section.store?.title ? section.store.title : section.title;
    return template(pattern, record) || record.name || record.id;
  }

  usedBy(record) {
    const out = [];
    for (const setup of this.job?.setups ?? []) for (const op of setup.ops) if (op.toolId === record.id) out.push(op);
    return out;
  }

  // A field being typed in keeps its place; the job's news shows once it is left.
  update(job) {
    this.job = job;
    if (!this.open) return;
    if (this.el.contains(document.activeElement?.closest?.('[data-k]') ?? null)) this.stale = true;
    else this.render();
  }

  // Whether this job picks its tools only from the ones kept in the shop.
  shopOnlyHtml() {
    const on = Boolean(this.job?.settings?.tools?.shopOnly);
    return `<button class="chip shoponly" data-shoponly aria-pressed="${on}" title="The job picks its tools only from the ones in your shop">
      <i aria-hidden="true"></i>Only my shop tools</button>`;
  }

  render() {
    const section = this.section;
    if (!section) return;
    const list = this.records(section);
    const cur = this.current();
    const used = new Set(this.inJob(section));
    const tabs = this.sections.map((s) => `<button data-tab="${h(s.id)}" aria-pressed="${s.id === section.id}">${h(s.label)}</button>`).join('');
    const label = (r) => this.title(section, r);
    const badge = (r) => used.has(r.id) ? '<em class="injob">IN THIS JOB</em>' : '';
    let picker;
    if (section.rack) {
      const slot = (r) => `<button data-pick="${h(r.id)}" aria-pressed="${r === cur}" aria-label="${h(label(r))}">
        ${used.has(r.id) ? '<i title="In this job"></i>' : ''}<b>${r.mine ? '&nbsp;' : `T${h(r.number ?? '')}`}</b>${rackSvg(r)}<small>${h(r.name ?? '')}</small></button>`;
      const kept = list.filter((r) => r.mine);
      picker = `<div class="spane rack">${list.filter((r) => !r.mine).map(slot).join('')}
        ${section.new ? `<button class="snew" data-create>${h(section.new)}</button>` : ''}
        ${kept.length ? `<span class="rackhead">${h(section.store?.heading ?? '')}</span>${kept.map(slot).join('')}` : ''}</div>`;
    } else {
      picker = `<div class="spane slist">${list.map((r) => `<button class="sitem" data-pick="${h(r.id)}" aria-pressed="${r === cur}">
        <b>${h(label(r))}${r.mine ? '<em class="mine">YOURS</em>' : ''}${badge(r)}</b><small>${h(template(section.summary, r))}</small></button>`).join('')}</div>`;
    }
    const drawing = cur ? draw(section.drawing, cur) : '';
    const detail = `<div class="spane sdet${drawing ? '' : ' plain'}">${drawing ? `<div class="draw">${drawing}</div>` : ''}
      <div class="sform">${cur ? this.form(section, cur, used.has(cur.id)) : '<p class="snote">Nothing here yet.</p>'}</div></div>`;
    const focus = document.activeElement?.dataset?.k;
    // The strip stays where it was scrolled; the picked tool only comes into view.
    const left = this.el.querySelector('.rack')?.scrollLeft ?? 0;
    this.el.innerHTML = `<div id="shead"><h1>Shop</h1><div id="stabs" class="seg" role="group" aria-label="Shop section">${tabs}</div>
      <p>What you have on hand. Every job picks from here.</p>${section.rack && this.job ? this.shopOnlyHtml() : ''}<button id="shopx" class="chip">Back to the job</button></div>
      <div id="sbody" class="${section.rack ? 'tools' : ''}">${picker}${detail}</div>`;
    if (focus) this.el.querySelector(`[data-k="${focus}"]`)?.focus({preventScroll:true});
    const rack = this.el.querySelector('.rack');
    if (rack) rack.scrollLeft = left;
    this.el.querySelector('.rack [aria-pressed=true], .slist [aria-pressed=true]')?.scrollIntoView({block:'nearest', inline:'nearest'});
  }

  form(section, record, inJob) {
    const store = section.store;
    const editable = Boolean(section.write);
    const canEdit = (f) => editable || Boolean(record.mine && store?.fields?.includes(f.key));
    let out = `<h2>${h(this.title(section, record))}${inJob ? '<em class="injob">IN THIS JOB</em>' : ''}</h2>
      <div class="sub">${h(template(section.summary, record))}</div>`;
    const acts = [];
    if (section.use && !inJob) acts.push(`<button class="btn primary" data-use>${h(section.use.label ?? 'Use for this job')}</button>`);
    if (store?.add && record.mine) acts.push(`<button class="btn primary" data-add>${h(store.add)}</button>`);
    if (store?.copy && !record.mine) acts.push(`<button class="btn" data-copy>${h(store.copy)}</button>`);
    if (store?.delete && record.mine) acts.push(`<button class="btn danger" data-remove>${h(store.delete)}</button>`);
    if (acts.length) out += `<div class="sec"><div class="acts">${acts.join('')}</div></div>`;
    if (record.mine && store?.mine) out += `<div class="sec"><p class="snote">${h(store.mine)}</p></div>`;
    for (const group of section.groups) {
      // A group for some record types only, such as a tap's thread.
      if (group.types && !group.types.includes(record.type)) continue;
      const fields = group.fields.filter((f) => canEdit(f) || (record[f.key] != null && record[f.key] !== ''));
      if (!fields.length) continue;
      out += `<div class="sec"><span class="label">${h(group.label)}</span><div class="fields">${fields.map((f) => field(section, f, record, canEdit(f), this.records(section))).join('')}</div></div>`;
    }
    if (section.rack && !record.mine) {
      const ops = this.usedBy(record);
      out += `<div class="sec"><span class="label">Used in this job</span>${ops.length
        ? `<div class="chips">${ops.map((op) => `<span class="chip" style="cursor:default">${h(op.n)} · ${h(op.name)}</span>`).join('')}</div>`
        : '<p class="snote">Not used yet.</p>'}</div>`;
    }
    if (section.note) out += `<div class="sec"><p class="snote">${h(section.note)}</p></div>`;
    return out;
  }
}

// Choices listed by the manifest, or {from:'records'}: the values the
// section's records already carry.
export function choicesOf(f, records) {
  if (Array.isArray(f.choices)) return f.choices;
  if (f.choices?.from !== 'records') return [];
  const seen = [...new Set(records.map((r) => r[f.key]).filter((v) => v != null && v !== ''))].sort();
  return seen.map((value) => ({value, label:sentence(String(value))}));
}

function field(section, f, record, editable, records = []) {
  const id = `shop-${section.id}-${f.key}`;
  const value = record[f.key];
  const wide = f.wide ? ' wide' : '';
  if (f.type === 'choice') {
    const list = choicesOf(f, records);
    const known = list.some((c) => c.value === value);
    const options = [...(known || value == null ? [] : [{value, label:sentence(String(value))}]), ...list];
    return `<div class="fld${wide}"><label for="${id}">${h(f.label)}</label><select id="${id}" data-k="${h(f.key)}" ${editable ? '' : 'disabled'}>
      ${options.map((c) => `<option value="${h(c.value)}" ${c.value === value ? 'selected' : ''}>${h(c.label)}</option>`).join('')}</select></div>`;
  }
  if (f.type === 'bool') {
    return `<div class="fld${wide}"><label class="check"><input type="checkbox" id="${id}" data-k="${h(f.key)}" ${value ? 'checked' : ''} ${editable ? '' : 'disabled'}> ${h(f.label)}</label></div>`;
  }
  if (!editable) {
    const shown = f.type === 'number' ? `${num(value, 2)}${f.unit ? ` ${f.unit}` : ''}` : value;
    return `<div class="fld${wide}"><label>${h(f.label)}</label><div class="ro">${h(shown)}</div></div>`;
  }
  return `<div class="fld${wide}"><label for="${id}">${h(f.label)}</label><div class="box">
    <input id="${id}" type="text" data-k="${h(f.key)}" value="${h(f.type === 'number' ? num(value, 3) : value ?? '')}"
      ${f.type === 'number' ? 'inputmode="decimal"' : 'style="font-family:var(--f-body);padding-right:9px"'}>
    ${f.unit ? `<span class="u">${h(f.unit)}</span>` : ''}</div></div>`;
}

// ---------- drawings, to scale ----------

function draw(kind, record) {
  if (kind === 'tool') return toolDrawing(record);
  if (kind === 'machine') return machineDrawing(record);
  return '';
}

export const dims = (t) => {
  const d = +t.diameter || 6;
  const hd = +t.holder_diameter || Math.max(d*1.6, 20);
  const hl = +t.holder_length || 40;
  const stick = +t.stickout || (+t.overall_length ? +t.overall_length*.6 : d*4);
  const fl = Math.min(+t.flute_length || +t.fluteLength || stick*.6, stick);
  const shank = +t.shank_diameter || d;
  return {d, hd, hl, stick, fl, shank};
};

export function holderPath(hd, hl, k) {
  const w = hd*k, l = hl*k;
  return `<path class="d-hold" d="M${-w/2-4} 0H${w/2+4}V6H${w/2}L${w*.4} ${l}H${-w*.4}L${-w/2} 6H${-w/2-4}Z"/>`;
}

// The cutter's end follows its geometry: a point angle gives a cone, a
// corner radius rounds the corners (a full radius is a ball).
export function cutterPath(t, k, top, end) {
  const {d, fl, shank} = dims(t);
  const r = d/2*k, sr = Math.min(shank, d*1.5)/2*k, f0 = end - fl*k;
  let s = '';
  if (f0 > top) s += `<rect class="d-tool" x="${-sr}" y="${top}" width="${sr*2}" height="${f0-top}"/>`;
  const angle = +t.point_angle || +t.pointAngle;
  const corner = Math.min(+t.corner_radius || +t.cornerRadius || 0, d/2)*k;
  let tipEnd;
  if (angle > 0 && angle < 180) {
    const tipH = Math.min(r/Math.tan(angle/2*Math.PI/180), fl*k*.8);
    tipEnd = end - tipH;
    s += `<path class="d-tool" d="M${-r} ${f0}H${r}V${tipEnd}L0 ${end}L${-r} ${tipEnd}Z"/>`;
  } else if (corner > 0) {
    tipEnd = end - corner;
    s += `<path class="d-tool" d="M${-r} ${f0}H${r}V${tipEnd}A${corner} ${corner} 0 0 1 ${r-corner} ${end}H${-r+corner}A${corner} ${corner} 0 0 1 ${-r} ${tipEnd}Z"/>`;
  } else {
    tipEnd = end;
    s += `<path class="d-tool" d="M${-r} ${f0}H${r}V${end}H${-r}Z"/>`;
  }
  let hatch = '';
  for (let y = f0; y + r <= tipEnd + .01; y += r*1.4) hatch += `M${-r} ${y}L${r} ${y+r}`;
  if (hatch) s += `<path class="d-hatch" d="${hatch}"/>`;
  return s;
}

function toolDrawing(t) {
  const {d, hd, hl, stick, fl} = dims(t);
  const len = hl + stick, wide = Math.max(hd+8, d);
  const k = Math.min(3.4, 370/len, 240/wide);
  const end = len*k, top = hl*k, ex = wide*k/2 + 26;
  const vd = (x, y0, y1) => `<path class="d-dim" d="M${x} ${y0}V${y1}M${x-4} ${y0}h8M${x-4} ${y1}h8"/>`;
  return `<svg viewBox="0 0 520 470" role="img" aria-label="${h(t.name)} in its holder, drawn to scale"><g transform="translate(260 34)">
    <path class="d-env" d="M-230 0H230"/><text class="d-txt" x="-230" y="-8" style="fill:var(--ink-2)">Gauge line</text>
    ${holderPath(hd, hl, k)}${cutterPath(t, k, top, end)}
    <path class="d-dim" d="M${-d/2*k} ${end+16}H${d/2*k}M${-d/2*k} ${end+11}v10M${d/2*k} ${end+11}v10"/><text class="d-txt" text-anchor="middle" y="${end+36}">Ø${n1(d)}</text>
    ${vd(ex, end-fl*k, end)}<text class="d-txt" x="${ex+10}" y="${end-fl*k/2+4}">Flute ${n1(fl)}</text>
    ${vd(-ex, top, end)}<text class="d-txt" text-anchor="end" x="${-ex-10}" y="${(top+end)/2+4}">Stickout ${n1(stick)}</text>
    </g></svg><div class="cap">Drawn to scale. Gauge length ${n1(len)} mm.</div>`;
}

function rackSvg(t) {
  const {hd, hl, stick} = dims(t);
  const len = hl + stick, k = Math.min(2.2, 140/len, 72/hd);
  return `<svg viewBox="0 0 84 150" aria-hidden="true"><g transform="translate(42 4)">${holderPath(hd, hl, k)}${cutterPath(t, k, hl*k, len*k)}</g></svg>`;
}

// Travel envelope, table and spindle in a simple isometric.
function machineDrawing(m) {
  const X = +m.travelX, Y = +m.travelY, Z = +m.travelZ;
  if (!(X > 0 && Y > 0 && Z > 0)) return '';
  const W = 500, H = 440, c = .866, s = .5;
  const k = Math.min((W-150)/((X+Y)*c), (H-100)/((X+Y)*s+Z));
  const ox = W/2 + (Y-X)*c*k/2, oy = H - 46 - (X+Y)*s*k;
  const P = (x, y, z) => [(ox+(x-y)*c*k).toFixed(1), (oy+(x+y)*s*k-z*k).toFixed(1)];
  const poly = (cls, pts) => `<polygon class="${cls}" points="${pts.map((p) => P(...p).join(',')).join(' ')}"/>`;
  const box = (a, b, cls) => poly(cls, [[a[0],b[1],a[2]],[b[0],b[1],a[2]],[b[0],b[1],b[2]],[a[0],b[1],b[2]]]) +
    poly(cls, [[b[0],a[1],a[2]],[b[0],b[1],a[2]],[b[0],b[1],b[2]],[b[0],a[1],b[2]]]) +
    poly(cls+'2', [[a[0],a[1],b[2]],[b[0],a[1],b[2]],[b[0],b[1],b[2]],[a[0],b[1],b[2]]]);
  const line = (a, b, cls) => `<path class="${cls}" d="M${P(...a)}L${P(...b)}"/>`;
  const tt = Math.max(16, Z*.07);
  let out = `<svg viewBox="0 0 ${W} ${H}" role="img" aria-label="${h(m.name)}: travel envelope, table and spindle">`;
  out += poly('d-floor', [[0,0,0],[X,0,0],[X,Y,0],[0,Y,0]]) + poly('d-env', [[0,0,Z],[X,0,Z],[X,Y,Z],[0,Y,Z]]);
  for (const [x, y] of [[0,0],[X,0],[X,Y],[0,Y]]) out += line([x,y,0], [x,y,Z], 'd-env');
  out += box([X*.08,Y*.28,0], [X*.92,Y*.72,tt], 'd-solid') + line([X*.08,Y*.43,tt], [X*.92,Y*.43,tt], 'd-hatch') + line([X*.08,Y*.57,tt], [X*.92,Y*.57,tt], 'd-hatch');
  const r = Math.min(X, Y)*.09, a = P(X/2, Y/2, Z*.5), b = P(X/2, Y/2, Z*1.02), rx = r*k, ry = r*k*.5, tl = Z*.12*k;
  out += `<path class="d-solid" d="M${a[0]-rx} ${a[1]}V${b[1]}H${+a[0]+rx}V${a[1]}"/><ellipse class="d-solid2" cx="${a[0]}" cy="${a[1]}" rx="${rx}" ry="${ry}"/>
    <path class="d-tool" d="M${a[0]-3} ${a[1]}v${tl}h6v${-tl}"/>`;
  const lx = P(X/2, Y, 0), ly = P(X, Y/2, 0), lz = P(X, 0, Z/2);
  out += `<text class="d-txt" text-anchor="end" x="${lx[0]-12}" y="${+lx[1]+18}">X ${n1(X)}</text><text class="d-txt" x="${+ly[0]+12}" y="${+ly[1]+18}">Y ${n1(Y)}</text><text class="d-txt" x="${+lz[0]+10}" y="${lz[1]}">Z ${n1(Z)}</text></svg>`;
  return out + '<div class="cap">Travel envelope, to scale.</div>';
}

