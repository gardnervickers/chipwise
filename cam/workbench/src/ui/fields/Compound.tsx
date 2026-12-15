// Controls for compound values: a cutting boundary, a height band, avoid
// zones, a containment rectangle and the operation heights. Each is chosen
// by the value's own type (the field's widget), never by the toolpath kind
// that carries it. The logic (parts, read, has, toggle, pick) lives in
// ui/compound.js; these draw it. A change gathers the control's parts and
// asks `read` for the new value: a value, a reset, nothing new, or a draft
// with a note while the entry is incomplete.
import { geometryRole } from '../../../contracts/geometry.js';
import { compound } from '../../../contracts/compound.js';
import { heightLevels, levelText, radial } from '../../../contracts/planes.js';
import { S, redraw } from '../../app/state.ts';
import { opAction } from '../../app/edits.ts';
import { num } from '../../lib/format.ts';
import { Input, NumberBox, cx } from '../kit.tsx';
import { Crosshair } from './Fields.tsx';
import { FieldHelp } from './FieldHelp.tsx';

export interface CompoundCtx {
  op: any;
  field: any;
  state: any;
  editable: boolean;
  bounds: any;
  kind: any;
  onEdit: (field: any, value: any, reset?: boolean) => void;
}

const RECT: [string, string][] = [['minX', 'Min X'], ['maxX', 'Max X'], ['minY', 'Min Y'], ['maxY', 'Max Y']];
const RETRACTION: [string, string][] = [['', 'Automatic'], ['minimum', 'Stay low between passes'], ['full', 'Up to retract between passes']];
const CHAMFER = new Set(['chamferWidth', 'chamferDiameter']);
const SELECTION = 'selection';
const shown = (v: any) => v == null || v === '' ? '' : Number.isFinite(Number(v)) ? num(Number(v), 3) : String(v);
const fromBounds = (b: any) => b ? {minX:b.min[0], maxX:b.max[0], minY:b.min[1], maxY:b.max[1]} : {};

function ctxOf(c: CompoundCtx) {
  return {bounds:c.bounds, kind:c.kind, readouts:c.op.readouts};
}

const draftKey = (c: CompoundCtx) => `${c.op.id}:${c.field.key}`;

// The parts the control shows: the draft being typed, else the value's.
function partsOf(c: CompoundCtx, control: any) {
  return S.drafts.get(draftKey(c))?.parts ?? control.parts?.(c.state, ctxOf(c)) ?? {};
}

// One part changed (or an action such as clear): commit, keep a draft, or
// hand the value back to the plan.
function change(c: CompoundCtx, control: any, patch: Record<string, any>) {
  const parts = {...partsOf(c, control), ...patch};
  const result = control.read(parts, c.state, ctxOf(c));
  const key = draftKey(c);
  if (result.draft) {
    S.drafts.set(key, {parts:result.draft, error:result.error});
    redraw();
    return;
  }
  S.drafts.delete(key);
  if (result.reset) c.onEdit(c.field, {source:'calc'}, true);
  else if (result.value !== undefined) c.onEdit(c.field, result.value);
  else redraw();
}

function partHelp(c: CompoundCtx, part: string) {
  const parts = c.field.partHelp;
  const help = parts?.[part] ?? parts?.[part.slice(part.lastIndexOf('.') + 1)];
  const id = `f-${c.op.id}-${c.field.key}-${part}`;
  const description = help ? id + '-help' : undefined;
  return {id, description, card: description && <FieldHelp id={description} help={help} />};
}

function Part({c, control, part, label, unit = 'mm', placeholder}: {c: CompoundCtx, control: any, part: string, label: string, unit?: string, placeholder?: any}) {
  const p = partsOf(c, control);
  const {id, description, card} = partHelp(c, part);
  return <div class="fld"><label for={id}>{label}</label>{card}
    <NumberBox id={id} describedBy={description} value={shown(p[part])} unit={unit} placeholder={placeholder == null || placeholder === '' ? '' : shown(placeholder)} disabled={!c.editable}
      onCommit={(text) => { if (text !== shown(p[part])) change(c, control, {[part]:text}); }} />
  </div>;
}

