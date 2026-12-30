import { useLayoutEffect, useRef, useState } from 'preact/hooks';
import { api } from '../api.ts';
import { stockWitness } from '../app/stockInspection.ts';
import { displayBound, stockAnswer, stockVerdict, witnessPoint, type Point3, type StockAnswer, type StockMeasure, type StockScope } from '../lib/stockCheck.ts';
import type { Inspection } from '../lib/stockSection.ts';
import { configFields, Required } from './Config.tsx';
import { Seg } from './kit.tsx';

let generation = 0;
const coordinate = (n: number) => String(+n.toFixed(3));
const summaryMm = (n: number) => n > 0 && n < .001 ? '<0.001 mm' : `${n.toFixed(3)} mm`;

function peakSummary(answer: StockAnswer, limit: number) {
  const interval = answer.interval;
  const target = `Limit ${summaryMm(limit)}`;
  if (!interval || answer.verdict === 'unknown') return target;
  const {low, high} = interval;
  if (answer.verdict === 'withinLimit') return `At most ${displayBound(high, 'upper', 3)} mm · ${target}`;
  if (low >= .001 && low.toFixed(3) === high.toFixed(3)) {
    return `About ${summaryMm(low)} above allowance · ${target}`;
  }
  if (low < .000001) return target;
  return `At least ${displayBound(low, 'lower', 6)} mm above allowance · ${target}`;
}
const vec = (point: readonly number[]) => point.map((n,i) => 'XYZ'[i] + ' ' + coordinate(n)).join(' · ');

export function useStockCheck(scope: StockScope | null, query: StockMeasure | null, target?: unknown) {
  const key = scope && query ? JSON.stringify([scope, query, target]) : null;
  const pending = useRef<AbortController | null>(null);
  const liveKey = useRef(key);
  liveKey.current = key;
  const [reply, setReply] = useState<{key: string, status?: string, data?: StockAnswer, pending?: boolean}>();
  const output = reply?.key === key ? reply : undefined;
  useLayoutEffect(() => () => { pending.current?.abort(); pending.current = null; }, [key]);
  const clear = (status?: string) => {
    pending.current?.abort();
    pending.current = null;
    setReply(key && status ? {key, status} : undefined);
  };
  const check = async () => {
    if (!key || !scope || !query || pending.current) return;
    const controller = new AbortController();
    const id = ++generation;
    pending.current = controller;
    setReply({key, pending:true, status:'Checking modeled stock…'});
    const current = () => liveKey.current === key && pending.current === controller && !controller.signal.aborted;
    try {
      const reply = await api.inspectStock(scope, query, id, controller.signal);
      if (current()) setReply({key, data:stockAnswer(scope, query, id, reply)});
    } catch (error) {
      if (current()) setReply({key, status:error instanceof Error ? error.message : 'Measurement unavailable.'});
    } finally {
      if (pending.current === controller) pending.current = null;
    }
  };
  return {answer:output?.data, status:output?.status, pending:!!output?.pending,
    enabled:!!key, check, clear};
}

export function CheckButtons({check, label}: {check:ReturnType<typeof useStockCheck>, label:string}) {
  return <div class="stock-check-actions">
    <button class={check.pending ? 'btn small' : 'btn primary small'} type="submit" disabled={!check.enabled}>
      {check.pending ? 'Cancel check' : label}
    </button>
    {!check.pending && (check.answer || check.status) &&
      <button type="button" class="btn small" onClick={() => check.clear()}>Clear result</button>}
  </div>;
}

type OutputProps = {
  check: ReturnType<typeof useStockCheck>;
  query: StockMeasure | null;
  scope: StockScope | null;
  label: string;
  mark?: boolean;
};

export function CheckOutput({check, query, scope, label, mark}: OutputProps) {
  const output = useRef<HTMLOutputElement>(null);
  const {answer, status} = check;
  const witness = witnessPoint(answer?.witness);
  useLayoutEffect(() => {
    if (!mark || !witness) return;
    stockWitness.value = witness;
    return () => { if (stockWitness.peek() === witness) stockWitness.value = undefined; };
  }, [mark, answer]);
  useLayoutEffect(() => {
    if (!check.pending && (answer || status) && output.current?.closest('form')?.contains(document.activeElement)) {
      output.current.scrollIntoView({block:'nearest'});
    }
  }, [answer, status, check.pending]);
  const peak = query?.kind === 'peak';
  const normal = query?.kind === 'normal';
  const interval = answer?.interval;
  return <output ref={output} class={answer || status ? 'section-region-result' : 'stock-check-empty'} aria-label={label} role="status">
    {status && <small>{status}</small>}
    {answer && query && scope && <>
      <strong>{stockVerdict(query, answer)}</strong>
      {answer.unsupported && <small>{answer.unsupported}</small>}
      {peak && !answer.unsupported && <span class="num">{peakSummary(answer, query.limit)}</span>}
      {normal && interval && !answer.censored && <span class="num">
        {displayBound(interval.low, 'lower', 3)}–{displayBound(interval.high, 'upper', 3)} mm attached
      </span>}
      {normal && answer.censored && <small>No clear endpoint within {summaryMm(query.reach)}.</small>}
      {answer.reason && <small>{answer.reason}</small>}
      <small>{scope.cursor.source === 'planned' ? 'Planned playback at the playhead' : 'Decoded program at the end · verification replay'}</small>
      {!answer.unsupported && <details class="stock-proof-details">
        <summary>Details</summary>
        {interval && !answer.censored && <div class="num">
          Bound {displayBound(interval.low, 'lower')}–{displayBound(interval.high, 'upper')} {answer.units}
        </div>}
        {normal && answer.censored && interval && interval.low >= .000001 && <small>
          Certified attachment ≥{displayBound(interval.low, 'lower')} mm within this span.
        </small>}
        {answer.normal && <small title={answer.normal.join(', ')}>
          Outward direction · {vec(answer.normal)}
        </small>}
        {witness && query.kind !== 'point' && <small title={answer.witness?.min.join(', ') + ' to ' + answer.witness?.max.join(', ')}>
          Stock witness near {vec(witness)} mm
        </small>}
        {peak && answer.verdict === 'aboveLimit' && <small>A stock witness settles the failure.</small>}
        {peak && answer.unresolvedAreaMm2 != null && answer.unresolvedAreaMm2 > 0 && <small>
          Unresolved face area ≤{displayBound(answer.unresolvedAreaMm2, 'upper', 3)} mm²
        </small>}
        {peak && <>
          <small>Measures outward from the face plus allowance. Stock beyond a gap counts toward the peak.</small>
          <small>Imported triangle trim
            {answer.meshDeflectionMm ? ` · nominal mesh deflection ${answer.meshDeflectionMm} mm` : ''}
          </small>
        </>}
        {answer.sourceErrorMm != null && answer.sourceErrorMm > 0 && <small title={`${answer.sourceErrorMm} mm`}>
          Motion and stock input error {answer.sourceErrorMm < 0.000001 ?
            '<0.000001' : '≤' + displayBound(answer.sourceErrorMm, 'upper')} mm
        </small>}
      </details>}
    </>}
  </output>;
}

