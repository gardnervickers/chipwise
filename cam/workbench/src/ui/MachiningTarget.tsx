import { useLayoutEffect, useMemo, useState } from 'preact/hooks';
import { num } from '../lib/format.ts';
import { surfacePatchPreview, type TargetInspection } from '../app/machiningTarget.ts';
import { openPanel } from '../app/select.ts';
import { S, viewport } from '../app/state.ts';
import type { TargetFact } from '../types.ts';
import { SURFACE_PATCH_COLOR } from '../../view/overlays.js';

function valueOf(fact: TargetFact, exact = false) {
  const {value, unit} = fact;
  const shown = typeof value === 'number' && !exact ? num(value, 4) : String(value);
  // Preserve small nonzero allowances and use a nonbreaking space before units.
  const text = typeof value === 'number' && value !== 0 && !Number(shown) ? String(value) : shown;
  return unit ? `${text}${unit === '°' ? '' : '\u00a0'}${unit}` : text;
}

function Facts({facts}: {facts: TargetFact[]}) {
  return <dl class="target-facts">
    {facts.map((fact, index) => {
      const value = valueOf(fact);
      const exact = valueOf(fact, true);
      return <div key={index}>
        <dt>{fact.label}</dt>
        <dd class={typeof fact.value === 'number' ? 'num' : undefined} title={value !== exact ? exact : undefined}>{value}</dd>
      </div>;
    })}
  </dl>;
}

export function MachiningTargetView({inspection, plannedZ}: {inspection: TargetInspection | null, plannedZ?: number}) {
  const target = inspection?.target;
  // A setup or part replacement can publish its target before the mesh
  // arrives. Wait for the viewport's geometry to match the snapshot.
  const mesh = S.sceneKey ? surfacePatchPreview(inspection) : null;
  const setup = target?.setup;
  const frame = S.job?.setups.find(row => row.id === setup)?.frame;
  useLayoutEffect(() => {
    const view = viewport;
    if (!view || !mesh || !setup || !frame) return;
    view.setSurfacePatches(setup, frame, mesh);
    return () => view.setSurfacePatches(null);
  }, [mesh, setup, frame]);
  const {common, named} = useMemo(() => {
    const groups = target?.groups.filter(group => group.facts.length) ?? [];
    return {common:groups.filter(group => !group.label), named:groups.filter(group => group.label)};
  }, [target]);
  const [open, setOpen] = useState(false);
  const [selected, setSelected] = useState({index:0, label:''});
  const index = named[selected.index]?.label === selected.label ? selected.index
    : Math.max(0, named.findIndex(group => group.label === selected.label));
  const browse = named.length > 3;
  if (!inspection) return null;
  const summary = <span class="target-summary">
    <strong>Machining target</strong>
    {inspection.target.summary && <span>{inspection.target.summary}</span>}
    {!!target?.surfacePatchCount && <span title={!target.surfacePatchMesh ? '3D preview unavailable' : undefined}>
      {mesh && <span aria-hidden="true" style={{color:SURFACE_PATCH_COLOR}}>● </span>}
      {target.surfacePatchCount} virtual {target.surfacePatchCount === 1 ? 'patch' : 'patches'}
    </span>}
    {inspection.provisional && <span class="target-provisional">Provisional</span>}
  </span>;
  if (!common.length && !named.length) return inspection.target.summary
    ? <div class="machining-target target-line">{summary}</div> : null;
  return <details class="machining-target" open={open} onToggle={event => setOpen(event.currentTarget.open)}>
    <summary>{summary}</summary>
    <div class="target-body">
      {common.map((group, i) => <Facts key={i} facts={group.facts} />)}
      {browse && <select class="target-select" aria-label="Target group" value={index}
        onChange={event => {
          const index = Number(event.currentTarget.value);
          setSelected({index, label:named[index].label!});
        }}>
        {named.map((group, i) => <option key={i} value={i}>{group.label}</option>)}
      </select>}
      {(browse ? named.slice(index, index + 1) : named).map((group, i) =>
        <section class="target-group" key={i}>
          {!browse && <h3>{group.label}</h3>}
          <Facts facts={group.facts} />
        </section>
      )}
      {target?.exterior && !inspection.provisional && <>
        {Number.isFinite(plannedZ) && <Facts facts={[
          {label:'Deepest planned cut Z · whole operation', value:plannedZ!, unit:'mm'},
        ]} />}
        {target.exterior.viseLimited && <p class="note">
          The vise limits exterior access. Pockets can run deeper.{' '}
          {!S.preview && <button type="button" class="link"
            onClick={() => openPanel({kind:'setup', id:target.setup, tab:'hold'})}>Review grip depth and clearance</button>}
        </p>}
      </>}
    </div>
  </details>;
}
