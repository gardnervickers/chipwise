import '../styles/tool-library.css';
import { useLayoutEffect, useRef, useState } from 'preact/hooks';
import { S } from '../app/state.ts';
import {
  addToJob, createTool, editRecord, guardShop, pickShopRecord, recordTitle,
  removeRecord, saveInventory, setShopOnly, usedBy,
} from '../app/shop.ts';
import { get } from '../lib/format.ts';
import { beginTool, geometry, toolBody, toolMatches, type Draft, type Field, type Inventory, type ToolType, type Values } from '../lib/toolInventory.ts';
import { ConfigNeeds, Required, configFields } from './Config.tsx';
import { Icon, Input, NumberBox, cx } from './kit.tsx';
import { Mounted, rackScale, ToolDrawing } from './drawings.tsx';
import { InventoryEditor } from './ToolEditor.tsx';

type Props = {sec: any, list: Values[], cur?: Values, used: Set<string>};
const discard = () => window.confirm('Discard the unsaved tool changes?');

export function ToolLibrary({sec, list, cur, used}: Props) {
  const schema: Inventory = sec.inventory;
  const byId = new Map(schema.types.map(t => [t.id,t]));
  const request = S.shop.sel[sec.id];
  const initial = request?.startsWith('new/') ? byId.get(request.slice(4)) : undefined;
  const [creating, setCreating] = useState(() => !!request?.startsWith('new/') && !initial);
  const [draft, setDraft] = useState<Draft | null>(() => initial ? beginTool(schema, initial) : null);
  const [query, setQuery] = useState('');
  const [scope, setScope] = useState('');
  const [group, setGroup] = useState('');
  const [busy, setBusy] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const [error, setError] = useState('');
  const ref = useRef<HTMLDivElement>(null);
  const folders = [...new Set(list.filter(r => r.mine && r.folder).map(r => r.folder as string))].sort();
  const visible = list.filter(r =>
    (!scope || (scope === 'job' ? !r.mine : scope === 'mine' ? r.mine : r.mine && r.folder === scope.slice(2))) &&
    (!group || group === byId.get(r.type)?.group) && toolMatches(byId.get(r.type), r, query));
  const row = visible.find(r => r.id === cur?.id) ?? visible[0];
  const kind = byId.get(row?.type);
  const draftKind = draft && byId.get(draft.values.type);
  const available = (r: Values) => byId.get(r.type)?.planner && (!r.mine || r.projection);
  const scale = rackScale(visible.filter(available), 58, 36, 1);
  useLayoutEffect(() => {
    if (request?.startsWith('new/')) S.shop.sel[sec.id] = undefined;
  }, []);
  useLayoutEffect(() => {
    guardShop(() => !busy && (!draft || discard()));
    return () => guardShop(null);
  }, [busy,draft]);
  useLayoutEffect(() => {
    ref.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({block:'nearest',inline:'nearest'});
  }, [row?.id, draft, creating]);

  function clear() {
    setError(''); setDeleting(false); setCreating(false); setDraft(null);
  }
  function pick(id: string) {
    if (busy || draft && !discard()) return;
    clear();
    pickShopRecord(id);
  }
  function begin(kind: ToolType, source?: Values, copy = false) {
    clear();
    setDraft(beginTool(schema,kind,source,copy));
  }
  function action(run: () => Promise<void>) {
    if (busy) return;
    setBusy(true); setError('');
    void run().then(() => {
      clear(); setQuery(''); setScope(''); setGroup('');
    }).catch(reason => setError(reason.message)).finally(() => setBusy(false));
  }
  function item(r: Values) {
    const type = byId.get(r.type);
    const selected = !draft && !creating && row?.id === r.id;
    return <button key={r.id} role="option" class="sitem tl-row" aria-pressed={selected}
      aria-selected={selected} disabled={busy} onClick={() => pick(r.id)}>
      {available(r) ? <svg viewBox="-24 -2 48 62" aria-hidden="true"><Mounted t={r.projection ?? r} k={scale} /></svg>
        : <span class="tl-symbol" aria-hidden="true">{type?.group.slice(0,2) ?? '?'}</span>}
      <span class="tl-desc"><b><span>{recordTitle(sec,r)}</span></b>
        <small>{type?.label ?? r.type}{r.diameter != null && ` · Ø${r.diameter}`}</small>
        <small>{r.folder ?? r.vendor ?? (r.mine ? 'My shop' : 'Job library')}</small>
      </span>
      {r.mine && !r.projection ? <span class="tag">{r.issue ? 'Review' : 'Library only'}</span>
        : used.has(r.id) ? <span class="tag info">In use</span> : null}
    </button>;
  }
  const mine = visible.filter(r => r.mine), job = visible.filter(r => !r.mine);
  return <>
    <div class="tl-sidebar">
      <div class="tl-filters">
        <button class="btn primary" disabled={busy} onClick={() => {
          if (draft && !discard()) return;
          clear(); setCreating(true);
        }}><Icon name="plus" />New tool</button>
        {S.job?.settings?.tools?.shopOnly && <button class="btn" disabled={!!S.preview || !!draft || busy}
          title="Copy current shop cutters into the automatic selection. Existing assignments stay pinned."
          onClick={() => setShopOnly(true,true)}>Refresh shop tools</button>}
        <input class="input" type="search" aria-label="Search library" placeholder="Name, type, size or vendor"
          value={query} onInput={e => {setQuery(e.currentTarget.value);setDeleting(false);}} />
        <select class="input" aria-label="Library folder" value={scope} onChange={e => {setScope(e.currentTarget.value);setDeleting(false);}}>
          <option value="">All locations</option><option value="mine">My shop</option><option value="job">This job</option>
          {folders.map(f => <option key={f} value={'f/'+f}>{f}</option>)}
        </select>
        <select class="input" aria-label="Tool family" value={group} onChange={e => {setGroup(e.currentTarget.value);setDeleting(false);}}>
          <option value="">All families</option>
          {[...new Set(schema.types.map(t => t.group))].map(g => <option key={g}>{g}</option>)}
        </select>
      </div>
      <div class="slist" ref={ref} role="listbox" aria-label="Tool inventory">
        {!!mine.length && <><h3>My shop · {mine.length}</h3>{mine.map(item)}</>}
        {!!job.length && <><h3>This job · {job.length}</h3>{job.map(item)}</>}
        {!visible.length && <p class="note empty">No tools match.</p>}
      </div>
    </div>
    {creating ? <ChooseType schema={schema} choose={t => begin(t)} cancel={clear} />
      : draft && draftKind ? <InventoryEditor schema={schema} draft={draft} kind={draftKind}
          folders={folders} busy={busy} error={error} cancel={clear}
          change={values => { setError(''); setDraft({...draft,values}); }}
          save={() => action(() => saveInventory(sec,draft.sourceId,{
            ...toolBody(schema,draftKind,draft.values),
            ...(draft.sourceId ? {version:draft.version ?? 'original'} : {}),
          }))} />
      : row ? <section class="tl-main" key={row.id}>
        <div class="tl-heading">
          <span class="label">{kind?.group ?? 'Unknown type'} · {kind?.label ?? row.type}</span>
          <h2>{recordTitle(sec,row)}</h2>
          {row.mine && <p class="note">{row.projection ? 'Add an independent copy to a job. Its default recipe seeds new operations.'
            : 'Library only. This tool cannot be assigned to an operation.'}</p>}
          {row.issue && <p class="tl-error">{row.issue}</p>}
          <div class="tl-actions">
            {row.mine ? <>
              {row.projection && <button class="btn primary" disabled={!S.job || !!S.preview || busy} title={S.preview ? "Apply or discard the preview first, or choose this tool in the operation drawer." : undefined} onClick={() => {
                setScope('');setQuery('');setGroup('');addToJob(sec,row);
              }}>{sec.store.add}</button>}
              {kind && !kind.disabled && <>
                <button class="btn" disabled={busy} onClick={() => begin(kind,row)}><Icon name="edit"/>Edit tool</button>
                <button class="btn" disabled={busy} onClick={() => begin(kind,row,true)}><Icon name="copy"/>Duplicate</button>
              </>}
              <button class="btn danger" disabled={busy} onClick={() => setDeleting(true)}><Icon name="trash"/>Delete tool</button>
            </> : <>
              {kind && !kind.disabled && <button class="btn primary" onClick={() => begin(kind,row)}><Icon name="copy"/>{sec.store.copy}</button>}
              <button class="btn" onClick={() => { setQuery('');setGroup('');createTool(sec,row); }}><Icon name="copy"/>Duplicate in job</button>
            </>}
          </div>
          {deleting && <div role="group" aria-label="Confirm tool deletion" class="tl-confirm">
            <p>Delete {row.name} from the shop? Job copies will keep their saved dimensions and recipes.</p>
            <button class="btn danger" disabled={busy} onClick={() => action(() => removeRecord(sec,row))}>Delete from shop</button>
            <button class="btn" disabled={busy} onClick={() => setDeleting(false)}>Cancel</button>
          </div>}
          {error && <p class="tl-error" role="alert">{error}</p>}
        </div>
        {kind && !kind.disabled && <ToolDetails sec={sec} schema={schema} kind={kind} row={row} />}
      </section> : <p class="note empty">Create a tool or change the filters.</p>}
  </>;
}

