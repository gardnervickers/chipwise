// Revision-bound comparison of alternative toolpaths for one generated operation.
import { clock, duration, h, icon } from './ui.js';
import { waitingForForce } from './roughing-progress.js';

export const supportsRoughingComparison = kind => kind?.nativeKind === 'roughing' && kind.roughingComparison === true;
export const supportsForceLimit = kind => supportsRoughingComparison(kind) && kind.roughingForceLimit === true;

export function parseForceLimit(text) {
  const raw = String(text ?? '').trim();
  if (!/^\+?(?:\d+(?:\.\d*)?|\.\d+)(?:e[+-]?\d+)?$/i.test(raw)) return null;
  const n = Number(raw);
  return Number.isFinite(n) && n > 0 ? n : null;
}

export function guidedLaunch(params) {
  if (params.has('force')) return { goal: 'force', draft: params.get('force') };
  return params.get('roughing') === '1' ? { goal: 'fast' } : null;
}

function passesLimit(option, limit) {
  const report = option?.forceLimit;
  return option?.eligible && [report, report?.posted].every(r => r?.limitN === limit &&
    Number.isFinite(r.peakN) && r.peakN >= 0 && r.peakN <= limit && Number.isInteger(r.samples) && r.samples > 0);
}

export const peakReplay = report => report?.posted?.peakN > report?.peakN ? report.posted : report;

export const refusedForceLimit = op => Number.isFinite(op?.maxCuttingForceN) && op.maxCuttingForceN > 0 && op.forceLimit?.status === 'refused';

export function canCompareRoughing(op, kind, goal = 'fast') {
  if (!op?.enabled || !supportsRoughingComparison(kind)) return false;
  if (goal === 'force') return supportsForceLimit(kind) && (op.status === 'generated' || refusedForceLimit(op));
  return op.status === 'generated';
}

export function guidedOperation(ops, kinds, goal) {
  const candidates = ops.filter(op => canCompareRoughing(op, kinds.find(kind => kind.id === op.kind), goal));
  return (goal === 'force' && candidates.find(refusedForceLimit)) || candidates[0];
}

export class RoughingComparison {
  run = null;
  regularResult = null;
  forceResult = null;

  start(context, goal = 'fast', maxCuttingForceN = null) {
    if (this.matches(context)) this.run.abort.abort();
    else this.close();
    if (goal === 'force' && this.forceResult?.maxCuttingForceN !== maxCuttingForceN) this.forceResult = null;
    this.run = { ...context, goal, maxCuttingForceN, draft: String(maxCuttingForceN ?? ''), phase: 'loading', abort: new AbortController(), options: [] };
    return this.run;
  }

  editLimit(context, draft = '') {
    if (parseForceLimit(draft) !== this.forceResult?.maxCuttingForceN) this.forceResult = null;
    if (!this.matches(context) || this.run.phase !== 'input') {
      this.start(context, 'force');
      this.run.phase = 'input';
    }
    this.run.draft = draft;
  }

  restore(context, goal, limit) {
    if (!this.matches(context)) return false;
    const result = goal === 'force' ? this.forceResult : this.regularResult;
    if (!result || (result.maxCuttingForceN ?? null) !== limit) return false;
    this.finish(this.start(context, goal, limit), result);
    return true;
  }

  matches(context) {
    return Boolean(context && this.run && ['jobId', 'opId', 'rev'].every(key => this.run[key] === context[key]));
  }

  finish(run, data) {
    if (this.run !== run) return;
    if (data.rev !== run.rev || data.opId !== run.opId) throw new Error('The comparison belongs to a different operation revision.');
    if ((data.maxCuttingForceN ?? null) !== run.maxCuttingForceN) throw new Error('The comparison used a different force limit.');
    if (!Array.isArray(data.options) || !data.options.some(o => o.id === 'current')) throw new Error('The comparison is missing the current path.');
    run.options = data.options;
    if (run.goal === 'force') {
      run.winner = run.options.find(o => o.id === data.winner && passesLimit(o, run.maxCuttingForceN)) ?? null;
      run.selected = run.winner ?? run.options.find(o => o.id !== 'current') ?? run.options.find(o => o.id === 'current');
      run.phase = 'ready';
      this.forceResult = data;
      return;
    }
    const pick = id => run.options.find(o => o.id === id && o.eligible) ?? null;
    run.picks = { fast: pick(data.winner), light: pick(data.lightest) };
    run.phase = 'ready';
    this.regularResult = data;
    this.setObjective(run.goal);
  }

