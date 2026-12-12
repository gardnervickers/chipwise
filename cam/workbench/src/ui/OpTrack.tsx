// One toolpath across the track, in real seconds: its moves as its setup's
// simulation times them, coloured as the view draws them, a ruler from the
// toolpath's start, and its dangers. Zoomed in, the whole toolpath shows
// small beneath with the window in view. What is drawn is bounded by the
// track's width, however many moves the toolpath has; playback only moves
// the playhead.
import { useMemo, useRef, useState, useLayoutEffect } from 'preact/hooks';
import { moveCss, moveLabel } from '../../view/moves.js';
import { S, clockSig, redraw, version } from '../app/state.ts';
import { collisionStops, scoped, scrubTo, showMark, simFor, togglePlay } from '../app/plan.ts';
import { bars, following, panned, ruler, runAt, runsOf, stamp, within, zoomed, type Run } from '../lib/scope.ts';
import { Loads } from './Loads.tsx';
import { cx } from './kit.tsx';

const STRIP = 26;
const label = (move: string | null) => moveLabel(move) || 'Feed';

// The toolpath's runs, made once per simulation and toolpath.
const made = new WeakMap<object, Map<string, Run[]>>();
function runsFor(span: any): Run[] {
  const sim = simFor(span);
  if (!sim) return [];
  let byOp = made.get(sim);
  if (!byOp) made.set(sim, byOp = new Map());
  const key = `${span.op}@${span.local0}`;
  if (!byOp.has(key)) byOp.set(key, runsOf(sim, span.op, span.local0));
  return byOp.get(key)!;
}

// Zooms the toolpath in view by `factor` (under 1 is in), about the
// playhead while it is in view, else about the middle.
export function zoomScope(factor: number, focus?: number) {
  const span = scoped();
  if (!span) return;
  const d = span.t1 - span.t0, [a, b] = within(S.scopeView, d), head = S.t - span.t0;
  S.scopeView = zoomed(S.scopeView, d, factor, focus ?? (head >= a && head <= b ? head : (a + b) / 2));
  redraw();
}

function useWidth(ref: {current: HTMLElement | null}) {
  const [width, setWidth] = useState(800);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setWidth(Math.max(1, Math.round(el.clientWidth)) || 800));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  return width;
}

