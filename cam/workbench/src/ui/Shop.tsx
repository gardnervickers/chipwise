// The Shop and the tool drawer. The Shop covers the workbench: its sections
// (machines, tools, materials, posts) are tabs, each a rack or a list of
// what is on hand beside the one picked, drawn to scale with its fields.
// The drawer is the tool library a toolpath picks its cutter from; it opens
// over the job browser while the 3D view stays live.
import '../styles/shop.css';
import { CornerBlend } from './CornerBlend.tsx';
import type { VNode } from 'preact';
import { useEffect, useLayoutEffect, useRef } from 'preact/hooks';
import { S, redraw, version, viewport } from '../app/state.ts';
import {
  addToJob, closeDrawer, copyRecord, createTool, current, drawerMove, drawerNew, drawerSet, drawerShown, drawerSource,
  drawerToggle, drawerUse, editRecord, hideShop, inJob, pickShopRecord, pickShopTab, rack, recordTitle, records,
  removeRecord, section, sections, setShopOnly, showShop, useRecord, usedBy,
} from '../app/shop.ts';
import { choicesOf } from '../../contracts/shop.js';
import { chipFields, fluteLength } from '../../contracts/drawer.js';
import { num, sentence, template } from '../lib/format.ts';
import { useStrips } from '../lib/strips.ts';
import { Check, Icon, IconButton, Input, NumberBox, Select, cx } from './kit.tsx';
import { Drawing, Mounted, hasDrawing, rackScale, toolDims } from './drawings.tsx';

export function Shop() {
  version.value;
  return <>
    {S.drawer?.open && <ToolDrawer />}
    {S.shop.open && <ShopPage />}
  </>;
}

// Brings the picked item of a strip or list into view when the pick
// changes, leaving the strip where it was scrolled otherwise.
function useReveal(root: { current: HTMLElement | null }, selector: string, key: unknown) {
  useLayoutEffect(() => {
    root.current?.querySelectorAll(selector).forEach((el) => el.scrollIntoView({block:'nearest', inline:'nearest'}));
  }, [key]);
}

const InJob = () => <span class="tag info">In this job</span>;
const Mine = ({title}: {title?: string}) => <span class="tag mine" title={title}>Yours</span>;

// ---------- the Shop ----------

function ShopPage() {
  const ref = useRef<HTMLDivElement>(null);
  useStrips(ref, '.srack');
  useEffect(() => { ref.current?.focus({preventScroll:true}); }, []);
  const sec = section();
  if (!sec) return null;
  const list = records(sec);
  const cur = current(sec);
  const used = new Set(inJob(sec));
  const shopOnly = Boolean(S.job?.settings?.tools?.shopOnly);
  return <div class="shop" ref={ref} tabIndex={-1} role="dialog" aria-modal="true" aria-label="Shop">
    <header class="shop-head">
      <h1><Icon name="shop" />Shop</h1>
      <nav class="shop-tabs" role="tablist" aria-label="Shop section">
        {sections().map((s) => <button key={s.id} role="tab" aria-selected={s.id === sec.id} title={s.note} onClick={() => pickShopTab(s.id)}>
          {s.label}<span class="num">{records(s).length}</span>
        </button>)}
      </nav>
      <span class="grow" />
      {sec.rack && S.job && <button class="switch" aria-pressed={shopOnly} onClick={() => setShopOnly(!shopOnly)}
        title="The job picks its tools only from the ones in your shop"><i aria-hidden="true" />Only my shop tools</button>}
      <button class="btn" onClick={hideShop} title="Back to the job (Esc)"><Icon name="close" />Close</button>
    </header>
    <div class={cx('shop-body', sec.rack && 'racked')}>
      {sec.rack ? <ShopRack sec={sec} list={list} cur={cur} used={used} /> : <ShopList sec={sec} list={list} cur={cur} used={used} />}
      <Detail sec={sec} record={cur} used={used} />
    </div>
  </div>;
}