function ChooseType({schema,choose,cancel}: {schema: Inventory, choose:(kind: ToolType) => void, cancel: () => void}) {
  const [query, setQuery] = useState('');
  const matches = schema.types.filter(t => toolMatches(t, {}, query));
  return <section class="tl-main" aria-label="New tool">
    <div class="tl-heading">
      <h2>Choose a tool type</h2>
      <p class="note">Save tools in your shop. Types marked “Library only” cannot run in a job.</p>
      <div class="tl-actions">
        <input class="input" type="search" aria-label="Find a type" placeholder="Find a type"
          value={query} onInput={e => setQuery(e.currentTarget.value)}/>
        <button class="btn" onClick={cancel}>Cancel</button>
      </div>
    </div>
    {[...new Set(matches.map(t => t.group))].map(group => <div class="tl-section" key={group}>
      <h3>{group}</h3><div class="tl-choices">
        {matches.filter(t => t.group === group).map(t => <button class="sitem" disabled={t.disabled}
          key={t.id} onClick={() => choose(t)}>
          <b>{t.label}</b><small>{t.disabled ? 'Planned' : t.planner ? 'Job compatible' : 'Library only'}</small>
        </button>)}
      </div>
    </div>)}
    {!matches.length && <p class="note empty">No matching type.</p>}
  </section>;
}