  setObjective(goal) {
    const run = this.run;
    if (run?.phase !== 'ready' || !run.picks || !Object.hasOwn(run.picks, goal)) return;
    const suggested = run.picks[goal];
    const otherPick = run.picks[goal === 'fast' ? 'light' : 'fast'];
    const other = run.options.filter(o => o.id !== 'current');
    run.goal = goal;
    run.selected = suggested ?? run.options.find(o => o.id === 'current');
    run.alternative = [suggested, otherPick].find(o => o && o.id !== 'current') ?? other.find(o => o.eligible) ?? other[0] ?? null;
  }

  applicable(context) {
    const run = this.run;
    const s = run?.selected;
    if (!this.matches(context) || run.phase !== 'ready' || !s?.eligible || s.id === 'current' || !s.patch) return null;
    if (run.goal === 'force' && (parseForceLimit(run.draft) !== run.maxCuttingForceN ||
      !passesLimit(s, run.maxCuttingForceN) || s.patch.maxCuttingForceN !== run.maxCuttingForceN)) return null;
    return { jobId: run.jobId, rev: run.rev, opId: run.opId, patch: s.patch };
  }

  close() {
    this.run?.abort.abort();
    this.run = null;
    this.regularResult = this.forceResult = null;
  }
}

export const areaValue = n => Number.isFinite(n) ? Number(n.toPrecision(3)).toString() : '—';

export function traceBins(trace, limit = 80) {
  if (!Array.isArray(trace)) return [];
  const count = Math.min(limit, trace.length);
  const result = Array(count).fill(null);
  for (let i = 0; i < trace.length; i++) {
    const v = trace[i];
    if (!Number.isFinite(v) || v < 0) continue;
    const bin = Math.floor(i*count/trace.length);
    result[bin] = result[bin] === null ? v : Math.max(result[bin], v);
  }
  return result;
}

function cutTime(seconds) {
  if (!Number.isFinite(seconds)) return '—';
  const s = Math.round(seconds);
  if (s >= 3600) return duration(s).replace(/ 0 min$/, '');
  if (s < 60) return `${s} s`;
  const rest = s % 60;
  return `${Math.floor(s / 60)} min${rest ? ` ${rest} s` : ''}`;
}

function currentComparison(option, current) {
  if (!option?.score || !current.score) return '';
  const base = current.score.peakChipAreaMm2, peak = option.score.peakChipAreaMm2;
  let change = 'matches the current peak';
  if (base === 0 && peak > 0) change = `has a higher peak (${areaValue(peak)} mm²)`;
  else if (Math.abs(peak - base) > Math.max(1e-12, base * 1e-9)) {
    const percent = Math.round(Math.abs(peak - base) / base * 100);
    change = `has a peak ${percent < 1 ? 'less than 1' : percent}% ${peak < base ? 'lower' : 'higher'} than current`;
  }
  return `${option.label} ${change} and takes ${cutTime(option.score.seconds)}, compared with ${cutTime(current.score.seconds)} for the current path.`;
}

function recommendation(run, current) {
  const winner = run.picks[run.goal];
  const eligible = run.options.filter(o => o.eligible);
  const slotted = current.slotting?.sustained === true;
  if (!winner) return h('p.rough-reason', {}, !eligible.length ? 'No path passed the comparison checks.'
    : run.goal === 'fast' && !slotted ? 'No eligible path stays at or below the current estimated peak chip area.' : 'No suggested path is available.');
  const minimum = Math.min(...eligible.map(o => o.score?.peakChipAreaMm2).filter(Number.isFinite));
  let reason;
  if (run.goal === 'fast' && slotted) {
    reason = 'The current path showed sustained slotting. This is the fastest eligible path without sustained slotting in the samples.';
  } else if (eligible.length === 1) {
    reason = 'Only this path passed the comparison checks.';
  } else if (run.goal === 'fast') {
    reason = 'Fastest eligible path at or below the current estimated peak chip area.';
  } else if (winner.score.peakChipAreaMm2 > minimum) {
    const picked = winner.score.peakChipAreaMm2;
    reason = picked <= minimum * 1.01
      ? `Its estimated peak of ${areaValue(picked)} mm² is within 1% of the lowest sampled peak (${areaValue(minimum)} mm²). It is the fastest of those paths.`
      : 'The peaks agree within numerical tolerance. This is the fastest of those paths.';
  } else reason = 'This path has the lowest estimated peak chip area of the eligible paths.';
  return h('div.rough-recommendation', {},
    h('strong', {}, winner.id === 'current' ? 'Keep the current path' : `Suggested · ${winner.label}`),
    h('p', {}, reason, ' ', currentComparison(winner.id === 'current' ? run.alternative : winner, current)));
}

