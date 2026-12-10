// The angles a 3+2 roughing cuts from, in cutting order: one chip per
// angle of the machine's rotary axis, dragged to reorder, × to remove, a
// box to add one, and presets for four and two sides. Each angle is checked
// against the machine's reach as it is shown; one out of reach is marked.
import { useEffect, useState } from 'preact/hooks';
import { api } from '../../api.ts';
import { S, version } from '../../app/state.ts';
import { num } from '../../lib/format.ts';
import { Input, cx } from '../kit.tsx';

const PRESETS: [string, number[]][] = [['4 sides', [0, 90, 180, 270]], ['2 sides', [0, 180]]];

function label(o: any, axis: string) {
  if (o?.kind === 'rotary') return Object.entries(o).filter(([k]) => k !== 'kind').map(([k, v]) => `${k.toUpperCase()}${num(v, 1)}`).join(' ') || `${axis}0`;
  return o?.axis ? `Axis ${o.axis.map((v: number) => num(v, 2)).join(', ')}` : '?';
}

// Whether the machine reaches each angle, asked once per angle.
const reach = new Map<string, boolean>();
function useReach(op: any, list: any[]) {
  const [, set] = useState(0);
  useEffect(() => {
    for (const o of list) {
      const key = `${S.jobId}:${op.id}:${JSON.stringify(o)}`;
      if (reach.has(key)) continue;
      reach.set(key, true);
      api.axisPreview(S.jobId!, op.id, {orientation:o}).then((p) => { reach.set(key, p?.inTravel !== false); set((n) => n + 1); }).catch(() => {});
    }
  });
  return (o: any) => reach.get(`${S.jobId}:${op.id}:${JSON.stringify(o)}`) !== false;
}

export function Orientations({op, field, state, editable, onEdit}: {op: any, field: any, state: any, editable: boolean, onEdit: (field: any, value: any, reset?: boolean) => void}) {
  version.value;
  const axis = (S.job?.rotaryAxes ?? [])[0] ?? 'A';
  // Automatic: the server picks the angles; after planning they are the
  // visits it made, shown as chips. Editing or pinning them saves the list.
  const auto = state.value === 'auto';
  const chosen = (op.readouts?.visits ?? []).map((v: any) => v.orientation ?? (v.rotaryIndex ? {kind:'rotary', ...Object.fromEntries(Object.entries(v.rotaryIndex).map(([k, a]) => [k.toLowerCase(), a]))} : null)).filter(Boolean);
  const list: any[] = Array.isArray(state.value) ? state.value : auto ? chosen : [];
  const reached = useReach(op, list);
  const [drag, setDrag] = useState<number | null>(null);
  const save = (next: any[]) => next.length ? onEdit(field, next) : onEdit(field, {source:'calc'}, true);
  const angle = (a: number) => ({kind:'rotary', [axis.toLowerCase()]:a});
  const move = (from: number, to: number) => {
    if (from === to) return;
    const next = [...list];
    const [o] = next.splice(from, 1);
    next.splice(to, 0, o);
    save(next);
  };
  return <div class="angles">
    <div class="chips">
      {list.map((o, i) => <span key={i} class={cx('chip', !reached(o) && 'warn', drag === i && 'dragging')} draggable={editable}
        title={reached(o) ? 'Drag to change the cutting order' : 'Out of reach on this machine'}
        onDragStart={(e) => { setDrag(i); e.dataTransfer!.effectAllowed = 'move'; }}
        onDragOver={(e) => { if (drag != null) e.preventDefault(); }}
        onDrop={(e) => { e.preventDefault(); if (drag != null) move(drag, i); setDrag(null); }}
        onDragEnd={() => setDrag(null)}>
        <button type="button" tabIndex={-1}><span class="faint">{i + 1}</span> {label(o, axis)}</button>
        {editable && <button type="button" class="x" onClick={() => save(list.filter((_, j) => j !== i))} aria-label={`Remove ${label(o, axis)}`} title="Remove">×</button>}
      </span>)}
      {!list.length && <span class="faint">{auto ? 'Chosen when planned' : 'From the setup only'}</span>}
    </div>
    {editable && <div class="angles-add">
      <div class="box unit" style={{'--unit-w':'26px'} as any}>
        <Input class="num" value="" inputMode="decimal" placeholder={`+ ${axis} angle`} aria-label={`Add an ${axis} angle`}
          onCommit={(text) => { const a = Number(text.replace(',', '.')); if (text.trim() && Number.isFinite(a)) save([...list, angle(a)]); }} />
        <span class="u">°</span>
      </div>
      <button type="button" class="btn small quiet" aria-pressed={auto} title="The planner picks the angles by the stock they can reach"
        onClick={() => auto ? save(chosen) : onEdit(field, 'auto')}>Automatic</button>
      {PRESETS.map(([name, angles]) => <button key={name} type="button" class="btn small quiet" onClick={() => save(angles.map(angle))}>{name}</button>)}
    </div>}
  </div>;
}