// Tools as they hang in a rack, all at one scale, holders level at the
// gauge line; the ones kept in the shop after the job's.
function ShopRack({sec, list, cur, used}: {sec: any, list: any[], cur: any, used: Set<string>}) {
  const ref = useRef<HTMLDivElement>(null);
  useReveal(ref, '[aria-pressed="true"]', `${sec.id}:${cur?.id}`);
  const k = rackScale(list, 112, 64, 2.2);
  const job = list.filter((r) => !r.mine), kept = list.filter((r) => r.mine);
  const slot = (r: any) => <button key={r.id} class="rslot" aria-pressed={r === cur} aria-label={recordTitle(sec, r)} title={recordTitle(sec, r)}
    onClick={() => pickShopRecord(r.id)}>
    {used.has(r.id) && <i class="dot" title="In this job" />}
    <b class="num">{r.mine ? ' ' : `T${r.number ?? ''}`}</b>
    <svg viewBox="-42 -4 84 120" aria-hidden="true"><Mounted t={r} k={k} /></svg>
    <small>{r.name ?? ''}</small>
  </button>;
  return <div class="srack" ref={ref} aria-label="Tools, drawn to scale">
    {job.map(slot)}
    {sec.new && <button class="slot new" onClick={() => createTool(sec, cur)} title={cur && !cur.mine ? `A copy of ${recordTitle(sec, cur)}` : undefined}>
      <Icon name="plus" /><span>{sec.new}</span>
    </button>}
    {kept.length > 0 && <><span class="rackhead label">{sec.store?.heading ?? ''}</span>{kept.map(slot)}</>}
  </div>;
}

function ShopList({sec, list, cur, used}: {sec: any, list: any[], cur: any, used: Set<string>}) {
  const ref = useRef<HTMLDivElement>(null);
  useReveal(ref, '[aria-pressed="true"]', `${sec.id}:${cur?.id}`);
  return <div class="slist" ref={ref} role="listbox" aria-label={sec.label}>
    {list.map((r) => <button key={r.id} class="sitem" role="option" aria-selected={r === cur} aria-pressed={r === cur} onClick={() => pickShopRecord(r.id)}>
      <b><span>{recordTitle(sec, r)}</span>{r.mine && <Mine />}{used.has(r.id) && <InJob />}</b>
      <small>{template(sec.summary, r)}</small>
    </button>)}
    {!list.length && <p class="note empty">None</p>}
  </div>;
}

function Detail({sec, record, used}: {sec: any, record: any, used: Set<string>}) {
  if (!record) return <section class="sdet plain"><p class="note empty">None</p></section>;
  const drawn = hasDrawing(sec.drawing, record);
  return <section class={cx('sdet', !drawn && 'plain')}>
    {drawn && <div class="sdraw"><Drawing kind={sec.drawing} record={record} /></div>}
    <Form key={`${sec.id}:${record.id}`} sec={sec} record={record} inJob={used.has(record.id)} />
  </section>;
}

function Form({sec, record, inJob}: {sec: any, record: any, inJob: boolean}) {
  const store = sec.store;
  const canEdit = (f: any) => Boolean(sec.write) || Boolean(record.mine && store?.fields?.includes(f.key));
  const all = records(sec);
  const summary = template(sec.summary, record);
  const acts: VNode[] = [];
  if (sec.use && !inJob) acts.push(<button class="btn primary" onClick={() => useRecord(sec, record)}>{sec.use.label ?? 'Use for this job'}</button>);
  if (store?.add && record.mine) acts.push(<button class="btn primary" disabled={!S.job} onClick={() => addToJob(sec, record)}>{store.add}</button>);
  if (store?.copy && !record.mine) acts.push(<button class="btn" onClick={() => copyRecord(sec, record)}><Icon name="copy" />{store.copy}</button>);
  if (store?.delete && record.mine) acts.push(<button class="btn danger" onClick={() => void removeRecord(sec, record)}><Icon name="trash" />{store.delete}</button>);
  const ops = sec.rack && !record.mine ? usedBy(record) : null;
  return <div class="sform">
    <div class="stitle">
      <h2>{recordTitle(sec, record)}</h2>
      {record.mine && <Mine title={store?.mine} />}{inJob && <InJob />}
    </div>
    {summary && <div class="sub">{summary}</div>}
    {acts.length > 0 && <div class="acts">{acts}</div>}
    {sec.groups.map((group: any) => {
      // A group for some record types only, such as a tap's thread.
      if (group.types && !group.types.includes(record.type)) return null;
      // A field with a name for no value shows it rather than hiding.
      const values = group.section ? record[group.section] : record;
      if (!values) return null;
      const fields = group.fields.filter((f: any) => !f.except?.includes(record.type)
        && (canEdit(f) || f.empty || (values[f.key] != null && values[f.key] !== '')));
      if (!fields.length) return null;
      return <div class="sec" key={group.label}>
        <span class="label">{group.label}</span>
        <div class="fields">{fields.map((f: any) => <ShopField key={f.key} sec={sec} section={group.section} f={f} record={record} editable={canEdit(f)} all={all} />)}</div>
      </div>;
    })}
    {ops && <div class="sec">
      <span class="label">Used in this job</span>
      {ops.length ? <div class="chips">{ops.map((op) => <span key={op.id} class="chip static">{op.n} · {op.name}</span>)}</div> : <span class="muted">None</span>}
    </div>}
  </div>;
}