function PartSelect({c, control, part, label, list}: {c: CompoundCtx, control: any, part: string, label: string, list: [string, string][]}) {
  const p = partsOf(c, control);
  const {id, description, card} = partHelp(c, part);
  return <div class="fld"><label for={id}>{label}</label>{card}
    <select id={id} aria-describedby={description} class="input" disabled={!c.editable} value={p[part] ?? ''} onChange={(e) => change(c, control, {[part]:(e.currentTarget as HTMLSelectElement).value})}>
      {list.map(([v, l]) => <option key={v} value={v}>{l}</option>)}
    </select>
  </div>;
}

const Error = ({c}: {c: CompoundCtx}) => {
  const error = S.drafts.get(draftKey(c))?.error;
  return error ? <p class="note bad">{error}</p> : null;
};

function Boundary({c}: {c: CompoundCtx}) {
  const control = compound.boundary;
  const p = partsOf(c, control);
  const saved = c.state.value?.source;
  const sources = control.sources.filter(([k]) => k !== 'edgeLoop' || saved?.kind === 'edgeLoop')
    .map(([k, l]) => [k, k === 'edgeLoop' ? `${l} · ${saved.edges?.length ?? 0} edges` : l] as [string, string]);
  const stockContours = geometryRole(c.kind?.schema?.targets, 'stockOutline');
  const cutter = stockContours ? control.cutters.filter(([key]) => key !== 'on') : control.cutters;
  return <div class="fields">
    <PartSelect c={c} control={control} part="mode" label="Limit" list={sources} />
    {p.mode === 'rectangle' && RECT.map(([k, l]) => <Part key={k} c={c} control={control} part={k} label={l} />)}
    {p.mode !== 'none' && <>
      <PartSelect c={c} control={control} part="cutter" label="Tool containment" list={cutter} />
      <Part c={c} control={control} part="offset" label="Additional offset" />
    </>}
    <Error c={c} />
  </div>;
}

function Height({c}: {c: CompoundCtx}) {
  const control = compound.height;
  const b = c.bounds;
  return <div class="fields">
    <Part c={c} control={control} part="bottom" label="Lowest Z" placeholder={b?.min[2]} />
    <Part c={c} control={control} part="top" label="Highest Z" placeholder={b?.max[2]} />
    <Error c={c} />
  </div>;
}

export function Containment({c}: {c: CompoundCtx}) {
  const control = compound.containment;
  const b: any = fromBounds(c.bounds);
  return <div class="fields">
    {RECT.map(([k, l]) => <Part key={k} c={c} control={control} part={k} label={l} placeholder={b[k]} />)}
    <Error c={c} />
  </div>;
}

const zoneShape = (zone: any) => {
  const faces = zone.faces ?? zone.geometry?.faces;
  if (Array.isArray(faces)) return `${faces.length} face${faces.length === 1 ? '' : 's'}`;
  return zone.geometry?.volume ? 'a volume' : 'a boundary loop';
};

// Zones to keep away from. It can be the live pick list: clicks on the part
// then add a zone around a feature, or take its zone away.
function Avoid({c}: {c: CompoundCtx}) {
  const control = compound.avoid;
  const zones = Array.isArray(c.state.value) ? c.state.value : [];
  const live = S.live?.op === c.op.id && S.live.key === c.field.key;
  return <div class={cx('fields', live && 'live')}>
    {zones.map((z: any, i: number) => <div key={i} class="fld">
      <label title={zoneShape(z)}>{z.name || `Zone ${i + 1}`}</label>
      <div class="ctl">
        <NumberBox value={shown(partsOf(c, control)[`clearance.${i}`] ?? z.clearance ?? 0)} unit="mm" label="Clearance" disabled={!c.editable}
          onCommit={(text) => change(c, control, {[`clearance.${i}`]:text})} />
        {c.editable && <button class="reset" style={{color:'var(--text-3)'}} onClick={() => change(c, control, {__op:`remove.${i}`})} aria-label={`Remove ${z.name ?? 'zone'}`} title="Remove this zone">×</button>}
      </div>
    </div>)}
    {!zones.length && <p class="note">Nothing to avoid besides the fixtures.</p>}
    {c.editable && !live && <div class="acts"><button class="btn small" onClick={() => opAction(c.op, 'live-field', {key:c.field.key})}>Pick on the part</button></div>}
    <Error c={c} />
  </div>;
}