export function OpTrack() {
  version.value;
  const track = useRef<HTMLDivElement>(null), over = useRef<HTMLDivElement>(null);
  const width = useWidth(track);
  const span = scoped();
  const {t, playing} = clockSig.value;
  const d = span ? span.t1 - span.t0 : 0;
  const runs = span ? runsFor(span) : [];
  // Playing, the playhead stays in sight: the window turns over past it.
  if (span && playing) {
    const view = following(S.scopeView, d, t - span.t0);
    if (view !== S.scopeView) S.scopeView = view;
  }
  const [a, b] = within(S.scopeView, d), zoom = Boolean(S.scopeView);
  const drawn = useMemo(() => bars(runs, a, b, width), [runs, a, b, width]);
  const whole = useMemo(() => zoom ? bars(runs, 0, d, width) : [], [runs, d, width, zoom]);
  const scale = useMemo(() => ruler(a, b, width), [a, b, width]);
  const [hover, setHover] = useState<{x: number, text: string} | null>(null);
  const dragging = useRef<'scrub' | 'pan' | null>(null);
  const pct = (px: number) => `${(px / width * 100).toFixed(3)}%`;
  // What only a new window, width or clock changes is made once for it,
  // so playback redraws the playhead alone.
  const strip = useMemo(() => {
    if (!span) return null;
    const placed: [number, number][] = [[-a / (b - a) * width, (d - a) / (b - a) * width]];
    return <>
      <svg class="strip" viewBox={`0 0 ${width} ${STRIP}`} preserveAspectRatio="none" aria-hidden="true">
        {drawn.map((r) => {
          const w = Math.max(1, r.x1 - r.x0 - (r.x1 - r.x0 > 3 ? 1 : 0));
          return <g key={r.x0} style={{'--mc':moveCss(r.move)} as any}>
            <rect class="run" x={r.x0} width={w} y={0} height={STRIP} />
            <rect class="edge" x={r.x0} width={w} y={STRIP - 3} height={3} />
          </g>;
        })}
        {S.showLoads && <Loads timeline={S.timeline} spans={[span]} x={placed} width={width} units={width} />}
      </svg>
      <div class="labels">{drawn.map((r) => {
        const text = label(r.move);
        return r.x1 - r.x0 >= text.length * 6.5 + 10
          ? <span key={r.x0} style={{left:pct(r.x0), width:pct(r.x1 - r.x0), color:moveCss(r.move)}}>{text}</span> : null;
      })}</div>
      <div class="ticks">{scale.ticks.map((tk) => <span key={tk.t} style={{left:pct(tk.x), transform:slide(tk.x, width)}}>{tk.text}</span>)}</div>
    </>;
  }, [span, drawn, scale, width, S.showLoads]);
  const overview = useMemo(() => <svg viewBox={`0 0 ${width} 10`} preserveAspectRatio="none" aria-hidden="true">
    {whole.map((r) => <rect key={r.x0} x={r.x0} width={r.x1 - r.x0} y={0} height={10} style={{fill:moveCss(r.move)}} />)}
  </svg>, [whole, width]);
  if (!span) return <div class="track op wait" ref={track} />;

  const x = (time: number) => (time - span.t0 - a) / (b - a) * width;
  const timeAt = (e: PointerEvent | WheelEvent, el: HTMLElement | null, lo = a, hi = b) => {
    const r = el!.getBoundingClientRect();
    return lo + Math.max(0, Math.min(1, (e.clientX - r.left) / r.width)) * (hi - lo);
  };
  const scrub = (e: PointerEvent) => scrubTo(span.t0 + timeAt(e, track.current));
  const pan = (e: PointerEvent) => { S.scopeView = panned(S.scopeView, d, timeAt(e, over.current, 0, d)); redraw(); };
  const show = (e: PointerEvent) => {
    const r = track.current!.getBoundingClientRect(), at = timeAt(e, track.current), k = runAt(runs, at), fine = Math.max(.001, scale.step / 10);
    const run = runs[k];
    setHover({x:e.clientX - r.left, text:run ? `${label(run.move)} · ${stamp(run.t0, fine, d >= 60)} – ${stamp(run.t1, fine, d >= 60)}` : stamp(at, fine, d >= 60)});
  };
  const wheel = (e: WheelEvent) => {
    e.preventDefault();
    const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? width : 1;
    const dx = (e.shiftKey ? e.deltaY : e.deltaX) * unit, dy = e.shiftKey ? 0 : e.deltaY * unit;
    if (Math.abs(dx) > Math.abs(dy)) {
      if (!S.scopeView) return;
      const shift = dx / width * (b - a);
      S.scopeView = within([a + shift, b + shift], d);
      redraw();
    } else zoomScope(Math.exp(dy * .002), timeAt(e, track.current));
  };
  // The keys step through the window in view: finer as it is zoomed in.
  const keys = (e: KeyboardEvent) => {
    if (e.key === ' ') { e.preventDefault(); togglePlay(); return; }
    const step = (b - a) / 200, page = (b - a) / 10;
    const to = ({ArrowRight:t + step, ArrowUp:t + step, ArrowLeft:t - step, ArrowDown:t - step, PageUp:t + page, PageDown:t - page, Home:span.t0, End:span.t1} as Record<string, number>)[e.key];
    if (to === undefined) return;
    e.preventDefault();
    scrubTo(to);
    S.scopeView = following(S.scopeView, d, S.t - span.t0);
  };
  // Dangers in view; ones closer than a few pixels draw as one.
  const marks: {x: number, key: string, text: string, count: number, hot: boolean}[] = [];
  for (const stop of collisionStops()) {
    if (stop.op !== span.op || stop.t == null || stop.t < span.t0 + a || stop.t > span.t0 + b) continue;
    const mx = x(stop.t), last = marks.at(-1);
    if (last && mx - last.x < 6) { last.count++; if (stop.key === S.hotError) last.hot = true; continue; }
    marks.push({x:mx, key:stop.key, text:stop.text, count:1, hot:stop.key === S.hotError});
  }
  const head = x(t);
  return <div class={cx('track op', zoom && 'zoomed')} ref={track} role="slider" tabIndex={0} aria-label="Position in the toolpath"
    aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round((t - span.t0) / Math.max(1e-9, d) * 100)} onKeyDown={keys} onWheel={wheel}
    onPointerDown={(e) => {
      if ((e.target as HTMLElement).closest('.marks button')) return;
      dragging.current = (e.target as HTMLElement).closest('.overview') ? 'pan' : 'scrub';
      track.current!.setPointerCapture(e.pointerId);
      if (dragging.current === 'pan') pan(e); else scrub(e);
    }}
    onPointerMove={(e) => {
      if (dragging.current === 'pan') pan(e);
      else if (dragging.current) scrub(e);
      if (dragging.current !== 'pan' && !(e.target as HTMLElement).closest('.overview')) show(e); else setHover(null);
    }}
    onPointerUp={() => { dragging.current = null; }} onPointerCancel={() => { dragging.current = null; }} onPointerLeave={() => setHover(null)}>
    {strip}
    {zoom && <div class="overview" ref={over}>
      {overview}
      <i class="window" style={{left:pct(a / d * width), width:pct((b - a) / d * width)}} />
      <i class="at" style={{left:pct((t - span.t0) / d * width)}} />
    </div>}
    <div class="marks">{marks.map((m) => {
      const text = m.count > 1 ? `${m.text} (+${m.count - 1} more here)` : m.text;
      return <button key={m.key} class={m.hot ? 'hot' : ''} style={{left:pct(m.x)}} title={text} aria-label={text}
        onPointerDown={(e) => e.stopPropagation()} onClick={() => showMark(m.key)} />;
    })}</div>
    {head >= -1 && head <= width + 1 && <div class="head" style={{left:pct(head)}} />}
    {hover && <div class="tip num" style={{left:`${hover.x}px`, transform:slide(hover.x, width)}}>{hover.text}</div>}
  </div>;
}

// Text slides from left- to right-aligned across the track, so none clips.
const slide = (px: number, width: number) => `translateX(${(-Math.max(0, Math.min(1, px / width)) * 100).toFixed(1)}%)`;
