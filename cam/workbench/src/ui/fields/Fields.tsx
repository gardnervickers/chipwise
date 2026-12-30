// One control per field, drawn from its schema. A field with a widget uses
// that widget; every other field renders from its type. A value the plan
// chose reads "auto"; one you set carries ↺ to hand it back to the plan.
import { Fragment, type ComponentChildren, type VNode } from 'preact';
import { useState } from 'preact/hooks';
import { fieldGroups, shownFields, stateOf, widgetOf } from '../../../contracts/fields.js';
import { compound } from '../../../contracts/compound.js';
import { num } from '../../lib/format.ts';
import { readFeed, readText, positiveLimitProblem } from '../../lib/values.ts';
import { settled, wholeNumber } from '../../lib/typing.ts';
import { settingInput } from '../../lib/configFields.ts';
import { configField, Required, useConfig } from '../Config.tsx';
import { Input, NumberBox, cx } from '../kit.tsx';
import { FieldHelp } from './FieldHelp.tsx';
import { finishPoint, pointText } from '../../lib/partPoint.ts';

export interface FieldCtx {
  scope: string;
  manifest: any;
  // Fields drawn by a widget: (field, state, {id, editable}) → control.
  widgets?: Record<string, (field: any, state: any, opts: {id: string, editable: boolean}) => ComponentChildren>;
  // Sibling values the visibility rules read.
  context?: Record<string, unknown>;
  values?: Record<string, any>;
  // The field whose value is being read off the part.
  valuePick?: string | null;
  // Fields of a setup or its workholding: job-wide ones say so.
  setupScoped?: boolean;
  readOnly?: boolean;
  // Operation warnings are shown together below the active tab's controls.
  warningsBelow?: boolean;
  // Numbers are sent as they are typed, once the typing pauses.
  live?: boolean;
  onEdit: (field: any, value: any, reset?: boolean) => void;
  onValuePick?: (field: any, on: boolean) => void;
}

export const PICKS: Record<string, string> = {edgeAngle:'Pick an edge on the part', faceSlope:'Pick a face on the part', startPoint:'Pick the start point on an edge of the part',
  faceRadius:'Pick a round face on the part', faceDiameter:'Pick a round face on the part', chamferFace:'Pick a chamfer face on the part',
  depthBelow:'Pick an edge or face as deep as the cut', reachPoint:'Pick the deepest face the tool reaches (Alt: the point)'};

export const Crosshair = () => <svg width="16" height="16" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" aria-hidden="true"><circle cx="8" cy="8" r="5" /><path d="M8 0v4M8 12v4M0 8h4M12 8h4" /></svg>;

// A value kept linked to a pick reads as what was picked.
export function linkedText(value: any): string | null {
  if (!value || typeof value !== 'object') return null;
  if (value.edge != null && value.at != null) return `${String(value.edge).replace('edge-', 'Edge ')}, ${Math.round(value.at * 100)}% along`;
  if (value.face != null) return String(value.face).replace('face-', 'Face ');
  if (Array.isArray(value.point)) return `Point ${value.point.map((v: number) => num(v, 2)).join(', ')}`;
  return null;
}

function options(field: any, manifest: any, current: any) {
  // A copy: the current value added below must not stay in the manifest's own list.
  const list = field.library ? manifest.library(field.library).map((r: any) => ({value:r.id, label:r.name})) : [...(field.choices ?? [])];
  if (current != null && current !== '' && !list.some((o: any) => o.value === current)) list.unshift({value:current, label:String(current)});
  return list;
}

export function PickButton({field, ctx, action}: {field: any, ctx: FieldCtx, action?: string}) {
  const on = ctx.valuePick === field.key;
  const title = action ?? PICKS[field.pick];
  return <button type="button" class={cx('ico small', on && 'on')} aria-pressed={on} title={title} aria-label={title}
    onClick={() => ctx.onValuePick?.(field, !on)}><Crosshair /></button>;
}

export function ResetButton({field, state, unit, onEdit}: {field: any, state: any, unit: string, onEdit: FieldCtx['onEdit']}) {
  const back = typeof state.calc === 'boolean' ? `Back to ${state.calc ? 'On' : 'Off'}`
    : state.calc != null ? `Back to ${num(state.calc, 3)}${unit ? ' ' + unit : ''}` : 'Back to the plan';
  return <button type="button" class="reset" title={back} aria-label={back} onClick={() => onEdit(field, {source:'calc'}, true)}>↺</button>;
}