function ToolDetails({sec,schema,kind,row}: {sec:any, schema:Inventory, kind:ToolType, row:Values}) {
  const ops = !row.mine ? usedBy(row) : [];
  const groups = [
    {label:'Identification',fields:row.mine ? schema.about : schema.about.slice(0,1),data:row},
    {label:'Geometry',fields:geometry(kind,row),data:row},
    {label:'Default cutting recipe',fields:kind.recipe,data:row.recipe},
    ...(row.presets ?? []).map((p: any) => ({label:p.name,fields:kind.recipe,data:p.values})),
  ];
  const editable = !row.mine && kind.planner;
  const canEdit = (f:Field) => editable && !sec.inventory.readOnlyInJob.includes(f.key);
  const fields = configFields(groups.flatMap(g => g.fields.map((f:Field) => ({
    id:'shop-tools-'+f.key, label:f.label, value:get(g.data,f.key),
    required:editable && f.required && g.data === row,
  }))));
  return <div class={cx('tl-info',kind.planner && 'tl-drawn')}>
    {kind.planner && <div class="sdraw"><ToolDrawing t={row.projection ?? row} /></div>}
    <div class="tl-properties">
      {!row.mine && <p class="note">{editable ? 'Edits here affect this job only.' : 'Use the shop library to manage this type.'}
        {row.inShopToolPool && ' Included in this job’s shop selection.'}</p>}
      {!row.mine && <ConfigNeeds fields={fields}/>}
      {groups.map(g => {
        const visible:Field[] = g.fields.filter((f:Field) => canEdit(f) || get(g.data,f.key) != null);
        if (!visible.length) return null;
        return <div class="tl-section" key={g.label}>
          <h3>{g.label}</h3><div class="fields">
            {visible.map(f => {
              const id='shop-tools-'+f.key;
              const value=get(g.data,f.key);
              const entry=fields.get(id);
              const commit = (raw:string) => {
                const next = f.input === 'text' ? raw : raw.trim() ? Number(raw) : null;
                if (typeof next === 'number' && (!Number.isFinite(next) || next < 0)) return false;
                const patch = {[f.key]:next};
                editRecord(sec,row,g.data === row ? patch : {recipe:patch});
              };
              return <div key={f.key} class={cx('fld', ['text','segments'].includes(f.input) && 'wide')} data-missing={entry?.missing || undefined}>
                {canEdit(f) ? <>
                  <label for={id}>{f.label}<Required field={entry}/></label>
                  {f.input === 'text' ? <Input required={entry?.required} id={id} value={value ?? ''} onCommit={commit}/>
                    : <NumberBox required={entry?.required} id={id} unit={f.unit} value={String(value ?? '')} onCommit={commit}/>}
                </> : <>
                  <span class="label">{f.label}</span>
                  {f.input === 'segments' ? value.map((seg:any,i:number) => <span key={i}>
                    Ø{seg.lower_diameter} → Ø{seg.upper_diameter} × {seg.height} mm</span>) :
                    <span class="tl-value">{typeof value === 'number' ? Number(value.toPrecision(15)) : String(value)} {f.unit}</span>}
                </>}
              </div>;
            })}
          </div>
        </div>;
      })}
      {!row.mine && <div class="tl-section"><h3>Used in this job</h3>
        {ops.length ? <div class="chips">{ops.map(op => <span key={op.id} class="chip static">{op.n} · {op.name}</span>)}</div>
          : <span class="muted">None</span>}
      </div>}
    </div>
  </div>;
}