function traces(current, other) {
  const series = [current, other].filter(Boolean).map(o => ({ option: o, values: traceBins(o.score?.trace) }));
  if (!series.some(s => s.values.length)) return null;
  const max = Math.max(0, ...series.flatMap(s => s.values).filter(Number.isFinite));
  return h('figure.rough-chart', {},
    h('figcaption', {}, h('strong', {}, 'Modeled chip area'), h('span.num', {}, `0–${areaValue(max)} mm²`)),
    series.map(({ option, values }) => h('div.rough-chart-row', {},
      h('span', {}, option.id === 'current' ? 'Current' : 'Alternative'),
      h('div.rough-bars', { class: option.id === 'current' ? 'baseline' : '', 'aria-hidden': 'true' },
        values.map(v => h('i', { style: { height: v > 0 && max > 0 ? `max(1px, ${v/max*100}%)` : '0' } }))))),
    h('p', {}, 'Bin peaks over 0–100% of each path’s estimated time.'));
}

function measures(current, other) {
  const options = [current, other].filter(Boolean);
  const row = (name, format, tip) => h('tr', {}, h('th', { scope: 'row', title: tip }, name),
    options.map(o => h('td.num', {}, o.score ? format(o.score) : '—')));
  return h('table.rough-measures', { 'aria-label': 'Modeled roughing results' },
    h('thead', {}, h('tr', {}, h('td'), options.map(o => h('th', { scope: 'col' }, o.id === 'current' ? 'Current' : 'Alternative')))),
    h('tbody', {},
      row('Peak chip area', s => `${areaValue(s.peakChipAreaMm2)} mm²`, 'Estimated peak cross-section of chips cut by the flutes together'),
      row('Operation time', s => cutTime(s.seconds), 'Estimated duration of this operation'),
      options.some(o => Number.isFinite(o.score?.maxSampledMeanTangentialN))
        ? row('Max mean force', s => Number.isFinite(s.maxSampledMeanTangentialN) ? `${areaValue(s.maxSampledMeanTangentialN)} N` : '—',
          'Highest sampled cycle-average tangential force at the cutter perimeter, using this operation’s Chipwise energy estimate') : null));
}

function modelDetails(options) {
  return h('details.rough-model', {}, h('summary', {}, 'How is the cut estimated?'),
    h('p', {}, 'A smaller peak chip area means a lighter cut at the heaviest sampled point. The model samples the path through the remaining stock. At each point it adds the chip cross-sections of the engaged side edges. Cutting at the tool end counts more near its outer radius. The model assumes straight, equally spaced flutes.'),
    options.some(o => Number.isFinite(o?.score?.maxSampledMeanTangentialN))
      ? h('p', {}, 'Max mean force is the largest sampled tangential force averaged over one cutter revolution. It uses the cutting energy estimated for this operation.') : null);
}

function pathChoice(option, run, choose) {
  const current = option.id === 'current';
  return h('button.rough-path', {
    'aria-pressed': String(run.selected?.id === option.id),
    'aria-label': `${option.preview?.segments?.length ? 'Preview' : 'Select'} ${current ? 'current path' : 'alternative path'} · ${option.label}`,
    disabled: run.phase === 'applying', onClick: () => choose(option),
  }, h('i', { 'aria-hidden': 'true' }),
  h('span', {}, h('small', {}, current ? 'Current' : 'Alternative'), h('b', {}, option.label)));
}

