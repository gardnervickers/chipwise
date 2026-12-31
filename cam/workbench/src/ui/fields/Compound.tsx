// Controls for compound values: a cutting boundary, a height band, avoid
// zones, a containment rectangle and the operation heights. Each is chosen
// by the value's own type (the field's widget), never by the toolpath kind
// that carries it. The logic (parts, read, has, toggle, pick) lives in
// ui/compound.js; these draw it. A change gathers the control's parts and
// asks `read` for the new value: a value, a reset, nothing new, or a draft
// with a note while the entry is incomplete.
import { useState } from 'preact/hooks';
import { geometryRole } from '../../../contracts/geometry.js';
import { geometrySpec } from '../../lib/geometryFlow.ts';
import { CHAMFER, compound, compoundParts, RECT, SELECTION } from '../../../contracts/compound.js';
import { exteriorDepth } from '../../../contracts/adaptive.js';
import { cutDepthComparison, heightLevels, levelText, radial } from '../../../contracts/planes.js';
import { api } from '../../api.ts';
import { previewEdit } from '../../app/preview.ts';
import { S, redraw } from '../../app/state.ts';
import { opAction } from '../../app/edits.ts';
import { startOperationPointPick } from '../../app/picking.ts';
import { num } from '../../lib/format.ts';
import { useConfig, Required } from '../Config.tsx';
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
  currentPath?: boolean;
  onEdit: (field: any, value: any, reset?: boolean) => void;
}

const RETRACTION: [string, string][] = [['', 'Follow toolpath linking'], ['minimum', 'Stay low between passes'], ['full', 'Up to retract between passes']];
const shown = (v: any) => v == null || v === '' ? '' : Number.isFinite(Number(v)) ? num(Number(v), 3) : String(v);
const fromBounds = (b: any) => b ? {minX:b.min[0], maxX:b.max[0], minY:b.min[1], maxY:b.max[1]} : {};

function ctxOf(c: CompoundCtx) {
  return {bounds:c.bounds, kind:c.kind, readouts:c.op.readouts};
}

const draftKey = (c: CompoundCtx) => `${c.op.id}:${c.field.key}`;

// The parts the control shows: the draft being typed, else the value's.
function partsOf(c: CompoundCtx, control: any) {
  return compoundParts(control, c.state, ctxOf(c), S.drafts.get(draftKey(c))) ?? {};
}

