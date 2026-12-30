import '../styles/machine-library.css';
import { useEffect, useLayoutEffect, useRef, useState } from 'preact/hooks';
import { deleteMachine, saveMachine, selectMachine, type Machine, type MachineInput, type MachineOverrides } from '../app/machines.ts';
import { guardShop, pickShopRecord } from '../app/shop.ts';
import { S } from '../app/state.ts';
import { num } from '../lib/format.ts';
import { ConfigNeeds, Required, configFields } from './Config.tsx';
import { Drawing } from './drawings.tsx';
import { Icon } from './kit.tsx';

const numericFields = [
  {key:'powerKw', label:'Spindle power', unit:'kW'},
  {key:'rpmMin', label:'Minimum spindle speed', unit:'rpm'},
  {key:'rpmMax', label:'Maximum spindle speed', unit:'rpm'},
  {key:'maxFeed', label:'Maximum cutting feed', unit:'mm/min'},
] as const;

type NumericKey = typeof numericFields[number]['key'];
type BlendMode = 'base' | 'tolerance' | 'unbounded';
type Draft = {
  id?: string;
  version?: string;
  name: string;
  base: string;
  numbers: Record<NumericKey, string>;
  rigidTap: 'base' | 'yes' | 'no';
  blendMode: BlendMode;
  blend: string;
};

const raw = (value?: number) => value == null ? '' : String(value);
const axes = (m: Machine) => ['X', 'Y', 'Z', ...(m.rotaryAxes ?? [])].join(' ');
function travel({travelX, travelY, travelZ}: Machine) {
  if (travelX == null || travelY == null || travelZ == null) return 'Unspecified by profile';
  return [travelX, travelY, travelZ].map(value => num(value, 2)).join(' × ') + ' mm';
}
const blendValue = (value?: number | 'unbounded') => typeof value === 'number' ? `${num(value, 4)} mm` : 'No limit';

function begin(machine?: Machine, copy = false): Draft {
  const over = machine?.overrides ?? {};
  return {
    id: copy ? undefined : machine?.id,
    version: copy ? undefined : machine?.version,
    name: machine ? copy ? `${machine.name} (copy)` : machine.name : '',
    base: machine?.base ?? machine?.id ?? '',
    numbers: {powerKw:raw(over.powerKw), rpmMin:raw(over.rpmMin), rpmMax:raw(over.rpmMax), maxFeed:raw(over.maxFeed)},
    rigidTap: over.rigidTap == null ? 'base' : over.rigidTap ? 'yes' : 'no',
    blendMode: over.cornerBlendMm === 'unbounded' ? 'unbounded' : over.cornerBlendMm == null ? 'base' : 'tolerance',
    blend: typeof over.cornerBlendMm === 'number' ? raw(over.cornerBlendMm) : '',
  };
}

function jobMatches(machine: Machine): boolean {
  if (!machine.mine) return true;
  const settings = S.job?.settings?.machine;
  return settings?.shopName === machine.name && settings?.profileId === machine.base
    && [...numericFields.map(f => f.key), 'rigidTap', 'cornerBlendMm'].every(key =>
      (settings?.[key] ?? null) === (machine.overrides?.[key as keyof MachineOverrides] ?? null));
}

