// Mounted only when Loads is on. Bin once per timeline, resize or reply.
// At playback rate only the cursor and the two meter values change.
import { useLayoutEffect, useMemo, useState } from 'preact/hooks';
import { signal } from '@preact/signals';
import { api } from '../api.ts';
import { S, clockSig } from '../app/state.ts';
import { scoped } from '../app/plan.ts';
import { bins, trace, LoadRequests, reading, targets, thrustText, type Series } from '../lib/loads.ts';

// The viewport meters share the visible timeline's scale and requests.
const visible = signal<{timeline: any, series: Map<string, Series>, maxPct: number, maxN: number} | null>(null);

const number = new Intl.NumberFormat('en-US', {maximumFractionDigits:1});
function Meter({label, value, max, unit, title, thrust}: {
  label: string, value?: number | null, max: number, unit: string, title: string, thrust?: string | null
}) {
  return <div class="load-meter" title={title}>
    {label} <b class="num">{value == null ? '—' : number.format(value)}{unit}</b>
    <i><span style={{width:(max ? 100*(value ?? 0)/max : 0) + '%'}} /></i>
    {max > 0 && <span class="scale-max num">{number.format(max)}{unit}</span>}
    {thrust && <div class="load-thrust">Est. thrust <span class="num">{thrust}</span></div>}
  </div>;
}

// `spans` are the spans `x` places, by default the whole clock's.
export function Loads({timeline, spans, x, units, width}: {timeline: any, spans?: any[], x: [number, number][], units: number, width: number}) {
  const [requests] = useState(() => new LoadRequests());
  const rev = S.gen?.rev ?? S.job?.rev;
  const wanted = useMemo(() => targets(S.jobId, rev, timeline.setups, S.sims), [timeline, rev, S.jobId]);
  const [series, setSeries] = useState<Map<string, Series>>(new Map());
  useLayoutEffect(() => {
    setSeries(requests.sync(wanted, api.loads, setSeries));
  }, [wanted]);
  useLayoutEffect(() => () => { requests.clear(); }, []);
  const chart = useMemo(() => {
    const {spindle, force, maxPct, maxN} = bins(spans ?? timeline.spans, x, series, width, units);
    return {maxPct, maxN, spindle:trace(spindle, maxPct), force:trace(force, maxN)};
  }, [timeline, spans, x, width, series, units]);

  useLayoutEffect(() => {
    visible.value = {timeline, series, maxPct:chart.maxPct, maxN:chart.maxN};
    return () => { visible.value = null; };
  }, [timeline, series, chart]);

  const limit = 25 - 22*100/chart.maxPct;
  return <g class="loads" transform={`scale(${units/width} 1)`}>
    {chart.maxPct > 100 && <path class="limit" d={`M0 ${limit}H${width}`} />}
    <path class="force" d={chart.force} />
    <path class="spindle" d={chart.spindle} />
  </g>;
}

export function LoadMeters({top}: {top: number}) {
  const chart = visible.value;
  if (!chart || chart.timeline !== S.timeline) return null;
  const {timeline, series} = chart;
  const {t} = clockSig.value;
  // At the end of a toolpath played alone, the reading is its own.
  const span = scoped() ?? timeline.spans[timeline.index(t)];
  const state = series.get(span.setup);
  const sample = reading(state?.samples, span, t);
  const message = state?.error || (!state || span.pending ? 'Awaiting simulation' :
    !state.samples ? 'Estimating…' : sample?.partial ? 'Partial stock resolution' : sample?.reason ?? (!sample ? 'No estimate' : ''));
  return <div class="load-readings" style={{top:top + "px"}}>
      <Meter label="Est. spindle" value={sample?.spindle_pct} unit="%" max={chart.maxPct}
        title="Estimated at programmed feed. Higher of mean power and torque as a percentage of available capacity." />
      <Meter label="Est. peak force" value={sample?.force_n} unit=" N" max={chart.maxN}
        title="Estimated peak cutter force at programmed feed" thrust={thrustText(sample)} />
      {message && <span class={state?.error ? 'failed' : ''}>{message}</span>}
  </div>;
}