function Extras({field, state, ctx}: {field: any, state: any, ctx: FieldCtx}) {
  const off = state.unsupported?.[state.value];
  const readout = readoutOf(state);
  return <>
    {off && <div class="msg">{off}. Choose a supported option.</div>}
    {readout && <div class="field-readout" id={`f-${ctx.scope}-${field.key}-result`}>{readout}</div>}
    {!ctx.warningsBelow && state.valid !== false && state.warning && <div class="msg">{state.warning}</div>}
    {state.valid === false && <div class="msg">{state.message || 'This value is not valid.'}{state.suggested != null &&
      <> <button class="link" onClick={() => ctx.onEdit(field, Number(state.suggested))}>Use {num(state.suggested, 3)}</button></>}</div>}
  </>;
}

function readoutOf(state: any) {
  if (state.valid === false) return null;
  return Number.isFinite(state.limitedToMm)
    ? <>{state.limitedBy === 'oneSidedClimb' ? 'Climb cutting limits stepover to half the tool diameter, ' : 'Radial engagement limits stepover to '}<strong>{num(state.limitedToMm, 3)} mm</strong></>
    : state.resultLine;
}

export function Field({field, state, ctx}: {field: any, state: any, ctx: FieldCtx}): VNode {
  const id = `f-${ctx.scope}-${field.key}`;
  const config = useConfig();
  const [failedPoint, setFailedPoint] = useState<string | null>(null);
  const pointError = failedPoint !== null && failedPoint === JSON.stringify(state.value ?? null);
  const [rejected, setRejected] = useState<{text: string, message: string, max: number} | null>(null);
  const bad = rejected?.max === state.max ? rejected : null;
  const value = state.value;
  const editable = field.editable !== false && !ctx.readOnly && !state.awaitingInitialValue;
  // Fixture fields pass shownFields here. Operation fields also have
  // an index spanning the folded steps and compound picks.
  const input = editable ? config.get(id) ?? configField(settingInput(id, field, state)) : undefined;
  const unit = field.unit || state.unit || '';
  const override = state.source === 'override';
  const widget = widgetOf(field);
  const title = field.help ? undefined : field.hint ?? field.label;
  const help = field.help && <FieldHelp id={id + '-help'} help={field.help} />;
  const description = [help && id + '-help', readoutOf(state) && id + '-result',
    ctx.warningsBelow && state.valid !== false && state.warning && id + '-warning'].filter(Boolean).join(' ') || undefined;
  const label = <><label for={id} title={title}>{field.label}<Required field={input} />{field.scope === 'job' && ctx.setupScoped ? <span class="faint"> · all setups</span> : null}</label>{help}</>;
  const longChoice = field.type === 'choice' && (field.choices ?? []).some((o: any) => (o.label?.length ?? 0) > 16);
  const wide = Boolean(field.wide || field.precisePoint || widget || longChoice || field.type === 'compound' || field.type === 'text' && (value?.length ?? 0) > 18);
  const cls = cx('fld', wide && 'wide', override && 'override', (state.valid === false || bad) && 'invalid');
  // Keep the same input and label association while the first values load.
  if (state.awaitingInitialValue && (widget || !['choice', 'number', 'bool'].includes(field.type))) {
    return <div class={cls}>{label}<div class="ctl">
      <input id={id} class="input" aria-describedby={description} placeholder="Updating…" disabled />
    </div></div>;
  }
  const reset = (override || bad) && editable && <ResetButton field={field} state={state} unit={unit} onEdit={(...args) => {
    setRejected(null);
    if (override) ctx.onEdit(...args);
  }} />;
  if (field.pick === 'finishPoint') {
    const point = finishPoint(value);
    const text = point ? pointText(point) : '';
    const active = ctx.valuePick === field.key;
    const name = field.label.toLowerCase();
    const action = active ? `Cancel picking ${name}` : `${point ? 'Replace' : 'Pick'} ${name}`;
    return <div class={cls}>{label}<div class="ctl">
      {field.precisePoint ? <Input id={id} disabled={!editable} value={point?.join(', ') ?? ''}
        title={text || 'Part X, Y, Z in mm'} aria-describedby={description} aria-invalid={pointError}
        placeholder="Auto · part X, Y, Z (mm)" onCommit={(raw) => {
          const parts = raw.trim().split(/\s*,\s*|\s+/);
          const coords = parts.map(Number);
          const invalid = !!raw.trim() && (parts.some(p => !p) || !finishPoint(coords));
          setFailedPoint(invalid ? JSON.stringify(value ?? null) : null);
          if (invalid) return false;
          if (active) ctx.onValuePick?.(field, false);
          if (raw.trim()) ctx.onEdit(field, {point:coords});
          else if (point) ctx.onEdit(field, null, true);
        }} /> : <output id={id} class="ro" aria-describedby={description} title={text || undefined}>{text || 'Automatic'}</output>}
      {editable && <PickButton field={field} ctx={ctx} action={action} />}
      {editable && point && <button type="button" class="reset" title={`Clear ${name}`} aria-label={`Clear ${name}`}
        onClick={() => {
          if (active) ctx.onValuePick?.(field, false);
          ctx.onEdit(field, null, true);
        }}>×</button>}
    </div>
      {field.precisePoint && (pointError ? <div class="msg" role="alert">Enter three part coordinates in mm, such as 12, 5, 0.</div>
        : <div class="field-readout">Pick a hole centre or type part X, Y, Z in mm. Depth follows the first cutting level.</div>)}
      <Extras field={field} state={state} ctx={ctx} /></div>;
  }
  if (widget && ctx.widgets?.[widget]) {
    // The heights read as their own rows under the tab of the same name.
    return <div class={cls} data-missing={input?.missing || undefined}>{(compound as any)[widget] !== compound.heights && label}<div class="ctl">{ctx.widgets[widget](field, state, {id, editable})}{reset}</div><Extras field={field} state={state} ctx={ctx} /></div>;
  }
  if (field.type === 'bool') {
    return <div class={cx(cls, 'wide')}>
      {help}
      <div class="ctl"><label class="check" title={title}><input type="checkbox" id={id} aria-describedby={description} checked={Boolean(value)} disabled={!editable}
        onChange={(e) => ctx.onEdit(field, (e.currentTarget as HTMLInputElement).checked)} />{field.label}</label>{reset}</div>
      <Extras field={field} state={state} ctx={ctx} />
    </div>;
  }
  if (field.type === 'choice' || field.library) {
    const list = options(field, ctx.manifest, value);
    const unsetLabel = field.unsetLabel ?? (state.awaitingInitialValue ? 'Updating…' : 'Not set');
    const unset = (value == null || value === '') && !list.some((o: any) => o.value === '');
    // Choices the server says the job cannot use stay visible, marked and off.
    const off = state.unsupported ?? {};
    // With nothing else this job can use, the choice is a fact, not a menu.
    const others = list.filter((o: any) => o.value !== value);
    if (others.length && others.every((o: any) => off[o.value])) {
      const shown = list.find((o: any) => o.value === (value ?? ''))?.label ?? unsetLabel;
      return <div class={cls}>{label}<p class="ro" id={id} title={off[others[0].value]}>{shown}</p></div>;
    }
    return <div class={cls} data-missing={input?.missing || undefined}>{label}<div class="ctl">
      <select class="input" id={id} required={input?.required} aria-describedby={description} disabled={!editable} value={value ?? ''} onChange={(e) => {
        const raw = (e.currentTarget as HTMLSelectElement).value;
        const picked = list.find((o: any) => String(o.value) === raw);
        ctx.onEdit(field, picked ? picked.value : raw);
      }}>
        {unset && <option value="" disabled>{unsetLabel}</option>}
        {list.map((o: any) => <option key={String(o.value)} value={o.value} disabled={Boolean(off[o.value]) && o.value !== value} title={off[o.value]}>
          {o.label}{off[o.value] ? ' · not supported' : ''}</option>)}
      </select>{reset}</div>
      <Extras field={field} state={state} ctx={ctx} />
    </div>;
  }
  if (field.type === 'number') {
    // A length linked to a pick (a depth or reach) reads as the pick.
    const display = (amount: unknown) => field.numberFormat === 'roundTrip' ? String(amount) : num(amount, 3);
    const shown = bad?.text ?? (value == null ? '' : linkedText(value) ?? display(value));
    const fallback = state.calc ?? field.default;
    const placeholder = state.awaitingInitialValue ? 'Updating…' : fallback == null ? field.unsetLabel ?? '' : display(fallback);
    const tail = [unit, !override && state.calc != null ? 'auto' : ''].filter(Boolean).join(' · ');
    // Typed live, a whole number in range is sent when the typing pauses.
    const read = (text: string) => field.shareOf ? readFeed(field, text, ctx.values) : readText(field, text);
    const live = ctx.live ? (text: string) => {
      if (!field.shareOf) return wholeNumber(field, text, state.max, unit);
      const next = read(text);
      return settled(text, next) && !positiveLimitProblem(next, state.max, unit);
    } : undefined;
    return <div class={cls} data-missing={input?.missing || undefined}>{label}<div class="ctl">
      <NumberBox id={id} required={input?.required} describedBy={description} value={shown} unit={tail} placeholder={placeholder} disabled={!editable} invalid={state.valid === false || Boolean(bad)}
        live={live} onRestore={() => { setRejected(null); ctx.onEdit(field, override ? value : {source:'calc'}, !override); }}
        onCommit={(text) => {
          // A live box sends only what differs from what it last sent.
          if (!live && text === shown) return;
          const next = read(text);
          const message = positiveLimitProblem(next, state.max, unit);
          if (message) { setRejected({text, message, max:state.max}); return; }
          setRejected(null);
          ctx.onEdit(field, next);
        }} />
      {PICKS[field.pick] && editable && !(field.pick === 'depthBelow' && stateOf(ctx.values?.depthFrom).value === 'surface') &&
        <PickButton field={field} ctx={ctx} />}{reset}</div>
      {bad ? <div class="msg" role="alert">{bad.message}</div> : <Extras field={field} state={state} ctx={ctx} />}
    </div>;
  }
  if (!editable && field.type === 'text') {
    // Read-only words read as words, not as a greyed-out box.
    return <div class={cls}>{label}<p class="ro" id={id}>{value ?? ''}</p></div>;
  }
  // A place picked along an edge reads as words; typing over it gives a new value.
  const text = value == null ? '' : linkedText(value) ?? (typeof value === 'object' ? JSON.stringify(value) : String(value));
  return <div class={cls} data-missing={input?.missing || undefined}>{label}<div class="ctl">
    <Input id={id} required={input?.required} aria-describedby={description} value={text} disabled={!editable} onCommit={(t) => { if (t !== text) ctx.onEdit(field, readText(field, t)); }} />
    {PICKS[field.pick] && editable && <PickButton field={field} ctx={ctx} />}{reset}</div>
    <Extras field={field} state={state} ctx={ctx} />
  </div>;
}

