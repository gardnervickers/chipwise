import '../styles/createSetup.css';
import { useLayoutEffect, useRef, useState } from 'preact/hooks';
import { PREVIEW_OPEN } from '../api.ts';
import { needsPartBody } from '../../contracts/setuppanel.js';
import { S, version } from '../app/state.ts';
import { jobMachine } from '../app/machines.ts';
import { addSetup, availableSetupOffsets, setupCreationChoices } from '../app/setup.ts';
import type { SetupCreation } from '../app/setup.ts';
import { ConfigNeeds, Required, configFields } from './Config.tsx';
import type { ConfigField } from './Config.tsx';
import { IconButton, Select } from './kit.tsx';
import type { Choice } from './kit.tsx';

const automatic = 'auto';
const defaultOrigin = {ref:'stock', x:'min', y:'min', z:'stockTop'};

function SetupSelect({field, choices, onPick}: {
  field: ConfigField, choices: Choice[], onPick: (value: string) => void,
}) {
  return <div class="create-setup-field" data-missing={field.missing || undefined}>
    <label for={field.id}>{field.label}<Required field={field} /></label>
    <Select id={field.id} value={String(field.value ?? '')} choices={choices} required={field.required} onPick={onPick} />
  </div>;
}

export function CreateSetup({jobId, close, created, prerequisite}: {
  jobId: string, close: () => void, created: (id: string) => void, prerequisite: (kind: 'machine' | 'bodies') => void,
}) {
  version.value;
  const job = S.job!;
  const dialog = useRef<HTMLDialogElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  const pending = useRef(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState('');
  const [side, setSide] = useState('top');
  const [wcs, setWcs] = useState(automatic);
  const [fixture, setFixture] = useState(automatic);
  const [customOrigin, setCustomOrigin] = useState(false);
  const [origin, setOrigin] = useState(defaultOrigin);
  const choices = setupCreationChoices();
  const offsets = availableSetupOffsets(job, choices.wcs);
  const nextOffset = offsets[0]?.value;
  const machine = jobMachine();
  const blocked = S.preview ? 'preview' : !job.settings?.machine?.profileId ? 'machine' :
    needsPartBody(job, S.bodies) ? 'bodies' : null;
  const offsetTaken = wcs !== automatic && !offsets.some(choice => choice.value === wcs);
  const issue = !nextOffset ? 'All work offsets are in use.' :
    offsetTaken ? `Work offset ${wcs} is already in use. Choose another offset.` : '';
  const originKeys = ['ref', 'x', 'y', 'z'] as const;
  const originLabels = {ref:'Measured from', x:'X zero', y:'Y zero', z:'Z zero'};
  const fields = configFields([
    {id:'create-setup-side', label:'Model side up', value:side, required:true},
    {id:'create-setup-offset', label:'Work offset', value:wcs, required:true, present:!!nextOffset && !offsetTaken},
    {id:'create-setup-holding', label:'Workholding', value:fixture},
    ...originKeys.map(key => ({
      id:`create-setup-origin-${key}`, label:originLabels[key], value:origin[key], required:true, active:customOrigin,
    })),
  ]);

  useLayoutEffect(() => {
    const element = dialog.current!;
    element.showModal();
    element.querySelector<HTMLElement>('[data-start-focus], #create-setup-side, .create-setup-foot button')?.focus();
    return () => { if (element.open) element.close(); };
  }, []);

  const cancel = () => {
    if (pending.current) return;
    dialog.current?.close();
    close();
  };
  const choose = (kind: 'machine' | 'bodies') => {
    dialog.current?.close();
    prerequisite(kind);
  };
  const submit = async (event: SubmitEvent) => {
    event.preventDefault();
    if (pending.current || blocked || issue || [...fields.values()].some(field => field.missing)) return;
    pending.current = true;
    heading.current?.focus();
    setError('');
    setSaving(true);
    const draft: SetupCreation = {
      side,
      ...(wcs !== automatic ? {wcs} : {}),
      ...(fixture !== automatic ? {fixture} : {}),
      ...(customOrigin ? {origin} : {}),
    };
    const result = await addSetup(jobId, draft);
    if (!dialog.current?.open || S.jobId !== jobId) return;
    pending.current = false;
    if (result.id) {
      dialog.current.close();
      created(result.id);
    } else {
      setError(result.error || 'Setup creation failed. Try again.');
      setSaving(false);
    }
  };

  return <dialog class="create-setup" ref={dialog} aria-labelledby="create-setup-title"
    onKeyDown={event => event.stopPropagation()}
    onCancel={event => { event.preventDefault(); cancel(); }}>
    <form onSubmit={submit} aria-busy={saving}>
      <header class="create-setup-head">
        <div>
          <h2 ref={heading} id="create-setup-title" tabIndex={-1}>Create setup</h2>
          {machine && <p>{machine.name}</p>}
        </div>
        <IconButton icon="close" label="Close Create setup" disabled={saving} onClick={cancel} />
      </header>
      <div class="create-setup-body">
        {blocked ? <div class="create-setup-blocked">
          <p>{blocked === 'preview' ? PREVIEW_OPEN : blocked === 'machine' ? 'Choose a machine for this job.' : 'Choose which body to machine.'}</p>
          {blocked !== 'preview' && <button type="button" class="btn" data-start-focus onClick={() => choose(blocked)}>
            {blocked === 'machine' ? 'Choose machine' : 'Choose part body'}
          </button>}
        </div> : <fieldset disabled={saving} class="create-setup-controls">
          <ConfigNeeds fields={fields} />
          <section class="create-setup-section" aria-labelledby="create-setup-orientation">
            <h3 id="create-setup-orientation">Orientation</h3>
            <SetupSelect field={fields.get('create-setup-side')!} onPick={setSide}
              choices={choices.side.map(choice => choice.value === 'top' ? {...choice, label:'Top (as modeled)'} : choice)} />
            <p>After creating the setup, use WCS to pick a direction from the model{machine?.rotaryAxes?.length ? ' or set up the 4th axis' : ''}.</p>
          </section>
          <section class="create-setup-section" aria-labelledby="create-setup-zero">
            <h3 id="create-setup-zero">Work zero</h3>
            <SetupSelect field={fields.get('create-setup-offset')!} onPick={setWcs} choices={[
              {value:automatic, label:nextOffset ? `Automatic (${nextOffset})` : 'No free offset'},
              ...choices.wcs.map(choice => ({...choice, disabled:!offsets.includes(choice)})),
            ]} />
            <label class="check create-setup-custom">
              <input type="checkbox" checked={customOrigin} onChange={event => setCustomOrigin(event.currentTarget.checked)} />
              Choose where to set zero
            </label>
            {customOrigin && <div class="create-setup-origin">
              {originKeys.map(key => <SetupSelect key={key} field={fields.get(`create-setup-origin-${key}`)!}
                choices={choices[key]} onPick={value => setOrigin({...origin, [key]:value})} />)}
            </div>}
            <p>Pick a work zero on the model from WCS after creation.</p>
          </section>
          <div class="create-setup-section">
            <SetupSelect field={fields.get('create-setup-holding')!} onPick={setFixture}
              choices={[{value:automatic, label:'Job default'}, ...choices.fixture]} />
            {(fixture === 'clamps' || fixture === 'plate') && <p>Place and size the hardware in Workholding after creation.</p>}
          </div>
        </fieldset>}
        {(issue || error) && <p class="create-setup-error" role="alert">{issue || error}</p>}
      </div>
      <footer class="create-setup-foot">
        <button type="button" class="btn quiet" disabled={saving} onClick={cancel}>Cancel</button>
        <button type="submit" class="btn primary" disabled={saving || !!blocked || !!issue || [...fields.values()].some(field => field.missing)}>
          {saving ? 'Creating setup…' : 'Create setup'}
        </button>
      </footer>
    </form>
  </dialog>;
}