// A set level that is not a single plane (hole-relative, chamfer), in words.
function resolved(r: any) {
  if (!r) return '';
  if (r.disabled) return 'off';
  if (r.hole) return `hole ${r.hole}${r.offset ? ` ${r.offset > 0 ? '+' : '−'} ${num(Math.abs(r.offset), 2)}` : ''}`;
  const chamfer = Object.keys(r).find((k) => CHAMFER.has(k));
  return chamfer ? `chamfer ${num(r[chamfer], 2)}` : '';
}

// Operation heights (Fusion's clearance, retract, feed, top and bottom).
// Every row shows a real level: the one a height the user set resolved to,
// or the one the plan used for a height left automatic. A row opens to
// change it, or to pick its level on the part.
function Heights({c}: {c: CompoundCtx}) {
  const control = compound.heights;
  const ctx = ctxOf(c);
  const block = c.kind?.schema?.heights;
  const slots = control.slots(ctx);
  if (!block || !slots.length) return <p class="note">Heights are automatic for this toolpath.</p>;
  const p = partsOf(c, control);
  const now = c.op.readouts?.heights ?? {};
  const live = S.live?.op === c.op.id && S.live.key === c.field.key;
  const hover = (key: string) => opAction(c.op, 'height-hover', {key});
  const bore = block.throughBottom === 'flatEnd';
  const exits: [string, string][] = [
    ['', 'Automatic'],
    ['stop', bore ? 'Stop at bottom' : 'Tip at bottom'],
    ['through', bore ? 'Break through' : 'Full diameter through'],
  ];
  return <div class="hrows" onPointerLeave={() => hover('')}>
    {heightLevels(block, c.state.value, now).map((row: any) => {
      const slot = slots.find((s: any) => s.key === row.key);
      // A level the plan used that this toolpath does not let you set, such
      // as the safe cylinder the part turns inside between orientations.
      if (!slot) return <div key={row.key} class="hrow fixed" style={{'--hc':row.color} as any} onPointerEnter={() => hover(row.key)}>
        <div class="hsum"><i class="sw" /><b>{row.label}</b><span class="num">{levelText(row)}</span><small>{row.source}</small></div>
      </div>;
      const from = p[`${slot.key}.from`];
      const refs: [string, string][] = [['', 'Automatic'], ...slot.references.map((r: any) => [r.value, r.label] as [string, string])];
      // A saved job may hold a reference no longer offered, such as an
      // absolute Z; it still reads as what it is until changed.
      if (from && !refs.some(([v]) => v === from)) refs.push([from, 'Fixed Z']);
      const point = c.state.value?.[slot.key]?.point;
      const picking = live && S.live.slot === slot.key;
      const level = row.z == null && row.set ? resolved(now[slot.key]) || '—' : levelText(row);
      const name = point ? (() => { const n = S.pointNames.get(`${c.op.id}:${slot.key}`); return n && n.point.every((v: number, i: number) => Math.abs(v - point[i]) < 1e-3) ? n.name : null; })() : null;
      return <details key={row.key} class={cx('hrow', row.set && 'set', picking && 'live')} style={{'--hc':row.color} as any} open={picking || undefined}
        onPointerEnter={() => hover(row.key)}>
        <summary><i class="sw" /><b>{slot.label}</b><span class="num">{level}</span><small>{row.source}</small></summary>
        <div class="fields">
          <PartSelect c={c} control={control} part={`${slot.key}.from`} label="From" list={refs} />
          {from && <Part c={c} control={control} part={`${slot.key}.offset`} label="Offset" placeholder={0} />}
          {CHAMFER.has(from) && <Part c={c} control={control} part={`${slot.key}.value`} label="Size" />}
          {from === SELECTION && <div class="fld"><label>Picked</label><p class="ro">{point ? name ?? 'A point on the part' : 'Nothing yet'}</p></div>}
          {c.editable && <div class="acts"><button class={cx('btn small', picking && 'primary')} aria-pressed={picking}
            onClick={() => opAction(c.op, 'live-field', {key:c.field.key, slot:slot.key, stop:picking})}>
            <Crosshair />{picking ? 'Picking on the part…' : 'Pick on the part'}</button></div>}
        </div>
      </details>;
    })}
    {block.retraction && <div class="fields" style={{marginTop:'8px'}}><PartSelect c={c} control={control} part="retraction" label="Between passes" list={RETRACTION} /></div>}
    {block.throughBottom && <div class="fields" style={{marginTop:'8px'}}>
      <PartSelect c={c} control={control} part="tip" label={bore ? 'Bore exit' : 'Drill exit'} list={exits} />
      {p.tip === 'through' && <Part c={c} control={control} part="breakThrough" label="Break-through depth" placeholder="Auto" />}
    </div>}
    {radial(now.chart) && <p class="note">Levels are radii from the rotary axis.</p>}
    <Error c={c} />
  </div>;
}

