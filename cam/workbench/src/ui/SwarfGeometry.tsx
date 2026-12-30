import { useEffect, useId, useState } from 'preact/hooks';
import { startPolylineStationPick, targetsOf } from '../app/picking.ts';
import { geometryTargets, geometryItems } from '../app/geometry.ts';
import { S } from '../app/state.ts';
import { configFields, Required } from './Config.tsx';
import { IconButton } from './kit.tsx';
import { pointOnRail, sameSwarfRails, swapSwarfRails, type RailPoint, type StationPair } from '../lib/swarfGeometry.ts';

function pointLabel(point: RailPoint) {
  return point.map((v) => Number(v.toFixed(4))).join(', ');
}

export function SwarfGuides({op, disabled}: {op: any, disabled: boolean}) {
  const id = useId();
  const [lowerStation, setLower] = useState('');
  const [upperStation, setUpper] = useState('');
  const [editing, setEditing] = useState<{index: number, original: string} | null>(null);
  const targets = targetsOf(op);
  const {chains} = geometryItems(op);
  const rails: RailPoint[][] | undefined = op.resolvedTargets?.swarfRails;
  const synced = !S.job?.planning && rails?.length === 2 && sameSwarfRails(chains, op.resolvedTargets?.chains ?? []);
  // Choosing Manual opens the editor. Only a complete first pair changes the job.
  const [starting, setStarting] = useState(false);
  const savedManual = targets.swarf?.mode === 'manual';
  const manual = savedManual || starting;
  const pairs: StationPair[] = savedManual ? targets.swarf.pairs : [];
  const existing = editing && pairs[editing.index];
  const samePair = Boolean(existing && JSON.stringify(existing) === editing?.original);
  const save = (next: any) => geometryTargets(op, {targets:next});
  const savePairs = (next: StationPair[]) => {
    setStarting(false);
    save({...targets, swarf:next.length ? {mode:'manual', pairs:next} : {mode:'directed'}});
  };
  const point = (rail: RailPoint[], text: string, before?: RailPoint) => text.trim() ? pointOnRail(rail, Number(text) / 100) : before ?? null;
  const lower = synced ? point(rails![0], lowerStation, samePair && existing ? existing.lower : undefined) : null;
  const upper = synced ? point(rails![1], upperStation, samePair && existing ? existing.upper : undefined) : null;
  const complete = chains.length === 2;
  const closed = complete && chains.every((c) => c.closed);
  const stationInputs = [
    {role:'Lower', text:lowerStation, set:setLower},
    {role:'Upper', text:upperStation, set:setUpper},
  ];
  // An empty next pair is optional once one is saved. While editing,
  // a blank station retains that side of the saved pair.
  const fields = configFields(stationInputs.map(({role, text}) => ({
    id:id + '-' + role, label:role + ' station (%)', value:text,
    active:complete && manual && !!synced && !disabled,
    required:!samePair && (!pairs.length || stationInputs.some(s => s.text.trim())),
  })));
  const reset = () => { setEditing(null); setLower(''); setUpper(''); };
  // Unsaved percentages are relative to these particular directed rails.
  useEffect(() => { reset(); setStarting(false); }, [op.id, S.job?.rev, JSON.stringify(chains)]);
  const clear = () => {
    const next = {...targets};
    delete next.chains;
    delete next.chainSource;
    delete next.chainUses;
    delete next.swarf;
    reset();
    save(next);
  };
  if (!chains.length) return null;
  return <>
    <div class="acts">
      {complete && !targets.chainSource && <button type="button" class="btn small" disabled={disabled} onClick={() => {
        reset();
        save(swapSwarfRails(targets, chains));
      }}>Swap guides</button>}
      <button type="button" class="btn small" disabled={disabled} onClick={clear}>Remove {chains.length === 1 ? 'guide' : 'guide pair'}</button>
    </div>
    {complete && <div class="fld">
      <label for={`${id}-method`}>Synchronization</label>
      <select id={`${id}-method`} class="input" disabled={disabled} value={manual ? 'manual' : 'directed'}
        onChange={(e) => {
          reset();
          if (e.currentTarget.value === 'manual') setStarting(true);
          else if (savedManual) savePairs([]);
          else setStarting(false);
        }}>
        <option value="directed">Normalized length</option>
        <option value="manual">Manual pairs</option>
      </select>
    </div>}
    {complete && manual && <fieldset disabled={disabled} class="guide-stations">
      {pairs.map((pair, index) => <div class="fld wide" key={index}>
        <span class="flabel">{closed && index === 0 ? 'Seam' : `Pair ${index + 1}`} · {pointLabel(pair.lower)} → {pointLabel(pair.upper)}</span>
        <div class="acts">
          <button type="button" class="btn small" aria-label={`Edit pair ${index + 1}`} aria-pressed={samePair && index === editing?.index} onClick={() => {
            reset();
            setEditing({index, original:JSON.stringify(pair)});
          }}>Edit</button>
          {closed && index > 0 && <button type="button" class="btn small" onClick={() => {
            reset();
            savePairs([...pairs.slice(index), ...pairs.slice(0, index)]);
          }}>Start here</button>}
          <button type="button" class="btn small" aria-label={`Remove pair ${index + 1}`} onClick={() => {
            reset();
            savePairs(pairs.filter((_, i) => i !== index));
          }}>Remove</button>
        </div>
      </div>)}
      {stationInputs.map(({role, text, set}, index) => {
        const key = `${id}-${role}`;
        const field = fields.get(key);
        return <div class="fld" key={role} data-missing={field?.missing || undefined}>
          <label for={key}>{role} station (%)<Required field={field} /></label>
          <div class="ctl">
            <input id={key} required={field?.required} class="input" type="number" min="0" max="100" step="any" disabled={!synced} value={text} onInput={(e) => set(e.currentTarget.value)} />
            <IconButton icon="target" small label={`Pick ${role.toLowerCase()} station`} disabled={!synced}
              pressed={S.valuePick?.key === key} onClick={() => startPolylineStationPick(op, key, rails![index], (fraction) => set(String(100 * fraction)))} />
          </div>
        </div>;
      })}
      <div class="acts">
        <button type="button" class="btn small" disabled={!lower || !upper || Boolean(editing && !samePair)} onClick={() => {
          if (!lower || !upper || editing && !samePair) return;
          savePairs(editing ? pairs.map((pair, i) => i === editing.index ? {lower, upper} : pair) : [...pairs, {lower, upper}]);
          reset();
        }}>{editing ? 'Apply pair' : closed && !pairs.length ? 'Set seam pair' : 'Add pair'}</button>
        {editing && <button type="button" class="btn small" onClick={reset}>Cancel</button>}
      </div>
    </fieldset>}
  </>;
}