// A field of a record: a choice, a check, or a box; read-only fields show
// their value.
function ShopField({sec, section, f, record, editable, all}: {sec: any, section?:string, f: any, record: any, editable: boolean, all: any[]}) {
  const id = `shop-${sec.id}-${f.key}`;
  const values = section ? record[section] : record;
  const value = values[f.key];
  const commit = (v: any) => editRecord(sec, record, section
    ? {[section]:{[f.key]:v}}
    : {[f.key]:v});
  if (editable && f.key === 'cornerBlendMm') {
    return <div class="fld wide"><span class="label">{f.label}</span>
      <CornerBlend profile={record.base} value={value} commit={commit} />
    </div>;
  }
  const commitText = (raw: string) => {
    if (f.type !== 'number') { commit(raw); return; }
    const v = raw.trim() === '' ? null : Number(raw);
    // A size is never negative; anything else puts the value back.
    if (v != null && !(Number.isFinite(v) && v >= 0)) { redraw(); return; }
    commit(v);
  };
  let control;
  if (f.type === 'choice') {
    const list = choicesOf(f, all);
    const known = list.some((c: any) => c.value === value);
    const choices = [...(known || value == null ? [] : [{value, label:sentence(String(value))}]), ...list];
    control = <Select id={id} value={value} choices={choices} disabled={!editable} onPick={commit} />;
  } else if (f.type === 'bool' && editable) {
    return <div class="fld wide"><Check checked={Boolean(value)} onChange={commit}>{f.label}</Check></div>;
  } else if (!editable) {
    const shown = value == null && f.empty ? f.empty
      : f.type === 'bool' ? (value ? 'Yes' : 'No') : f.type === 'number' ? `${num(value, 2)}${f.unit ? ` ${f.unit}` : ''}` : value;
    control = <div class={cx('ro', f.type === 'number' && 'num')}>{shown}</div>;
  } else if (f.type === 'number') {
    control = <NumberBox id={id} value={num(value, 3)} unit={f.unit} placeholder={f.empty} onCommit={commitText} />;
  } else {
    control = <Input id={id} value={value ?? ''} onCommit={commitText} />;
  }
  return <div class={cx('fld', f.wide && 'wide')}><label for={id}>{f.label}</label>{control}</div>;
}

// ---------- the tool drawer ----------