// Each control by the logic object it draws, so no widget is named here.
const DRAWN = new Map<any, (props: {c: CompoundCtx}) => any>([
  [compound.boundary, Boundary], [compound.height, Height], [compound.containment, Containment], [compound.avoid, Avoid], [compound.heights, Heights],
]);

export function CompoundControl({c, widget}: {c: CompoundCtx, widget: string}) {
  const Drawn = DRAWN.get((compound as any)[widget]);
  if (Drawn) return <Drawn c={c} />;
  // A compound value with no control of its own reads as its JSON.
  const text = c.state.value == null ? '' : JSON.stringify(c.state.value);
  return <Input value={text} disabled={!c.editable} onCommit={(t) => {
    if (t === text) return;
    try { c.onEdit(c.field, t.trim() ? JSON.parse(t) : null); } catch { c.onEdit(c.field, t); }
  }} />;
}

// The chips of a pick list (stay inside, stay off): one per pick, each with
// its × when it can change.
export function compoundChips(c: CompoundCtx, widget: string, geo: any): {label: string, op: string}[] {
  const v = c.state.value;
  const control = (compound as any)[widget];
  if (control === compound.boundary) {
    const source = v?.source;
    if (!source) return [];
    const named = source.kind === 'edgeLoop' ? geo?.loopName(source.edges ?? []) : null;
    const label = named ? geo.label(named) : source.kind === 'edgeLoop' ? `Edge loop · ${source.edges?.length ?? 0} edges`
      : source.kind === 'rectangle' ? `Box · ${num(source.maxX - source.minX, 1)} × ${num(source.maxY - source.minY, 1)} mm` : 'Silhouette of the part';
    return [{label, op:'clear'}];
  }
  if (control === compound.containment) return v ? [{label:`Box · ${num(v.maxX - v.minX, 1)} × ${num(v.maxY - v.minY, 1)} mm`, op:'clear'}] : [];
  if (control === compound.avoid) return (Array.isArray(v) ? v : []).map((z: any, i: number) => ({label:z.name || `Zone ${i + 1}`, op:`remove.${i}`}));
  return [];
}

export function chipAction(c: CompoundCtx, widget: string, op: string) {
  change(c, (compound as any)[widget], {__op:op});
}
