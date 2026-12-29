// The timeline under the view: the job clock as a stock burn-down. Each
// toolpath gets a segment (width grows with the square root of its time so
// short ones stay visible); the amber line is material still to remove; red
// marks are the dangers the replay found, each a click away. Switched to
// Operation, the track is the toolpath at the playhead alone (OpTrack.tsx).
import { useMemo, useRef, useState, useLayoutEffect } from 'preact/hooks';
import { moveCss, moveLabel } from '../../view/moves.js';
import { timingLabel, timingTitle } from '../../contracts/feedback.js';
import { S, clockSig, redraw, version } from '../app/state.ts';
import { SPEEDS, collisionStops, inspectScope, scopable, scoped, scopeStrip, scrubTo, setScope, setSpeed, showMark, stepSpeed, togglePlay } from '../app/plan.ts';
import { clockState } from '../app/feedback.ts';
import { clock } from '../lib/format.ts';
import { opClock } from '../lib/scope.ts';
import { Icon, IconButton, cx } from './kit.tsx';
import { Loads } from './Loads.tsx';
import { OpTrack, zoomScope } from './OpTrack.tsx';
import '../styles/timeline.css';

const W = 1000;
const whole = new Intl.NumberFormat('en-US', {maximumFractionDigits:0});

interface Layout {spans: any[], x: [number, number][]}

function layoutOf(timeline: any): Layout {
  const spans = timeline.spans;
  if (!spans.length) return {spans, x:[]};
  const gaps = spans.map((s: any, k: number) => k === 0 ? 0 : s.setup !== spans[k - 1].setup ? 16 : 3);
  const weights = spans.map((s: any) => Math.sqrt(Math.max(.5, s.t1 - s.t0)));
  const room = W - gaps.reduce((a: number, b: number) => a + b, 0), sum = weights.reduce((a: number, b: number) => a + b, 0);
  let x = 0;
  return {spans, x:spans.map((s: any, k: number) => { x += gaps[k]; const x0 = x; x += weights[k] / sum * room; return [x0, x] as [number, number]; })};
}

function xAt(timeline: any, L: Layout, t: number) {
  const k = timeline?.index(t) ?? -1;
  if (k < 0 || !L.x.length) return 0;
  const s = L.spans[k], [x0, x1] = L.x[k];
  return x0 + (x1 - x0) * Math.max(0, Math.min(1, (t - s.t0) / Math.max(1e-9, s.t1 - s.t0)));
}

function timeAt(L: Layout, x: number) {
  if (!L.x.length) return 0;
  let k = L.x.length - 1;
  for (let j = 0; j < L.x.length; j++) if (x < L.x[j][1] + (j < L.x.length - 1 ? (L.x[j + 1][0] - L.x[j][1]) / 2 : 1)) { k = j; break; }
  const f = Math.max(0, Math.min(1, (x - L.x[k][0]) / (L.x[k][1] - L.x[k][0])));
  return L.spans[k].t0 + f * (L.spans[k].t1 - L.spans[k].t0);
}

