// Show the complete selection, existing work and methods that explicitly
// accept all picks. The operator chooses one method and then its cutter.
import '../../styles/adder.css';
import { machinedBy, selectionKinds } from '../../../contracts/features.js';
import { S, litSig, version, viewport } from '../../app/state.ts';
import { select, setSelection } from '../../app/select.ts';
import { featureById, selectionFaces } from '../../app/picking.ts';
import { featureLabel } from '../../app/inspect.ts';
import { draftToolpath } from '../../app/construct.ts';
import { machineNeed, pickerName } from '../../../contracts/adder.js';
import { IconButton, cx } from '../kit.tsx';

const lightFeature = (id: string | null) => viewport.setHighlight(selectionFaces(), id ? featureById(id)?.faces ?? [] : []);

export function SelectionPane() {
  version.value;
  const lit = litSig.value;
  const sel = S.sel;
  if (!sel || !S.manifest || !S.job) return null;
  const picked = sel.ids.map(featureById).filter(Boolean);
  const by = [...new Map(picked.flatMap((f: any) => machinedBy(S.job, f)).map(({op}: any) => [op.id, S.doc?.ops.get(op.id) ?? op])).values()] as any[];
  const names = picked.map((f: any) => featureLabel(S.manifest, f));
  const first = names.at(-1);
  const manifest = S.manifest;
  const job = S.job;
  const kinds = selectionKinds(manifest, picked);
  return <>
    <div class="phead">
      <h2>{first ? `${first.name}${first.dims ? ` ${first.dims}` : ''}` : 'Selection'}{names.length > 1 && <small>+ {names.length - 1} more</small>}</h2>
      <IconButton icon="close" label="Close" onClick={() => setSelection(null)} />
    </div>
    <div class="pbody selpane">
      <div class="sec">
        <span class="label">Selected</span>
        <div class="chips">
          {picked.map((f: any, k: number) => <span key={f.id} class={cx('chip', lit.includes(f.id) && 'lit')}
            onPointerEnter={() => lightFeature(f.id)} onPointerLeave={() => lightFeature(null)}>
            <button type="button" onFocus={() => lightFeature(f.id)} onBlur={() => lightFeature(null)}>{names[k].name}</button>
            <button type="button" class="x" aria-label={`Take ${names[k].name} out`} title="Take it out"
              onClick={() => { lightFeature(null); setSelection(sel.setup, sel.ids.filter((id: string) => id !== f.id)); }}>×</button>
          </span>)}
        </div>
      </div>
      {by.length > 0 && <div class="sec">
        <span class="label">Machined by</span>
        <div class="stack">
          {by.map((op) => <button type="button" key={op.id} class="opt" onClick={() => { setSelection(null); select(op.id); }}>
            <span class="n">{op.n}</span><span><b>{op.name}</b><small>{op.toolDescription ?? ''}</small></span>
          </button>)}
        </div>
      </div>}
      <div class="sec">
        <span class="label">Add a toolpath</span>
        <div class="stack">{kinds.map((kind: any) => {
          const available = manifest.availability(kind.id);
          const reason = available.available ? machineNeed(kind, job.rotaryAxes, job.rigidTap !== false) : available.why;
          return <button type="button" class="opt" key={kind.id} disabled={!available.available || Boolean(reason)}
            onClick={() => draftToolpath(sel.setup, kind.id, picked)}>
            <span><b>{pickerName(kind)}</b><small>{reason || kind.picker?.summary}</small></span>
          </button>;
        })}</div>
        {!kinds.length && <p class="note">No toolpath accepts this selection.</p>}
      </div>
    </div>
  </>;
}