export function MachineLibrary({list, cur, used}: {sec: any, list: Machine[], cur?: Machine, used: Set<string>}) {
  const [draft, setDraft] = useState<Draft | null>(null);
  const [deleting, setDeleting] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const bases = list.filter(m => !m.mine);
  const nameInput = useRef<HTMLInputElement>(null);
  const confirmation = useRef<HTMLButtonElement>(null);
  const sidebar = useRef<HTMLElement>(null);
  useLayoutEffect(() => {
    if (!draft) sidebar.current?.querySelector('.sitem[aria-pressed="true"]')?.scrollIntoView({block:'nearest'});
  }, [cur?.id, Boolean(draft)]);
  useEffect(() => { if (draft) nameInput.current?.focus(); }, [Boolean(draft)]);
  useEffect(() => { if (deleting) confirmation.current?.focus(); }, [deleting]);
  useEffect(() => {
    if (!draft && !busy) return;
    guardShop(() => {
      if (!busy) setError('Save or cancel the machine edit before leaving.');
      return false;
    });
    return () => guardShop(null);
  }, [Boolean(draft), busy]);

  function cancel() {
    setDraft(null);
    setDeleting(false);
    setError('');
  }

  function openEditor(machine?: Machine, copy = false) {
    setDraft(begin(machine, copy));
    setDeleting(false);
    setError('');
  }

  async function complete(write: () => Promise<unknown>) {
    setBusy(true);
    setError('');
    try {
      await write();
      cancel();
    } catch (e) {
      setError(e instanceof Error ? e.message : 'The Shop request failed.');
    } finally {
      setBusy(false);
    }
  }

  const chosenId = S.job?.settings?.machine?.shopId;
  const missing = chosenId && Array.isArray(S.shop.store.machines) && !list.some(machine => machine.id === chosenId);
  const current = Boolean(cur && used.has(cur.id));
  const sameAsJob = Boolean(current && cur && jobMatches(cur));
  const row = (m: Machine) => <button key={m.id} type="button" class="sitem" aria-pressed={m.id === cur?.id && !draft}
    disabled={busy || Boolean(draft) || deleting} onClick={() => { cancel(); pickShopRecord(m.id); }}>
    <b><span>{m.name}</span>{used.has(m.id) && <span class="tag info">In this job</span>}</b>
    <small>{axes(m)} · {m.rpmMax ?? '—'} rpm maximum</small>
  </button>;

  return <>
    <aside ref={sidebar} class="slist ml-list" aria-label="Machine profiles">
      <div class="ml-list-top"><button type="button" class="btn primary" disabled={busy || Boolean(draft) || deleting} onClick={() => openEditor()}>
        <Icon name="plus" />New machine
      </button></div>
      {list.some(m => m.mine) && <><h2>My machines</h2>{list.filter(m => m.mine).map(row)}</>}
      <h2>Library profiles</h2>
      {bases.map(row)}
    </aside>
    <section class="ml-detail" aria-label="Machine details" onKeyDown={e => {
      if (e.key !== 'Escape' || (!draft && !deleting)) return;
      e.stopPropagation();
      if (!busy) cancel();
    }}>
      {missing && <p class="callout ml-status" role="status">
        This job uses its saved settings for {S.job?.settings.machine.shopName ?? chosenId}. Its Shop entry was removed.
      </p>}
      {draft ? <MachineEditor draft={draft} amend={setDraft} nameInput={nameInput} bases={bases} busy={busy} error={error} cancel={cancel}
        save={(data) => void complete(() => saveMachine(draft.id, draft.version, data))} showError={setError} />
        : cur ? <>
          <div class="ml-head">
            <h2>{cur.name}</h2>
            <span class={cur.mine ? 'tag mine' : 'tag'}>{cur.mine ? 'My machine' : 'Library profile'}</span>
            {current && <span class="tag info">In this job</span>}
          </div>
          {cur.mine && <p class="note">Based on {bases.find(m => m.id === cur.base)?.name ?? cur.base}</p>}
          {cur.baseAvailable === false && <p class="callout bad">The base profile is unavailable. Choose an available profile to create another machine.</p>}
          {current && !sameAsJob && <p class="note">This job has different settings. Apply this version to replace its saved settings.</p>}
          <div class="ml-actions">
            {S.job && !sameAsJob && <button type="button" class="btn primary" disabled={busy || deleting || cur.baseAvailable === false}
              onClick={() => void selectMachine(cur.id)}>{current ? 'Apply to this job' : 'Use for this job'}</button>}
            {cur.mine
              ? <button type="button" class="btn" disabled={busy || deleting || cur.baseAvailable === false} onClick={() => openEditor(cur)}><Icon name="edit" />Edit machine</button>
              : <button type="button" class="btn" onClick={() => openEditor(cur, true)}><Icon name="copy" />Customize a copy</button>}
            {cur.mine && !deleting && <button type="button" class="btn danger" onClick={() => { setError(''); setDeleting(true); }}>
              <Icon name="trash" />Delete machine
            </button>}
          </div>
          {deleting && <div class="ml-confirm" role="group" aria-label="Confirm machine deletion">
            <p>Remove {cur.name} from the Shop? Existing jobs will keep the machine settings they saved.</p>
            <div class="ml-actions">
              <button type="button" class="btn" ref={confirmation} disabled={busy} onClick={cancel}>Cancel</button>
              <button type="button" class="btn danger" disabled={busy} onClick={() => void complete(() => deleteMachine(cur))}>Delete from Shop</button>
            </div>
          </div>}
          {error && <p class="callout bad" role="alert">{error}</p>}
          <div class="ml-overview">
            <Capabilities machine={cur} />
            {cur.travelX != null && <Drawing kind="machine" record={cur} />}
          </div>
          <h3>Spindle and cutting limits</h3>
          <dl class="ml-metrics">
            {numericFields.map(f => <div key={f.key}><dt>{f.label}</dt><dd>{cur[f.key] == null ? '—' : `${num(cur[f.key], 4)} ${f.unit}`}</dd></div>)}
            <div><dt>Rigid tapping</dt><dd>{cur.rigidTap ? 'Supported' : 'Unavailable'}</dd></div>
            <div><dt>Corner blending</dt><dd>{blendValue(cur.cornerBlendMm)}</dd></div>
          </dl>
          {cur.description && <p class="note">{cur.description}</p>}
        </> : <p class="note">Select a machine profile.</p>}
    </section>
  </>;
}

