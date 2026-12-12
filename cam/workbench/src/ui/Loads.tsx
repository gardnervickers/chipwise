// Mounted only when Loads is on. Bin once per timeline, resize or reply.
// At playback rate only the cursor and the two meter values change.
import { useLayoutEffect, useMemo, useState } from 'preact/hooks';
import { api } from '../api.ts';
import { S, clockSig } from '../app/state.ts';
import { bins, LoadRequests, reading, targets, type Series } from '../lib/loads.ts';

function trace(values: Float64Array, max: number, bottom: number) {
  let path = '';
  values.forEach((v, i) => {
    if (v >= 0) path += 'M' + (i + .5) + ' ' + bottom + 'v-' + Math.max(1, Math.round(31*v/(max || 1)));
  });
  return path;
}

const number = new Intl.NumberFormat('en-US', {maximumFractionDigits:1});
function Meter({label, value, max, unit, title}: {label: string, value?: number | null, max: number, unit: string, title: string}) {
  return <div class="load-meter" title={title}>
    {label} <b class="num">{value == null ? '—' : number.format(value)}{unit}</b>
    <i><span style={{width:(max ? 100*(value ?? 0)/max : 0) + '%'}} /></i>
    {max > 0 && <span class="scale-max num">{number.format(max)}{unit}</span>}
  </div>;
}

export function Loads({timeline, x, head, width}: {timeline: any, x: [number, number][], head: number, width: number}) {
  const [requests] = useState(() => new LoadRequests());
  const rev = S.gen?.rev ?? S.job?.rev;
  const wanted = useMemo(() => targets(S.jobId, rev, timeline.setups, S.sims), [timeline, rev, S.jobId]);
  const [series, setSeries] = useState<Map<string, Series>>(new Map());
  useLayoutEffect(() => {
    setSeries(requests.sync(wanted, api.loads, setSeries));
  }, [wanted]);
  useLayoutEffect(() => () => { requests.clear(); }, []);
  const chart = useMemo(() => {
    const {spindle, force, maxPct, maxN} = bins(timeline.spans, x, series, width);
    return {maxPct, maxN, spindle:trace(spindle, maxPct, 32), force:trace(force, maxN, 68)};
  }, [timeline, x, width, series]);

  const {t} = clockSig.value;
  const span = timeline.spans[timeline.index(t)];
  const state = series.get(span.setup);
  const sample = reading(state?.samples, span, t);
  const message = state?.error || (!state || span.pending ? 'Awaiting simulation' :
    !state.samples ? 'Estimating…' : sample?.reason ?? (!sample ? 'No estimate' : ''));
  const limit = 32 - 31*100/chart.maxPct;
  return <div class="loads">
    <div class="load-readings">
      <Meter label="Est. spindle" value={sample?.spindle_pct} unit="%" max={chart.maxPct}
        title="Estimated at programmed feed. Higher of mean power and torque as a percentage of available capacity." />
      <Meter label="Est. peak force" value={sample?.force_n} unit=" N" max={chart.maxN}
        title="Estimated peak cutter force at programmed feed" />
      <span class={state?.error ? 'failed' : ''} title={message}>{message}</span>
    </div>
    <svg viewBox={`0 0 ${width} 69`} preserveAspectRatio="none" aria-hidden="true">
      <path class="grid" d={`M0 32H${width}M0 68H${width}`} />
      <path class="spindle" d={chart.spindle} />
      <path class="force" d={chart.force} />
      <path class="limit" d={`M0 ${limit}H${width}`} />
      <path class="cursor" d={`M${head * width} 0V69`} />
    </svg>
  </div>;
}