function slottingDetails(option,witness) {
  const slot=option?.slotting;
  if (!slot || !Number.isFinite(slot.longestRunMm)) return null;
  return h('details.rough-model', {}, h('summary', {}, `Longest sampled full-width cut · ${areaValue(slot.longestRunMm)} mm`),
    h('p', {}, `Sampled full-width travel totals ${areaValue(slot.sampledDistanceMm)} mm with a ${areaValue(slot.cutterDiameterMm)} mm cutter. Each run tracks level side cutting in remaining stock.`),
    validPoint(slot.longestPoint) && h('p', {}, `First sampled point of the longest run · ${coordinates(slot.longestPoint)}.`,
      option.preview?.segments?.length && witness ? h('button.btn.quiet', {onClick:()=>witness(slot.longestPoint)}, 'Show on path') : null));
}

function transitionDetails(policy) {
  if (policy?.policy !== 'steady-in-cut') return null;
  const source=policy.accelerationSource==='machineProfile'?'machine profile':'planning default';
  return h('details.rough-model', {}, h('summary', {}, `Feed changes in the cut · ${policy.loadedFeedChanges}`),
    h('p', {}, `${policy.steadyCutRuns} steady cutting runs, ${policy.clearFeedChanges} feed changes in clear motion and ${policy.controllerLimitedTransitions} transitions limited by controller acceleration.`),
    h('p', {}, `Planning acceleration is ${areaValue(policy.accelerationMmS2)} mm/s² (${source}). The G-code commands feed targets. The controller accelerates to them along the exact path in G61 mode.`));
}

function forceInput(run, { editLimit, schedule }) {
  const submitting = run.phase === 'loading', measured = run.phase === 'ready' || run.phase === 'applying';
  const submit = h('button.btn', { type: 'submit', class: run.phase === 'input' ? 'primary' : '',
    disabled: submitting || measured || !parseForceLimit(run.draft) }, submitting ? 'Comparing…' : measured ? 'Compared' : 'Find schedule');
  const input = h('input', {
    id: 'rough-force-limit', type: 'text', inputMode: 'decimal', autocomplete: 'off', required: true,
    value: run.draft, disabled: run.phase === 'applying', 'aria-describedby': measured ? null : 'rough-force-hint', onInput: e => {
      const field = e.currentTarget;
      submit.disabled = parseForceLimit(field.value) === null;
      editLimit(field.value, field.selectionStart);
    },
  });
  return h('form.rough-force-input', { onSubmit: e => {
    e.preventDefault();
    const n = parseForceLimit(input.value);
    if (n !== null && !submit.disabled) schedule(n);
  } }, h('label', { htmlFor: 'rough-force-limit' }, 'Maximum cutting force'),
  h('div.rough-force-entry', {}, h('span', {}, input, h('b', { 'aria-hidden': 'true' }, 'N')), submit),
  measured ? null : h('p.rough-note', { id: 'rough-force-hint' }, 'Enter a positive limit in newtons. Feeds can slow down where the cut is heaviest.'));
}

const validPoint = point => Array.isArray(point) && point.length === 3 && point.every(Number.isFinite);
const coordinates = point => ['X','Y','Z'].map((axis,i) => `${axis} ${areaValue(point[i])}`).join('   ') + ' mm';