function Track({timeline, L}: {timeline: any, L: Layout}) {
  version.value;
  const track = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(800);
  useLayoutEffect(() => {
    const el = track.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setWidth(el.clientWidth || 800));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  const {t} = clockSig.value;
  const head = xAt(timeline, L, t);
  const k = timeline.index(t);
  const dragging = useRef(false);
  const at = (e: PointerEvent) => {
    const r = track.current!.getBoundingClientRect();
    scrubTo(timeAt(L, Math.max(0, Math.min(W, (e.clientX - r.left) / r.width * W))));
  };
  // Label an op only where its number clears the last label drawn, and
  // with its name too where its segment has room for it.
  const ticks = useMemo(() => {
    const px = width / W;
    let last = -Infinity;
    const out: {mid: number, label: string, room: number, title: string, k: number}[] = [];
    L.spans.forEach((s, j) => {
      const mid = (L.x[j][0] + L.x[j][1]) / 2;
      if ((mid - last) * px < 26) return;
      last = mid;
      const op = S.doc?.ops.get(s.op), n = op?.n ?? j + 1;
      const room = (L.x[j][1] - L.x[j][0]) * px - 8;
      out.push({mid, k:j, room, label:op?.name && room >= 70 ? `${n} ${op.name}` : String(n),
        title:[op ? `${n} · ${op.name}` : String(n), timingTitle(s.timing)].filter(Boolean).join(' · ')});
    });
    return out;
  }, [L, width]);
  // Red marks at each danger; marks closer than a few pixels draw as one.
  const marks = useMemo(() => {
    const shown: {x: number, key: string, text: string, count: number, hot: boolean}[] = [];
    for (const stop of collisionStops()) {
      if (stop.t == null) continue;
      const x = xAt(timeline, L, stop.t), last = shown.at(-1);
      if (last && (x - last.x) * width / W < 6) { last.count++; if (stop.key === S.hotError) last.hot = true; continue; }
      shown.push({x, key:stop.key, text:stop.text, count:1, hot:stop.key === S.hotError});
    }
    return shown;
  }, [L, timeline, width, S.hotError, S.stops]);
  // Burn-down: the stock still to remove, once the sims are measured.
  const burn = useMemo(() => {
    if (!timeline.measured || !(timeline.toRemove > 0) || !L.x.length) return '';
    const total = timeline.toRemove;
    let rem = total;
    const y = (v: number) => (28 - 24 * v / total).toFixed(1);
    let d = `M${L.x[0][0]} 28 L${L.x[0][0]} ${y(rem)}`;
    L.spans.forEach((s, j) => { d += ` L${L.x[j][0].toFixed(1)} ${y(rem)}`; rem -= s.removed ?? 0; d += ` L${L.x[j][1].toFixed(1)} ${y(Math.max(0, rem))}`; });
    return d + ` L${L.x.at(-1)![1]} 28 Z`;
  }, [L, timeline]);
  const keys = (e: KeyboardEvent) => {
    if (e.key === ' ') { e.preventDefault(); togglePlay(); return; }
    const total = timeline.limit, step = Math.max(1, total / 200), page = Math.max(step, total / 10);
    const to = ({ArrowRight:t + step, ArrowUp:t + step, ArrowLeft:t - step, ArrowDown:t - step, PageUp:t + page, PageDown:t - page, Home:0, End:total} as Record<string, number>)[e.key];
    if (to === undefined) return;
    e.preventDefault();
    scrubTo(Math.max(0, Math.min(total, to)));
  };
  return <div class={cx('track', timeline.fence != null && 'fenced')} ref={track} role="slider" tabIndex={0} aria-label="Position in the job"
    aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(head / 10)} onKeyDown={keys}
    onPointerDown={(e) => { if ((e.target as HTMLElement).closest('.marks button')) return; dragging.current = true; track.current!.setPointerCapture(e.pointerId); at(e); }}
    onPointerMove={(e) => { if (dragging.current) at(e); }}
    onPointerUp={() => { dragging.current = false; }} onPointerCancel={() => { dragging.current = false; }}>
    {!L.spans.length ? <div class="empty">No toolpath time yet</div> : <>
      <svg viewBox={`0 0 ${W} 30`} preserveAspectRatio="none" aria-hidden="true">
        <defs><pattern id="hatch" width="8" height="8" patternUnits="userSpaceOnUse" patternTransform="rotate(45)"><rect width="8" height="8" fill="rgba(190,220,255,.04)" /><rect width="3" height="8" fill="rgba(190,220,255,.12)" /></pattern></defs>
        {L.spans.map((s, j) => <g key={s.op}>
          <rect class={s.pending ? 'pend' : cx('seg', j === k && 'cur')} x={L.x[j][0]} y={0} width={L.x[j][1] - L.x[j][0]} height={28} rx={2}><title>{[
            S.doc?.ops.get(s.op) && `${S.doc.ops.get(s.op).n} · ${S.doc.ops.get(s.op).name}`, timingTitle(s.timing),
          ].filter(Boolean).join(' · ')}</title></rect>
          <rect class="pf" x={L.x[j][0]} y={26} height={2} width={j < k ? L.x[j][1] - L.x[j][0] : j === k ? Math.max(0, head - L.x[j][0]) : 0} />
        </g>)}
        {burn && <path d={burn} fill="rgba(245,165,36,.28)" stroke="#f5a524" stroke-width="1.5" vector-effect="non-scaling-stroke" />}
        {S.showLoads && <Loads timeline={timeline} x={L.x} width={width} units={W} />}
      </svg>
      <div class="ticks">{ticks.map((tk) => <span key={tk.k} class={tk.k === k ? 'on' : ''} style={{left:`${(tk.mid / W * 100).toFixed(2)}%`, maxWidth:`${Math.max(24, tk.room).toFixed(0)}px`}} title={tk.title}>{tk.label}</span>)}</div>
      <div class="marks">{marks.map((m) => {
        const label = m.count > 1 ? `${m.text} (+${m.count - 1} more here)` : m.text;
        return <button key={m.key} class={m.hot ? 'hot' : ''} style={{left:`${(m.x / W * 100).toFixed(2)}%`}} title={label} aria-label={label}
          onPointerDown={(e) => e.stopPropagation()} onClick={() => showMark(m.key)} />;
      })}</div>
      <div class="head" style={{left:`${head / W * 100}%`}} />
    </>}
  </div>;
}