function Capabilities({machine}: {machine: Machine}) {
  return <div>
    <h3>Machine configuration</h3>
    <dl class="ml-metrics">
      <div><dt>Axes</dt><dd>{axes(machine)}</dd></div>
      <div><dt>Travel (X × Y × Z)</dt><dd>{travel(machine)}</dd></div>
      {machine.rotaryAxes?.length ? <div><dt>Tool center point control</dt><dd>{machine.tcp ? 'Supported' : 'Unavailable'}</dd></div> : null}
      {machine.rapid != null && <div><dt>Rapid rate</dt><dd>{num(machine.rapid, 2)} mm/min</dd></div>}
      {machine.toolSlots != null && <div><dt>Tool slots</dt><dd>{machine.toolSlots}</dd></div>}
      {machine.toolChangeSeconds != null && <div><dt>Tool change time</dt><dd>{machine.toolChangeSeconds} s</dd></div>}
    </dl>
  </div>;
}

function MachineEditor({draft, amend, nameInput, bases, busy, error, cancel, save, showError}: {
  draft: Draft, amend: (draft: Draft) => void, nameInput: {current: HTMLInputElement | null},
  bases: Machine[], busy: boolean, error: string, cancel: () => void,
  save: (input: MachineInput) => void, showError: (error: string) => void,
}) {
  const base = bases.find(m => m.id === draft.base);
  const needsLimit = draft.blendMode === 'tolerance';
  const fields = configFields([
    {id:'machine-name', label:'Machine name', value:draft.name, required:true},
    {id:'machine-base', label:'Base machine profile', value:draft.base, required:true, present:Boolean(base)},
    {id:'machine-blend', label:'Corner blending tolerance', value:draft.blend, required:true, active:needsLimit},
  ]);
  const missing = (id: string) => fields.get(id)?.missing || undefined;

  function submit() {
    const firstMissing = [...fields.values()].find(field => field.missing);
    if (firstMissing || !base) {
      document.getElementById(firstMissing?.id ?? 'machine-base')?.focus();
      return;
    }
    const data: MachineInput = {name:draft.name.trim(), base:base.id};
    for (const {key, label} of numericFields) {
      const text = draft.numbers[key].trim();
      if (!text) continue;
      const value = Number(text.replace(',', '.'));
      if (!Number.isFinite(value) || value <= 0) {
        showError(`${label} must be a positive number.`);
        document.getElementById(`machine-${key}`)?.focus();
        return;
      }
      data[key] = value;
    }
    if ((data.rpmMin ?? base.rpmMin ?? 0) > (data.rpmMax ?? base.rpmMax ?? Infinity)) {
      showError('Minimum spindle speed must be at most maximum spindle speed.');
      document.getElementById('machine-rpmMin')?.focus();
      return;
    }
    if (draft.rigidTap !== 'base') data.rigidTap = draft.rigidTap === 'yes';
    if (draft.blendMode === 'unbounded') data.cornerBlendMm = 'unbounded';
    if (needsLimit) {
      const tolerance = Number(draft.blend.trim().replace(',', '.'));
      if (!Number.isFinite(tolerance) || tolerance <= 0) {
        showError('Corner blending tolerance must be a positive number in mm.');
        document.getElementById('machine-blend')?.focus();
        return;
      }
      data.cornerBlendMm = tolerance;
    }
    save(data);
  }

  return <form class="ml-editor" noValidate onSubmit={e => { e.preventDefault(); if (!busy) submit(); }}>
    <h2>{draft.id ? 'Edit machine' : 'New machine'}</h2>
    <ConfigNeeds fields={fields} />
    {error && <p class="callout bad" role="alert">{error}</p>}
    <fieldset disabled={busy}>
      <div class="ml-grid">
        <div class="fld" data-missing={missing('machine-name')}>
          <label for="machine-name">Machine name <Required field={fields.get('machine-name')} /></label>
          <input class="input" id="machine-name" ref={nameInput} value={draft.name} maxLength={120} required
            onInput={e => amend({...draft, name:e.currentTarget.value})} />
        </div>
        <div class="fld" data-missing={missing('machine-base')}>
          <label for="machine-base">Base machine profile <Required field={fields.get('machine-base')} /></label>
          <select class="input" id="machine-base" value={draft.base} required disabled={Boolean(draft.id)}
            onChange={e => amend({...draft, base:e.currentTarget.value})}>
            <option value="">Choose a profile</option>
            {bases.map(m => <option key={m.id} value={m.id}>{m.name}</option>)}
          </select>
        </div>
      </div>
      {base && <>
        <Capabilities machine={base} />
        <p class="note">The base profile supplies axes, travel, rapids and tool changes.</p>
        <h3>Spindle and cutting limits</h3>
        <div class="ml-grid">
          {numericFields.map(({key, label, unit}) => <div class="fld" key={key}>
            <label for={`machine-${key}`}>{label} ({unit})</label>
            <input class="input" id={`machine-${key}`} inputMode="decimal" value={draft.numbers[key]}
              placeholder={base[key] == null ? 'Use base profile' : `Base ${base[key]}`}
              onInput={e => amend({...draft, numbers:{...draft.numbers, [key]:e.currentTarget.value}})} />
          </div>)}
          <div class="fld">
            <label for="machine-rigid">Rigid tapping</label>
            <select class="input" id="machine-rigid" value={draft.rigidTap}
              onChange={e => amend({...draft, rigidTap:e.currentTarget.value as Draft['rigidTap']})}>
              <option value="base">Use base profile ({base.rigidTap ? 'supported' : 'unavailable'})</option>
              <option value="yes">Supported</option>
              <option value="no">Unavailable</option>
            </select>
          </div>
          <div class="fld">
            <label for="machine-blend-mode">Corner blending</label>
            <select class="input" id="machine-blend-mode" value={draft.blendMode}
              onChange={e => amend({...draft, blendMode:e.currentTarget.value as BlendMode})}>
              <option value="base">Use base profile ({blendValue(base.cornerBlendMm)})</option>
              <option value="tolerance">Set tolerance</option>
              <option value="unbounded">No limit</option>
            </select>
          </div>
          {needsLimit && <div class="fld" data-missing={missing('machine-blend')}>
            <label for="machine-blend">Corner blending tolerance (mm) <Required field={fields.get('machine-blend')} /></label>
            <input class="input" id="machine-blend" inputMode="decimal" value={draft.blend} required
              onInput={e => amend({...draft, blend:e.currentTarget.value})} />
          </div>}
        </div>
      </>}
    </fieldset>
    <div class="ml-actions">
      <button type="button" class="btn" onClick={cancel} disabled={busy}>Cancel</button>
      <button type="submit" class="btn primary" disabled={busy}>{busy ? 'Saving…' : 'Save machine'}</button>
    </div>
  </form>;
}
