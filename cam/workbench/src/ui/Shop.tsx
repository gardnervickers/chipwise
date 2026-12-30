// The Shop and the tool drawer. The Shop covers the workbench: its sections
// (machines, tools, materials, posts) are tabs, each a rack or a list of
// what is on hand beside the one picked, drawn to scale with its fields.
// The drawer is the tool library a toolpath picks its cutter from; it opens
// over the job browser while the 3D view stays live.
import '../styles/shop.css';
import { MachineLibrary } from './MachineLibrary.tsx';
import { ToolLibrary } from './ToolLibrary.tsx';
import { useEffect, useLayoutEffect, useRef } from 'preact/hooks';
import { S, redraw, version, viewport } from '../app/state.ts';
import {
  closeDrawer, current, drawerMove, drawerNew, drawerSet, drawerShown, drawerSource,
  drawerToggle, drawerUse, hideShop, inJob, pickShopRecord, pickShopTab, rack, recordTitle, records,
  section, sections, setShopOnly, showShop, useRecord,
} from '../app/shop.ts';
import { chipFields, fluteLength } from '../../contracts/drawer.js';
import { num, template } from '../lib/format.ts';
import { useStrips } from '../lib/strips.ts';
import { Icon, IconButton, cx } from './kit.tsx';
import { Mounted, rackScale, toolDims } from './drawings.tsx';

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
      {sec.rack && S.job && <button class="switch" disabled={!!S.preview} aria-pressed={shopOnly} onClick={() => setShopOnly(!shopOnly)}
        title={S.preview ? "Apply or discard the preview first." : "Limit automatic choices to a snapshot of shop cutters. Existing assignments stay pinned."}><i aria-hidden="true" />Only my shop tools</button>}
      <button class="btn" onClick={hideShop} title="Back to the job (Esc)"><Icon name="close" />Close</button>
    </header>
    <div class={cx('shop-body', sec.rack && 'inventory')}>
      {sec.rack ? <ToolLibrary sec={sec} list={list} cur={cur} used={used} />
        : sec.id === 'machines' ? <MachineLibrary sec={sec} list={list} cur={cur} used={used} />
        : <><ShopList sec={sec} list={list} cur={cur} used={used} />
          <Detail sec={sec} record={cur} used={used} /></>}
    </div>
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
  const inJob = used.has(record.id);
  return <section class="sdet plain"><div class="sform">
    <div class="stitle"><h2>{recordTitle(sec, record)}</h2>{inJob && <InJob />}</div>
    {sec.use && S.job && !inJob && <div class="acts">
      <button class="btn primary" onClick={() => useRecord(sec, record)}>{sec.use.label}</button>
    </div>}
    {sec.groups.map((group: any) => <div class="sec" key={group.label}>
      <span class="label">{group.label}</span>
      <div class="fields">{group.fields.filter((f: any) => record[f.key] != null).map((f: any) =>
        <div key={f.key} class={cx('fld', f.wide && 'wide')}><span class="label">{f.label}</span>
          <div class="ro">{String(record[f.key])}</div></div>)}</div>
    </div>)}
  </div></section>;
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
