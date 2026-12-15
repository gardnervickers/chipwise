import { useMemo, useState } from 'preact/hooks';
import { num } from '../lib/format.ts';
import type { TargetInspection } from '../app/machiningTarget.ts';
import type { TargetFact } from '../types.ts';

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

export function MachiningTargetView({inspection}: {inspection: TargetInspection | null}) {
  const target = inspection?.target;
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
    </div>
  </details>;
}