function forceTrace(report, witness) {
  // Native and posted replays can have slightly different clocks and peak positions.
  // Keep every force bin paired with its own replay's feed, clock and witness.
  const force = report.trace, feed = report.feedTrace;
  if (!Array.isArray(force) || !force.length) return null;
  const n = force.length, peakBin = Math.max(0, force.indexOf(Math.max(...force)));
  let active = -1;
  const cursor = h('i.force-cursor', { hidden: true, 'aria-hidden': 'true' });
  const value = h('div.trace-value', {}, 'Inspect the cut');
  const location = h('div.trace-location', {}, 'Hover, tap or use the arrow keys.');
  const show = index => {
    const i = Math.min(n-1, Math.max(0, index));
    if (active === i) return;
    active = i;
    const point = report.tracePoints?.[i];
    const span = `${clock(report.seconds*i/n)}–${clock(report.seconds*(i+1)/n)}`;
    const reading = `${span} · ${areaValue(force[i])} N · ${areaValue(feed?.[i])} mm/min max`;
    cursor.hidden = false;
    cursor.style.left = `${100*(i+0.5)/n}%`;
    value.textContent = reading;
    location.textContent = validPoint(point) ? coordinates(point) : 'No sampled position in this bin.';
    plot.setAttribute('aria-valuenow',String(i+1));
    plot.setAttribute('aria-valuetext',reading + '. ' + location.textContent);
    witness?.(validPoint(point) ? point : null);
  };
  const reset = () => {
    active = -1;
    cursor.hidden = true;
    value.textContent = 'Inspect the cut';
    location.textContent = 'Hover, tap or use the arrow keys.';
    plot.setAttribute('aria-valuenow',String(peakBin+1));
    plot.setAttribute('aria-valuetext',`Overall peak ${areaValue(report.peakN)} N`);
    witness?.();
  };
  const fromPointer = e => {
    const bounds = e.currentTarget.getBoundingClientRect();
    if (bounds.width > 0) show(Math.floor((e.clientX - bounds.left) / bounds.width * n));
  };
  const row = (label, units, bins, limit) => {
    if (!Array.isArray(bins) || !bins.length) return null;
    const max = Math.max(limit ?? 0, ...bins.filter(Number.isFinite)) * (limit ? 1.1 : 1);
    return h('div.rough-force-trace', {}, h('div', {}, h('span', {}, label), h('span.num', {}, `0–${areaValue(max)} ${units}`)),
      h('div.rough-bars', { class: limit == null ? 'baseline' : '', 'aria-hidden': 'true' },
        bins.map(v => h('i', { style: { height: v > 0 && max > 0 ? `max(1px, ${v/max*100}%)` : '0' } })),
        limit != null && max > 0 ? h('span.force-threshold', { style: { bottom: `clamp(0px, ${limit/max*100}%, calc(100% - 1px))` } }) : null));
  };
  const plot = h('div.force-plot', {
    tabIndex: 0, role: 'slider', 'aria-label': 'Inspect force and feed by operation time', 'aria-valuemin': 1,
    'aria-valuemax': n, 'aria-valuenow': peakBin+1, 'aria-valuetext': `Overall peak ${areaValue(report.peakN)} N`,
    onPointerdown: fromPointer, onPointermove: e => { if (e.pointerType === 'mouse' || e.buttons) fromPointer(e); },
    onPointerleave: e => { if (e.pointerType === 'mouse') reset(); }, onBlur: reset,
    onFocus: () => { if (active === -1) show(peakBin); },
    onKeydown: e => {
      const i = active < 0 ? peakBin : active;
      const next = {ArrowLeft:i-1, ArrowDown:i-1, ArrowRight:i+1, ArrowUp:i+1, Home:0, End:n-1, PageDown:i-10, PageUp:i+10}[e.key];
      if (next === undefined) return;
      e.preventDefault(); e.stopPropagation(); show(next);
    },
  }, row('Peak force', 'N', force, report.limitN), row('Cutting feed', 'mm/min', feed), cursor);
  return h('figure.rough-chart', {}, h('figcaption', {}, h('strong', {}, 'Scheduled cut'), h('span.limit-key', {}, `${areaValue(report.limitN)} N limit`)),
    plot, h('div.trace-axis', {}, h('span', {}, '0:00'), h('span', {}, clock(report.seconds))),
    h('div.trace-reading', {}, value, location));
}

