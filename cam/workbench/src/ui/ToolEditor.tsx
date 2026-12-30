import { useLayoutEffect, useRef } from 'preact/hooks';
import { configFields, ConfigNeeds, Required } from './Config.tsx';
import { get, set } from '../lib/format.ts';
import { geometry, type Field, type Inventory, type ToolType, type Draft, type Values } from '../lib/toolInventory.ts';
import { Icon, cx } from './kit.tsx';

interface Props {
  schema: Inventory;
  kind: ToolType;
  draft: Draft;
  folders: string[];
  change: (values: Values) => void;
  save: () => void;
  cancel: () => void;
  busy: boolean;
  error: string;
}

const sectionKeys = ['lower_diameter','upper_diameter','height'];
const sectionLabels = ['Lower diameter','Upper diameter','Height'];
const keyOf = (key:string) => 'inventory-'+key.replaceAll('.','-');

export function InventoryEditor({schema,kind,draft,change,save,cancel,folders,busy,error}:Props) {
  const v = draft.values;
  const editor = useRef<HTMLFormElement>(null);
  const shape = geometry(kind, v);
  const inputs = [...schema.about,...shape].map(f => ({
    id:keyOf(f.key), label:f.label, value:get(v,f.key), required:f.required,
  }));
  const segments:Values[] = v.segments ?? [];
  const presets:Values[] = v.presets ?? [];
  const fields = configFields([
    ...inputs,
    ...segments.flatMap((segment,i) => sectionKeys.map((key,j) => ({
      id:keyOf('segments.'+i+'.'+key),label:`Section ${i+1} · ${sectionLabels[j]}`,
      value:segment[key],required:true,
    }))),
    ...presets.map((p,i) => ({id:keyOf('presets.'+i+'.name'),label:`Preset ${i+1} name`,value:p.name,required:true})),
  ]);
  const missing = [...fields.values()].some(f => f.missing);
  function patch(path:string, value:any) {
    const next = structuredClone(v);
    if (value === '' || value == null) {
      const parts = path.split('.');
      const key = parts.pop()!;
      const parent = parts.length ? get(next,parts.join('.')) : next;
      if (parent) delete parent[key];
    } else set(next,path,value);
    change(next);
  }
  function addPreset() {
    patch('presets',[...presets,{name:'',values:structuredClone(v.recipe ?? {})}]);
  }
  function promote(i:number) {
    const next = structuredClone(v);
    const [preset] = next.presets.splice(i,1);
    if (next.recipe && Object.keys(next.recipe).length) {
      next.presets.splice(i,0,{name:'Previous default',values:next.recipe});
    }
    next.recipe = preset.values;
    change(next);
  }
  function numeric(path:string,label:string,unit:string,input:string) {
    const id = keyOf(path), f = fields.get(id);
    return <div class="fld" key={path} data-missing={f?.missing || undefined}>
      <label for={id}>{label}<Required field={f}/></label>
      <div class="tl-number">
        <input class="input num" type="number" id={id} required={f?.required}
          value={get(v,path) ?? ''} step={input === 'integer' ? 1 : 'any'}
          min={input === 'signed' ? -360 : input === 'nonnegative' ? 0 : input === 'integer' ? 1 : 0.000001}
          max={input === 'angle' ? 180 : input === 'integer' ? 1000 : undefined}
          onInput={e => patch(path,e.currentTarget.value ? e.currentTarget.valueAsNumber : null)}/>
        {unit && <span>{unit}</span>}
      </div>
    </div>;
  }
  function text(path:string,label:string,options?:string[]) {
    const id = keyOf(path), f=fields.get(id);
    return <div key={path} class={cx('fld', (path === 'name' || path === 'notes') && 'wide')} data-missing={f?.missing || undefined}>
      <label for={id}>{label}<Required field={f}/></label>
      {options?.length ? <select class="input" id={id} required={f?.required} value={get(v,path) ?? ''}
        onChange={e => patch(path,e.currentTarget.value)}>
        <option value="">Choose…</option>
        {options.map(o => <option key={o} value={o}>{o}</option>)}
      </select> : <input class="input" id={id} value={get(v,path) ?? ''} required={f?.required}
        list={path === 'folder' ? 'tool-folders' : undefined}
        onInput={e => patch(path,e.currentTarget.value)}/>}
    </div>;
  }
  function control(f:Field,prefix='') {
    const path = prefix + f.key;
    if (f.input === 'segments') return <div key={path} class="fld wide">
      <span class="label">{f.label}<Required field={fields.get(keyOf(path))}/></span>
      {segments.map((_segment,i) => <div class="tl-segment" key={i}>
        {sectionKeys.map((key,j) => numeric('segments.'+i+'.'+key,sectionLabels[j],f.unit,'positive'))}
        <button type="button" class="btn quiet" aria-label={`Remove section ${i+1}`}
          onClick={() => patch(path,segments.filter((_,index) => i!==index))}><Icon name="trash"/></button>
      </div>)}
      <button id={keyOf(path)} type="button" class="btn" disabled={segments.length>=64}
        onClick={() => patch(path,[...segments,{}])}>Add section</button>
    </div>;
    return f.input==='text' || f.input==='choice' ? text(path,f.label,f.options)
      : numeric(path,f.label,f.unit,f.input);
  }

  useLayoutEffect(() => { editor.current?.querySelector<HTMLInputElement>('#inventory-name')?.focus(); },[]);
  return <form class="tl-main tl-editor" ref={editor}
    onSubmit={e => { e.preventDefault(); if (!missing && !busy) save(); }}
    onKeyDown={e => {
      if (e.key==='Escape') {
        e.stopPropagation();
        if (!busy && confirm('Discard the unsaved tool changes?')) cancel();
      }
    }}>
    <div class="tl-heading tl-save">
      <div class="tl-actions">
        <h2>{draft.sourceId ? 'Edit' : 'New'} · {kind.label}</h2>
        <span class="grow"/>
        <button class="btn" type="button" disabled={busy} onClick={cancel}>Cancel</button>
        <button class="btn primary" type="submit" disabled={busy || missing}>{busy ? 'Saving…' : 'Save tool'}</button>
      </div>
      {error && <p class="tl-error" role="alert">{error}</p>}
    </div>
    <p class="note">{kind.planner ? 'Job compatible. Existing job copies will stay unchanged.'
      : 'Library only. This tool cannot be assigned to an operation.'}</p>
    <ConfigNeeds fields={fields}/>
    <datalist id="tool-folders">{folders.map(folder => <option key={folder} value={folder}/>)}</datalist>
    <fieldset disabled={busy}>
      <div class="tl-section"><h3>Identification</h3>
        <div class="fields">{schema.about.map(f => control(f))}</div>
      </div>
      <div class="tl-section"><h3>Geometry</h3>
        <div class="fields">{shape.map(f => control(f))}</div>
      </div>
      {kind.recipe.length > 0 && <>
        <div class="tl-section"><h3>Default recipe</h3>
          <p class="note">{kind.planner ? 'Blank fields inherit the cutter’s starting values when saved. Check these values before cutting.'
            : 'Optional settings for this tool. Stored in the library.'}</p>
          <div class="fields">{kind.recipe.map(f => control(f,'recipe.'))}</div>
        </div>
        {presets.map((_preset,i) => <div key={i} class="tl-section">
          <h3>Preset {i+1}</h3>
          <div class="fields">
            {text('presets.'+i+'.name','Preset name')}
            {kind.recipe.map(f => control(f,'presets.'+i+'.values.'))}
          </div>
          <div class="tl-actions">
            <button class="btn" type="button" onClick={() => promote(i)}>Make default</button>
            <button class="btn danger" type="button" onClick={() => patch('presets',presets.filter((_,index) => i!==index))}>Remove preset</button>
          </div>
        </div>)}
        <button class="btn" type="button" onClick={addPreset}><Icon name="plus"/>Add preset</button>
      </>}
    </fieldset>
  </form>;
}