const surfaceMeasures = [
  {value:'point', label:'Point'}, {value:'normal', label:'Thickness'}, {value:'peak', label:'Face'},
] as const;
type Kind = (typeof surfaceMeasures)[number]['value'];

export function SurfaceCheck({w, scope}: {w:Inspection, scope:StockScope | null}) {
  const [kind, setKind] = useState<Kind>('point');
  const [reach, setReach] = useState('2');
  const [allowance, setAllowance] = useState('0');
  const [limit, setLimit] = useState('0.01');
  const pick = w.surface;
  const number = (text: string, min: number, max = Infinity) => {
    const value = Number(text);
    return text.trim() && Number.isFinite(value) && value >= min && value <= max ? value : null;
  };
  const r = number(reach, .001, 100), a = number(allowance, 0), l = number(limit, 0);
  const inputs = configFields([
    {id:'measure-pick', label:'Model surface', required:true, active:!!scope,
      present:!!pick && (kind === 'point' || pick.face != null)},
    {id:'measure-reach', label:'Reach (mm)', value:reach, required:true, active:kind === 'normal'},
    {id:'measure-allowance', label:'Allowance (mm)', value:allowance, required:true, active:kind === 'peak'},
    {id:'measure-limit', label:'Peak limit (mm)', value:limit, required:true, active:kind === 'peak'},
  ]);
  const field = (id:string, change:(value:string) => void, min:number, max?:number) => {
    const input = inputs.get(id)!;
    return <label data-missing={input.missing || undefined}>
      <span>{input.label}<Required field={input} /></span>
      <input id={id} type="number" min={min} max={max} step="any" required={input.required} class="input num"
        value={String(input.value)} onInput={e => { check.clear(); change(e.currentTarget.value); }} />
    </label>;
  };
  const query: StockMeasure | null = !pick ? null : kind === 'point' ?
    {kind, point:pick.point as Point3} : pick.face == null ? null : kind === 'normal' && r !== null ?
      {kind, point:pick.point as Point3, face:pick.face, triangle:pick.triangle, reach:r} :
      kind === 'peak' && a !== null && l !== null ? {kind, face:pick.face, allowance:a, limit:l} : null;
  const check = useStockCheck(scope, query, pick);
  const changed = (change: () => void) => { check.clear(); change(); };
  return <form class="section-region surface-check" aria-label="Measure stock on the model" onSubmit={e => {
    e.preventDefault();
    if (check.pending) check.clear('Check canceled.');
    else void check.check();
  }}>
    <Seg label="Surface measurement" value={kind} choices={[...surfaceMeasures]} onPick={next => changed(() => setKind(next))} />
    <small class="section-region-scope" title={pick ? pick.point.join(" · ") + " mm" : undefined}>
      {pick ? <>Picked {vec(pick.point)} mm</> : 'Pick a floor or wall on the model through the stock overlay.'}
      <Required field={inputs.get('measure-pick')} />
    </small>
    {kind === 'normal' && <>
      <small>Measures attached stock outward from the pick.</small>
      <div class="section-region-bounds">
        {field('measure-reach', setReach, .001, 100)}
      </div>
    </>}
    {kind === 'peak' && <>
      <small>Checks the tallest stock beyond the allowance across the selected flat face.</small>
      <div class="section-region-bounds">
        {field('measure-allowance', setAllowance, 0)}
        {field('measure-limit', setLimit, 0)}
      </div>
    </>}
    {pick && pick.face === null && kind !== 'point' && <small>This pick has no imported face trim.</small>}
    <CheckButtons check={check} label={kind === 'peak' ? 'Check selected face' : kind === 'normal' ? 'Check thickness' : 'Check picked point'} />
    <CheckOutput check={check} query={query} scope={scope} label="Surface stock result" mark />
  </form>;
}