function forceResults(run, choose, witness) {
  const selected = run.selected, limit = run.maxCuttingForceN;
  const nominal = run.options.find(o => o.id === 'current')?.comparisonState === 'nominal-reference';
  const report = selected?.forceLimit?.limitN === limit ? selected.forceLimit : null;
  const replay = peakReplay(report);
  const readout = (value, unit) => Number.isFinite(value) ? `${areaValue(value)} ${unit}` : '—';
  const point = replay?.peakPoint;
  const heat = selected?.preview?.feedMmMin;
  const delta = report?.seconds - report?.unlimitedSeconds;
  const timeChange = Number.isFinite(delta) && Math.abs(delta) >= 0.5
    ? `${cutTime(Math.abs(delta))} ${delta > 0 ? 'longer' : 'faster'} after scheduling` : null;
  return [
    run.winner ? h('div.rough-recommendation', {}, h('strong', {}, `Suggested · ${run.winner.label}`),
      h('p', {}, 'Fastest passing path after adjusting and replaying the feeds.'))
      : h('p.rough-warning', { role: 'status' }, `No path passed the checks at ${areaValue(limit)} N.`),
    nominal && h('p.rough-note', {}, 'The saved force limit was refused. The nominal reference shows the saved geometry with that limit temporarily removed.'),
    h('label.rough-alternatives', {}, 'Inspect path', h('select', { disabled: run.phase === 'applying',
      onChange: e => choose(run.options.find(o => o.id === e.target.value)) },
    run.options.map(o => h('option', { value: o.id, selected: selected === o }, o.label,
      o.id === 'current' ? (nominal ? ' (nominal reference)' : ' (reference)') : o.comparisonState === 'slower' ? ' (skipped)' : !o.eligible ? ' (unavailable)' : '')))),
    selected?.comparisonState === 'slower'
      ? h('p.rough-note', {}, 'Skipped before force replay. ', selected.reason || 'Its shortest possible time exceeds a passing path.')
      : selected?.id === 'current' ? h('p.rough-note', {}, selected.reason || (nominal ? 'This reference has no verified feed schedule.' : 'Current program, before comparing feed schedules.'))
        : selected && !selected.eligible && h('p.rough-warning', {}, selected.reason || 'This path is ineligible.'),
    report && h('div.rough-force-peak', {}, h('span', {}, 'Replayed peak'),
      h('div.num', {}, h('b', {}, readout(replay.peakN, 'N')), h('small', {}, ` / ${areaValue(limit)} N limit`)),
      Number.isFinite(report.unlimitedPeakN) ? h('small', {}, `${readout(report.unlimitedPeakN, 'N')} before scheduling this path`) : null),
    report && forceTrace(replay, witness),
    heat?.length && heat.length === selected.preview.segments.length && heat.every(v => v > 0 && Number.isFinite(v))
      ? h('div.path-feed-key', {}, h('b', {}, 'Path feed'), h('i', { 'aria-hidden': 'true' }), h('span', {}, 'Slower → faster')) : null,
    report && h('div.rough-force-stats', {},
      h('div', {}, h('span', {}, 'Operation time'), h('b.num', {}, cutTime(report.seconds)),
        timeChange && h('small', {}, timeChange)),
      h('div', {}, h('span', {}, 'Cutting feeds'), h('b.num', {}, `${areaValue(report.minFeedMmMin)}–${areaValue(report.maxFeedMmMin)} mm/min`),
        Number.isInteger(report.limitedMotions) && Number.isInteger(report.cuttingMotions)
          ? h('small', {}, `${report.limitedMotions.toLocaleString()} of ${report.cuttingMotions.toLocaleString()} cutting moves slowed`) : null)),
    validPoint(point) && h('p.rough-note', {}, 'Peak location · ', coordinates(point)),
    selected?.preview?.partial && h('p.rough-note', {}, 'Preview shows sampled path segments.'),
    slottingDetails(selected,witness),
    report && transitionDetails(report.transitions),
    report && h('details.rough-model', {}, h('summary', {}, 'How was the limit checked?'),
      h('p', {}, `Planned path · ${readout(report.peakN, 'N')} at ${report.samples?.toLocaleString() ?? '—'} sampled positions.`),
      report.posted && h('p', {}, `Posted G-code · ${readout(report.posted.peakN, 'N')} at ${report.posted.samples.toLocaleString()} sampled positions`,
        Number.isInteger(report.posted.peakLine) ? `, peak on line ${report.posted.peakLine}.` : '.'),
      h('p', {}, 'The chart shows the replay with the higher peak. Both estimate a resultant force bound by adding tooth-force magnitudes at sampled positions. Actual machine forces and peaks between samples can differ.'),
      report.model?.material && h('p', {}, `Model · ${report.model.material}, ${report.model.flutes} straight flutes.`)),
    selected?.verification?.stockReviewRequired && h('p.rough-warning', {}, 'Existing stock review still required before export.'),
  ];
}