// What is at the playhead: the toolpath and its move type, which always
// show together, then the feed the machine reaches, the spindle speed and
// the programmed feed where that is higher. The numbers sit on one line
// that clips what wraps, so where room runs out the last go whole, never
// cut; the name gives way last.
function Info({label, motion}: {label: string, motion: any}) {
  const actual = motion && whole.format(motion.actual), feed = motion && whole.format(motion.feed);
  return <span class="tl-info">
    <span class="tl-who">
      <span class="tl-name">{label}</span>
      {motion && <span class="tl-move" style={{'--mc':moveCss(motion.move)} as any}><i />{moveLabel(motion.move) || 'Feed'}</span>}
    </span>
    {motion?.feed > 0 && <span class="num">{actual} mm/min</span>}
    {motion?.rpm > 0 && <span class="num">{whole.format(motion.rpm)} rpm</span>}
    {motion?.feed > 0 && actual !== feed && <span class="num" title="Programmed feed">F{feed}</span>}
  </span>;
}

// The head's layout depends only on the timeline's width (timeline.css):
// nothing played, scrubbed or switched moves the track. The clock keeps
// the width of its longest reading, and the zoom buttons keep their place
// while the whole job plays.
export function Timeline() {
  version.value;
  const timeline = S.timeline;
  const L = useMemo(() => layoutOf(timeline), [timeline]);
  const {t, playing, label, motion} = clockSig.value;
  // One toolpath plays alone while it is in the job; until it can play
  // (made again, simulated) its track waits.
  const single = Boolean(S.scope && S.doc?.ops.has(S.scope)), span = single ? scoped() : null;
  const cuts = span && scopeStrip(span).cuts;
  // While a plan is made the laid-out clock is no plan's: the clock reads
  // the settled time before it, or what is made so far (feedback.ts).
  const reading = clockState(null, t);
  const jobClock = !timeline.total || reading.total == null ? '' : reading.at != null ? `${clock(reading.at)} / ${clock(reading.total)}` : clock(reading.total);
  const previous = single && span && reading.tag === 'previous';
  const timing = single ? span?.timing : reading.timing;
  const longest = Math.max(17, 2 * clock(timeline.total).length + 3, span ? opClock(span.t1 - span.t0, span.t1 - span.t0, true).length : 0);
  const index = timeline.index(t);
  const prev = timeline.spans[Math.max(0, index - 1)];
  const next = timeline.spans[index + 1];
  return <div class="tl">
    <div class="transport" role="group" aria-label="Playback">
      <IconButton icon="previous" small label="Previous operation" disabled={single || !prev || t <= prev.t0} onClick={() => scrubTo(prev.t0)} />
      <button class="play" onClick={togglePlay} disabled={!timeline.total || (single && !span)} aria-label={playing ? 'Pause' : single ? 'Play the toolpath' : 'Play the job'} title={playing ? 'Pause (Space)' : 'Play (Space)'}>
        <Icon name={playing ? 'pause' : 'play'} />
      </button>
      <IconButton icon="next" small label="Next operation" disabled={single || !next || next.t0 >= timeline.limit} onClick={() => scrubTo(next.t0)} />
    </div>
    <div class="head tl-bar">
      <span class="play-range" role="group" aria-label="Play">
        <button aria-pressed={!single} onClick={() => setScope(false)}>{S.focus ? 'Setup' : 'Job'}</button>
        <button aria-pressed={single} disabled={!single && !scopable()} onClick={() => setScope(true)}>Operation</button>
      </span>
      <Info label={label} motion={motion} />
      <span class="num clock" style={{minWidth:`${longest}ch`}} title={[
        timingTitle(timing), single && jobClock && ['Job', jobClock, reading.tag, timingLabel(reading.timing)].filter(Boolean).join(' '),
      ].filter(Boolean).join(' · ') || undefined}>
        {previous && <small class="clock-tag">was </small>}
        {single ? span ? opClock(t - span.t0, span.t1 - span.t0, Boolean(S.scopeView)) : '' : jobClock}
        {(single ? span : jobClock) && timingLabel(timing) && <small class="clock-tag quiet timing-tag">{timingLabel(timing)}</small>}
      </span>
      {/* One slot for job status or the operation's inspection controls. */}
      {single ? <span class="tl-inspect" role="group" aria-label="Inspect toolpath">
        <button disabled={!span} title={cuts ? "Inspect the start of the first Cutting move" : "Inspect the start of the toolpath"} onClick={() => inspectScope('entry')}>{cuts ? 'Entry' : 'Start'}</button>
        <button disabled={!span} title={cuts ? "Inspect the end of the last Cutting move" : "Inspect the end of the toolpath"} onClick={() => inspectScope('exit')}>{cuts ? 'Exit' : 'End'}</button>
        <button disabled={!span || !S.scopeView} title="Fit the whole toolpath" onClick={() => inspectScope('fit')}>Fit</button>
      </span> : <span class={cx('clock-tag', reading.tag === 'checking' && 'quiet', jobClock && reading.tag && 'on')}>{jobClock && reading.tag}</span>}
      <span class={cx('zoom', !single && 'idle')} aria-hidden={!single}>
        <IconButton icon="zoomOut" label="Zoom out" small disabled={!span || !S.scopeView} tabIndex={single ? 0 : -1} onClick={() => zoomScope(2)} />
        <IconButton icon="zoomIn" label="Zoom in" small disabled={!span} tabIndex={single ? 0 : -1} onClick={() => zoomScope(.5)} />
      </span>
      <button class="toggle-loads" aria-pressed={S.showLoads} title={S.showLoads ? "Hide estimated loads" : "Show estimated spindle load and peak cutter force"}
        onClick={() => { S.showLoads = !S.showLoads; redraw(); }}>Loads</button>
      <span class="speed" role="group" aria-label="Playback speed">
        <button onClick={() => stepSpeed(-1)} disabled={S.speed === SPEEDS[0]} title="Slower ( [ key )" aria-label="Slower">−</button>
        <select value={String(S.speed)} title="Playback speed. 1× runs moves in real time. Tool changes are skipped." aria-label="Playback speed"
          onChange={(e) => { setSpeed(Number((e.currentTarget as HTMLSelectElement).value)); (e.currentTarget as HTMLSelectElement).blur(); }}>
          {SPEEDS.map((v) => <option key={v} value={String(v)}>{v}×</option>)}
        </select>
        <button onClick={() => stepSpeed(1)} disabled={S.speed === SPEEDS.at(-1)} title="Faster ( ] key )" aria-label="Faster">+</button>
      </span>
    </div>
    {single ? <OpTrack /> : <Track timeline={timeline} L={L} />}
  </div>;
}