// One part changed (or an action such as clear): commit, keep a draft, or
// hand the value back to the plan.
function change(c: CompoundCtx, control: any, patch: Record<string, any>) {
  const key = draftKey(c);
  const heights = control === compound.heights;
  const parts = heights ? {...S.drafts.get(key)?.changes, ...patch} : {...partsOf(c, control), ...patch};
  const result = control.read(parts, c.state, ctxOf(c));
  if (result.draft) {
    S.drafts.set(key, {parts:result.draft, changes:heights ? parts : undefined, error:result.error, part:result.part});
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
  const input = useConfig().get(id);
  return <div class="fld" data-missing={input?.missing || undefined}><label for={id}>{label}<Required field={input} /></label>{card}
    <NumberBox id={id} required={input?.required} describedBy={description} value={shown(p[part])} unit={unit} placeholder={placeholder == null || placeholder === '' ? '' : shown(placeholder)} disabled={!c.editable}
      onCommit={(text) => { if (text !== shown(p[part])) change(c, control, {[part]:text}); }} />
  </div>;
}

function PartSelect({c, control, part, label, list, onSelect}: {onSelect?: (value: string) => void, c: CompoundCtx, control: any, part: string, label: string, list: [string, string][]}) {
  const p = partsOf(c, control);
  const {id, description, card} = partHelp(c, part);
  return <div class="fld"><label for={id}>{label}</label>{card}
    <select id={id} aria-describedby={description} class="input" disabled={!c.editable} value={p[part] ?? ''} onChange={(e) => {
      const value = e.currentTarget.value;
      if (onSelect) onSelect(value);
      else change(c, control, {[part]:value});
    }}>
      {list.map(([v, l]) => <option key={v} value={v}>{l}</option>)}
    </select>
  </div>;
}

const Error = ({c}: {c: CompoundCtx}) => {
  const fields = useConfig();
  const draft = S.drafts.get(draftKey(c));
  if (!draft?.error) return null;
  const missing = draft.part && fields.get(`f-${c.op.id}-${c.field.key}-${draft.part}`)?.missing;
  return <p class={cx('note', !missing && 'bad')}>{draft.error}</p>;
};

function Boundary({c}: {c: CompoundCtx}) {
  const control = compound.boundary;
  const p = partsOf(c, control);
  const saved = c.state.value?.source;
  const picking = S.live?.op === c.op.id && S.live.key === c.field.key && S.live.parallel;
  const between = picking || p.mode === 'parallelLimits';
  const canPickLimits = geometrySpec(c.kind?.schema?.targets)?.parallelLimits;
  const sources = control.sources.filter(([k]) =>
    (k !== 'edgeLoop' || saved?.kind === 'edgeLoop') && (k !== 'parallelLimits' || canPickLimits))
    .map(([k, l]) => [k, k === 'edgeLoop' ? `${l} · ${saved.edges?.length ?? 0} edges` : l] as [string, string]);
  const stockContours = geometryRole(c.kind?.schema?.targets, 'stockOutline');
  const cutter = control.cutters.filter(([key]) =>
    (!(stockContours || between) || key !== 'on') && (!between || key !== 'exterior_only'));
  const pick = () => {
    S.drafts.delete(draftKey(c));
    opAction(c.op, 'live-field', {key:c.field.key, parallel:true});
  };
  return <div class="fields">
    <PartSelect c={c} control={picking ? {...control, parts:() => ({mode:'parallelLimits'})} : control}
      part="mode" label="Limit" list={sources} onSelect={(mode) => {
        if (mode === 'parallelLimits') { pick(); return; }
        if (picking) opAction(c.op, 'live-field', {key:c.field.key, parallel:true, stop:true});
        change(c, control, {mode});
      }} />
    {picking && <p class="note" role="status">{picking.first ? 'Pick the opposing face or edge' : 'Pick the first face or edge'}</p>}
    {canPickLimits && !picking && <div class="acts">
      <button type="button" class="btn small" disabled={!c.editable} onClick={pick}>Pick two limits</button>
    </div>}
    {!picking && p.mode === 'rectangle' && RECT.map(([k, l]) => <Part key={k} c={c} control={control} part={k} label={l} />)}
    {!picking && p.mode !== 'none' && <>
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

// The displayed reference stays live until an override or a point pick.
// Resolved levels and planned motion read separately from the reference.
function Heights({c}: {c: CompoundCtx}) {
  const fields = useConfig();
  const [expanded, setExpanded] = useState<Record<string, boolean>>({});
  const control = compound.heights;
  const ctx = ctxOf(c);
  const block = c.kind?.schema?.heights;
  const slots = control.slots(ctx);
  if (!block || !slots.length) return <p class="note">This toolpath has no adjustable heights.</p>;
  const p = partsOf(c, control);
  const now = c.op.readouts?.heights ?? {};
  const depth = c.currentPath && exteriorDepth(c.op);
  const cutDepth = c.currentPath && !depth && !block.throughBottom ? cutDepthComparison(now) : '';
  const live = S.live?.op === c.op.id && S.live.key === c.field.key;
  const hover = (key: string) => opAction(c.op, 'height-hover', {key});
  const bore = block.throughBottom === 'flatEnd';
  const exits: [string, string][] = [
    ['', 'Cycle default'],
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
      const refs: [string, string][] = slot.references.map((r: any) => [r.value, r.label]);
      if (!slot.defaultFrom || !from) refs.unshift(['', slot.defaultLabel ?? 'Toolpath rule']);
      // Some old pins are meaningful saved choices even when the method
      // no longer offers their reference for new heights.
      if (from && !refs.some(([v]) => v === from)) refs.push([from, 'Fixed Z']);
      const changeReference = (value: string) => change(c, control, control.referencePatch(p, ctx, slot.key, value));
      const point = c.state.value?.[slot.key]?.point;
      const pointId = `f-${c.op.id}-${c.field.key}-${slot.key}.point`;
      const pointInput = fields.get(pointId);
      const picking = live && S.live.slot === slot.key;
      const hasDefaultOffset = Boolean(slot.defaultFrom && slot.defaultOffset);
      const isExpanded = expanded[slot.key] ?? (slot.key === 'bottom' || hasDefaultOffset);
      const defaultName = slot.defaultLabel ?? refs.find(([value]) => value === slot.defaultFrom)?.[1] ?? 'toolpath default';
      const adoption = slot.key === 'bottom' && now.bottom?.canReset === true;
      const edited = Object.keys(S.drafts.get(draftKey(c))?.changes ?? {}).some(key => key.startsWith(`${slot.key}.`));
      const reset = () => {
        if (!adoption) changeReference('');
        else {
          S.drafts.delete(draftKey(c));
          void previewEdit('Use Model bottom', id => api.editOp(id, c.op.id, {reset:['heights.bottom']}));
        }
      };
      const remember = (open: boolean) => setExpanded(previous => ({...previous, [slot.key]:open}));
      const level = row.z == null ? resolved(now[slot.key]) : `${row.radial ? '' : 'Z '}${levelText(row)} mm`;
      const hasDepthComparison = slot.key === 'bottom' && (cutDepth || depth);
      const used = !hasDepthComparison && Number.isFinite(row.usedZ) && (row.z == null || Math.abs(row.usedZ - row.z) >= .001 || row.usedHigh != null);
      const usedLevel = used && `Planned ${row.radial ? '' : 'Z '}${levelText({z:row.usedZ, high:row.usedHigh, radial:row.radial})} mm`;
      const limit = Number.isFinite(row.limitZ) && `${row.limitLabel ?? 'Limit'} ${row.radial ? 'R' : 'Z'} ${num(row.limitZ, 3)} mm`;
      const name = point ? (() => { const n = S.pointNames.get(`${c.op.id}:${slot.key}`); return n && n.point.every((v: number, i: number) => Math.abs(v - point[i]) < 1e-3) ? n.name : null; })() : null;
      // A live pick can force a row open temporarily. Leaving the pick returns
      // to the operator's disclosure state.
      return <details key={row.key} class={cx('hrow', row.set && 'set', picking && 'live')} style={{'--hc':row.color} as any} open={picking || isExpanded}
        onToggle={event => {
          const open = event.currentTarget.open;
          if (!picking && open !== isExpanded) remember(open);
        }}
        onPointerEnter={() => hover(row.key)}>
        <summary onClick={event => { if (picking) event.preventDefault(); }}>
          <i class="sw" /><b>{slot.label}</b><span class="num hrow-level">{level}</span><small>{row.source}</small>
          {limit && <small class="hrow-limit">{limit}</small>}
          {usedLevel && <small class="hrow-result">{usedLevel}</small>}
          {slot.key === 'bottom' && cutDepth && <small class="hrow-result">{cutDepth}</small>}
        </summary>
        <div class="fields">
          <PartSelect c={c} control={control} part={`${slot.key}.from`} label="From" list={refs} onSelect={changeReference} />
          {from && from !== 'disabled' && <Part c={c} control={control} part={`${slot.key}.offset`} label="Offset" placeholder={0} />}
          {CHAMFER.has(from) && <Part c={c} control={control} part={`${slot.key}.value`} label="Size" />}
          {adoption && <p class="note">Feature floor keeps the depth used by this saved operation. Model bottom targets the full model depth.</p>}
          {from === SELECTION && <div class="fld"><span class="flabel">Picked<Required field={pointInput} /></span><p class="ro">{point ? name ?? 'A point on the part' : 'Nothing yet'}</p></div>}
          {c.editable && <div class="acts">
            {(adoption || edited || row.set || from !== (slot.defaultFrom ?? '')) &&
              <button type="button" class="btn small" aria-label={`Reset ${slot.label.toLowerCase()}`}
                title={`Use ${adoption ? 'Model bottom' : defaultName}`} onClick={reset}>{adoption ? 'Use Model bottom' : 'Reset'}</button>}
            <button id={pointId} data-missing={pointInput?.missing || undefined} class={cx('btn small', picking && 'primary')} aria-pressed={picking}
            onClick={() => {
              if (!picking) remember(true);
              opAction(c.op, 'live-field', {key:c.field.key, slot:slot.key, stop:picking});
            }}>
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
function TabPositions({c}: {c: CompoundCtx}) {
  const control = compound.tabPositions;
  const fields = useConfig();
  const prefix = `f-${c.op.id}-${c.field.key}-`;
  const add = fields.get(prefix + 'add');
  const rows: [number | string, number | string][] = partsOf(c, control).rows;
  const picking = S.valuePick?.op === c.op.id && S.valuePick?.key === c.field.key
    && S.valuePick.pick === 'operationPoint';
  const write = (rows: unknown[][]) => change(c, control, {rows});
  return <div class="fields">
    {rows.length > 0 && <table aria-label="Tab positions" style={{width:'100%', tableLayout:'fixed'}}>
      <thead><tr><th scope="col">X (mm)</th><th scope="col">Y (mm)</th><td style={{width:'24px'}} /></tr></thead>
      <tbody>
        {rows.map((row, index) => <tr key={index}>
          {(['X', 'Y'] as const).map((axis, axisIndex) => {
            const id = prefix + index + '.' + axisIndex;
            const input = fields.get(id);
            return <td key={axis} data-missing={input?.missing || undefined}>
              <NumberBox id={id} required={input?.required} value={shown(row[axisIndex])} label={`${axis} of tab ${index + 1}`} disabled={!c.editable || picking}
                onCommit={(text) => {
                  if (text === shown(row[axisIndex])) return;
                  const next = [...row];
                  next[axisIndex] = text;
                  write(rows.map((previous, i) => i === index ? next : previous));
                }} />
            </td>;
          })}
          <td>{c.editable && <button type="button" class="reset" disabled={picking}
            aria-label={`Remove tab ${index + 1}`} onClick={() => write(rows.filter((_, i) => i !== index))}>×</button>}</td>
        </tr>)}
      </tbody>
    </table>}
    <Error c={c} />
    {c.editable && <div class="acts">
      <button type="button" id={prefix + 'add'} class="btn small" disabled={picking} onClick={() => write([...rows, ['', '']])}>Add position</button>
      <Required field={add} />
      <button type="button" class={cx('btn small', picking && 'primary')} aria-pressed={picking}
        onClick={() => startOperationPointPick(c.op, c.field.key, (point) => {
          const current: typeof rows = partsOf(c, control).rows;
          const empty = current.findIndex((row) => row.every((v) => v === ''));
          write(empty < 0 ? [...current, point] : current.map((row, i) => i === empty ? point : row));
        })}><Crosshair />{picking ? 'Picking on the part…' : 'Pick on the part'}</button>
    </div>}
  </div>;
}

const DRAWN = new Map<any, (props: {c: CompoundCtx}) => any>([
  [compound.boundary, Boundary], [compound.height, Height], [compound.containment, Containment], [compound.avoid, Avoid], [compound.heights, Heights],
  [compound.tabPositions, TabPositions],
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

export function chipAction(c: CompoundCtx, widget: string, op: string) {
  change(c, (compound as any)[widget], {__op:op});
}