function ToolDrawer() {
  const d = S.drawer!;
  const ref = useRef<HTMLDivElement>(null);
  const search = useRef<HTMLInputElement>(null);
  useStrips(ref, '.drack');
  // The search takes the keys when the drawer opens for a toolpath, and
  // again when the Shop opened from it closes.
  const shopOpen = S.shop.open;
  useEffect(() => { if (!shopOpen) search.current?.focus({preventScroll:true}); }, [d.op, shopOpen]);
  const {section:sec, records:all, used, fits} = drawerSource();
  const list = drawerShown();
  // The highlighted tool is always one shown.
  if (!list.some((r: any) => r.id === d.current)) d.current = list[0]?.id ?? d.current;
  const cur = list.find((r: any) => r.id === d.current);
  useReveal(ref, '[data-dpick][aria-pressed="true"]', `${d.current}:${list.length}`);
  if (!sec) return null;

  const close = () => {
    closeDrawer();
    // Back to the toolpath's tool button, else the view.
    const back = document.querySelector('.right .toolpick') as HTMLElement | null;
    if (back) back.focus({preventScroll:true}); else viewport.canvas.focus({preventScroll:true});
  };
  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key === 'Escape') { e.stopPropagation(); close(); return; }
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { e.preventDefault(); e.stopPropagation(); drawerMove(e.key === 'ArrowDown' ? 1 : -1); return; }
    if (e.key === 'Enter' && !(e.target as HTMLElement).closest('button')) { e.preventDefault(); drawerUse(); }
    // Every other key stays in the drawer, not the viewport behind.
    e.stopPropagation();
  };
  const pick = (id: string) => drawerSet({current:id});

  // The fit chip keeps its place while the plan works out what fits, so the
  // chips after it never move under a click. On the short list the other
  // chips have nothing to narrow.
  const short = d.fitOnly && fits?.length > 0;
  const chip = (key: string, value: string, label: string) => {
    const on = Boolean(d.filters[key]?.has(value));
    return <button key={`${key}:${value}`} class={cx('chip', on && 'lit')} aria-pressed={on} onClick={() => drawerToggle(key, value)}>{label}</button>;
  };
  const chips = [
    <button key="fit" class={cx('chip', short && 'lit')} aria-pressed={short} disabled={!fits?.length} onClick={() => drawerSet({fitOnly:!d.fitOnly})}
      title="Candidates for this operation. Planning checks reach and clearance with the selected tool.">
      {fits?.length ? `Tool candidates · ${fits.length}` : 'Tool candidates'}
    </button>,
    ...(short ? [] : chipFields(sec, all).flatMap((f: any) => f.choices.map((c: any) => chip(f.key, c.value, c.label)))),
    ...(!short && used.size ? [chip('', '', 'In this job')] : []),
  ];

  const k = rackScale(list, 112, 1e9, 1.4);
  const verb = cur?.id === d.chosen ? 'Keep' : cur?.mine ? 'Add and use' : 'Use';
  const name = cur ? (cur.mine ? cur.name : `T${cur.number}`) : '';
  return <div class="drawer" ref={ref} role="dialog" aria-label="Tool library" onKeyDown={onKeyDown}>
    <div class="dhead">
      <div class="dtitle"><h2>Tool library</h2><span title={d.label}>{d.label}</span></div>
      <button class="btn quiet small" onClick={drawerNew}><Icon name="plus" />New tool</button>
      <IconButton icon="close" label="Close the tool library (Esc)" small onClick={close} />
    </div>
    <div class="dsearch">
      <Icon name="search" />
      <input ref={search} id="dsearch" type="search" placeholder="Search by size, type or name" aria-label="Search tools" value={d.query}
        onInput={(e) => drawerSet({query:(e.currentTarget as HTMLInputElement).value})} />
      {d.query && <IconButton icon="close" label="Clear the search" small onClick={() => { drawerSet({query:''}); search.current?.focus(); }} />}
      <span class="num">{list.length} of {all.length}</span>
    </div>
    <div class="chips dchips">{chips}</div>
    {list.length > 0 && <div class="drack" aria-label="Tools drawn to scale">
      {list.map((r: any) => {
        const {hd, hl, stick} = toolDims(r);
        const w = Math.max(hd*k + 8, 26);
        return <button key={r.id} data-dpick={r.id} aria-pressed={r.id === d.current} aria-label={r.name ?? r.id} title={r.name ?? r.id}
          style={{width:`${w.toFixed(0)}px`}} onClick={() => pick(r.id)} onDblClick={drawerUse}>
          <svg viewBox={`${(-w/2).toFixed(1)} -2 ${w.toFixed(1)} ${Math.max(118, (hl+stick)*k + 4).toFixed(1)}`} aria-hidden="true"><Mounted t={r} k={k} /></svg>
          <b class="num">{r.mine ? '·' : `T${r.number ?? ''}`}</b>
        </button>;
      })}
    </div>}
    <div class="dlist" role="listbox" aria-label="Tools">
      {list.length ? <>
        <div class="dcols label"><span>Tool</span><span title="Flute length, mm">Flute</span><span title="Library stickout, mm. The setup may use a different length.">Stickout</span></div>
        {list.map((r: any) => <button key={r.id} class="drow" role="option" data-dpick={r.id} aria-selected={r.id === d.current} aria-pressed={r.id === d.current}
          onClick={() => pick(r.id)} onDblClick={drawerUse}>
          <b class="num">{r.mine ? '' : `T${r.number ?? ''}`}</b>
          <span class="dname"><span class="nm"><span>{r.name ?? r.id}</span>{used.has(r.id) ? <InJob /> : r.mine ? <Mine /> : null}</span>
            <small>{template(sec.summary, r)}</small></span>
          <span class="num">{fluteLength(r) == null ? '—' : num(fluteLength(r), 2)}</span>
          <span class="num">{r.stickout > 0 ? num(r.stickout, 2) : '—'}</span>
        </button>)}
      </> : <p class="note empty">No tool matches</p>}
    </div>
    <div class="dfoot">
      {cur ? <>
        <button class="btn quiet" onClick={() => showShop(rack()?.id, cur.id)} title="Change its size, stickout and holder"><Icon name="edit" />Edit in the Shop</button>
        <span class="grow" />
        <button class="btn primary" onClick={drawerUse}>{verb} {name}</button>
      </> : <button class="btn quiet" onClick={() => showShop(rack()?.id, d.chosen)}>Open Shop</button>}
    </div>
  </div>;
}