// The fields whose visibility rules hold, each as its control.
export function Fields({fields, values, ctx}: {fields: any[], values: Record<string, any>, ctx: FieldCtx}) {
  const shown = shownFields(fields, values, ctx);
  if (!shown.length) return null;
  const render = (field: any) => <Field key={`${ctx.scope}-${field.key}`} field={field} state={stateOf(values[field.key])} ctx={ctx} />;
  return <div class="fields">{fieldGroups(shown).map(({field, children}) => <Fragment key={field.key}>
    {render(field)}
    {children.length > 0 && <div class="fields field-dependents">{children.map(render)}</div>}
  </Fragment>)}</div>;
}

// Whether any of these fields would show.
export const anyShown = (fields: any[], values: Record<string, any>, ctx: {context?: Record<string, unknown>}) => shownFields(fields, values, ctx).length > 0;

// A toolpath's feeds as one aligned table: the label, the number in a
// right-aligned box, the unit, and whether the plan chose it ("auto") or you
// did (↺ hands it back). A typed share such as "50%" becomes mm/min: a share
// of the row the server names in shareOf, or else of the row's own
// automatic value.
export function FeedTable({fields, values, scope, onEdit, readOnly = false, live = false, warningsBelow = false}: {fields: any[], values: Record<string, any>, scope: string,
  onEdit: FieldCtx['onEdit'], readOnly?: boolean, live?: boolean, warningsBelow?: boolean}) {
  const config = useConfig();
  if (!fields.length) return null;
  const share = (field: any, raw: string) => readFeed(field, raw, values);
  return <div class="ftable" role="group" aria-label="Feeds">
    {fields.map((field) => {
      const state = stateOf(values[field.key]);
      const set = state.source === 'override';
      const editable = field.editable !== false && !readOnly && !state.awaitingInitialValue;
      const id = `f-${scope}-${field.key}`;
      const input = config.get(id);
      const description = [field.help && id + '-help',
        warningsBelow && state.valid !== false && state.warning && id + '-warning'].filter(Boolean).join(' ') || undefined;
      const unit = field.unit || state.unit || '';
      const shown = num(state.value, 1);
      return <div key={field.key} data-missing={input?.missing || undefined} style={{display:'contents'}} class={cx(set && 'set', state.valid === false && 'invalid')}>
        <label for={id} title={description ? undefined : field.hint ?? field.label}>{field.label}<Required field={input} /></label>
        {field.help && <FieldHelp id={id + '-help'} help={field.help} />}
        <Input id={id} required={input?.required} class="num" aria-describedby={description} value={shown} inputMode="decimal"
          placeholder={state.awaitingInitialValue ? 'Updating…' : num(state.calc, 1)} disabled={!editable}
          live={live ? (t: string) => settled(t, share(field, t)) : undefined}
          onRestore={() => onEdit(field, set ? state.value : {source:'calc'}, !set)}
          onCommit={(t) => { if (live || t !== shown) onEdit(field, share(field, t)); }} />
        <span class="u">{unit}</span>
        {set && editable ? <button type="button" class="reset" title={`Back to ${num(state.calc, 1)}${unit ? ` ${unit}` : ''}`} aria-label={`Reset ${field.label} to its default`}
          onClick={() => onEdit(field, {source:'calc'}, true)}>↺</button> : <span class="auto" title={state.source === 'recipe' ? 'Tool recipe' : undefined}>{state.source === 'recipe' ? '' : 'auto'}</span>}
        {state.valid === false && <div class="msg">{state.message || 'This value is not valid.'}</div>}
      </div>;
    })}
  </div>;
}