export function roughingPanel(op, run, controls) {
  const { close, retry, choose, alternative, objective, apply, canApply, forceSupported } = controls;
  const actions = [];
  let content;
  const current = run.options.find(o => o.id === 'current');
  const force = run.goal === 'force';
  const modes = controls.regularSupported === false ? [] : [['fast', 'Faster cut'], ['light', 'Lighter cut']];
  if (forceSupported || force) modes.push(['force', 'Force limit']);
  const goalControls = modes.length > 1 && h('div.seg.rough-goals', { role: 'group', 'aria-label': 'Roughing goal' },
    modes.map(([goal, label]) => h('button', { 'aria-pressed': String(run.goal === goal), disabled: run.phase === 'applying',
      onClick: () => objective(goal) }, label)));
  if (run.phase === 'loading') {
    if (force) {
      const title = h('b', {}, run.progress?.title ?? waitingForForce);
      const candidate = h('small', { hidden: !run.progress?.candidate }, run.progress?.candidate);
      controls.bindProgress?.(p => {
        title.textContent = p.title;
        candidate.textContent = p.candidate;
        candidate.hidden = !p.candidate;
      });
      content = h('div.rough-progress.force-progress', { role: 'status', 'aria-atomic': 'true' }, h('i.dot.busy'), h('div', {}, title, candidate));
    } else content = h('p.rough-progress', { role: 'status' }, h('i.dot.busy'), 'Generating and measuring roughing paths…');
    actions.push(h('button.btn.quiet', { onClick: close }, 'Cancel'));
  } else if (run.phase === 'failed') {
    content = h('p.why.warn', { role: 'alert' }, run.error);
    actions.push(h('button.btn.quiet', { onClick: close }, 'Keep current'));
    if (!force) actions.push(h('button.btn', { onClick: retry }, 'Try again'));
  } else if (force) {
    content = run.phase === 'input' ? null : forceResults(run, choose, controls.witness);
    actions.push(h('button.btn.quiet', { disabled: run.phase === 'applying', onClick: close }, 'Keep current'));
    if (canApply || run.phase === 'applying') actions.push(h('button.btn.primary', { disabled: !canApply, onClick: apply },
      run.phase === 'applying' ? 'Applying…' : 'Use this schedule'));
  } else {
    const other = run.alternative;
    const alternatives = run.options.filter(o => o.id !== 'current');
    const selected = run.selected;
    const previewed = selected?.preview;
    content = [
      recommendation(run, current),
      alternatives.length > 1 ? h('label.rough-alternatives', {}, 'Compare with',
        h('select', { disabled: run.phase === 'applying', onChange: event => alternative(alternatives.find(o => o.id === event.target.value)) },
          alternatives.map(o => h('option', { value: o.id, selected: o.id === other?.id }, o.label)))) : null,
      h('div.rough-choices', {}, pathChoice(current, run, choose), other && pathChoice(other, run, choose)),
      previewed?.partial ? h('p.rough-note', {}, 'Preview shows sampled path segments.')
        : selected && !previewed?.segments?.length ? h('p.rough-note', {}, 'No generated preview for this path.') : null,
      measures(current, other), traces(current, other), modelDetails([current, other]),
      slottingDetails(selected,controls.witness),
      ['feed','plunge','rpm'].some(key => Object.hasOwn(selected?.patch?.params ?? {}, key))
        ? h('p.rough-note', {}, 'Applying keeps the current feeds and spindle speed as operation overrides.') : null,
      selected?.verification?.stockReviewRequired
        ? h('p.rough-warning', {}, 'Existing stock review still required before export.') : null,
      [current, other].filter(o => o && !o.eligible).map(o => h('p.rough-warning', {}, h('b', {}, `${o.label}. `), o.reason || 'Unavailable for this operation.')),
    ];
    actions.push(h('button.btn.quiet', { disabled: run.phase === 'applying', onClick: close }, 'Keep current'));
    if (selected?.id !== 'current' && selected?.patch && selected?.eligible) {
      actions.push(h('button.btn.primary', { disabled: !canApply, onClick: apply }, run.phase === 'applying' ? 'Applying…' : 'Use this path'));
    }
  }
  return h('section.card.rough-comparison', { 'aria-label': 'Roughing path comparison' },
    h('header', {}, h('div', {}, h('h3', {}, 'Roughing paths'), h('p', {}, op.name)),
      h('button.icon-btn', { title: 'Close comparison', onClick: close }, icon('close'))),
    h('div.rough-body', {}, goalControls, force ? forceInput(run, controls) : null, content), h('footer', {}, actions));
}
