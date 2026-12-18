import { useLayoutEffect, useRef, useState } from 'preact/hooks';
import { atTime } from '../../sim.js';
import { clockTiming, timingTitle } from '../../contracts/feedback.js';
import { api } from '../api.ts';
import { S, clockSig, toast, version, viewport } from '../app/state.ts';
import { closeInspection, inspectAtTool, inspectionHere, sectionSource, setSection } from '../app/stockInspection.ts';
import { axes, gridMm, gridPitch, moveWindow, raster, stockSectionError, surfaceReading, type Inspection, type Plane, type Raster, type Section, type SurfaceQuery } from '../lib/stockSection.ts';
import { clock } from '../lib/format.ts';
import { Icon, IconButton, NumberBox, Seg, Select } from './kit.tsx';
import '../styles/stockInspection.css';

const planes: Plane[] = ['XY', 'XZ', 'YZ'];
const coord = (n: number) => String(+n.toFixed(4));
const amount = (n: number) => n > 0 && n < .001 ? '<0.001' :
  '≈' + n.toLocaleString('en-US', {maximumSignificantDigits:3});

function useSample<Q extends {clock: number}, T>(q: Q | null,
  load: (q: Q, signal: AbortSignal) => Promise<T>,
  errorText: (message: string, q: Q) => string) {
  const [reply, set] = useState<{key: string, data?: T, error?: string}>();
  const key = JSON.stringify(q);
  useLayoutEffect(() => {
    if (!q) return;
    const controller = new AbortController();
    // Coalesce wheel and scrub events before asking for a new fine sweep.
    const timer = setTimeout(async () => {
      try {
        const data = await load(q, controller.signal);
        if (!controller.signal.aborted) set({key, data});
      } catch (error) {
        if (!controller.signal.aborted) set({
          key, error:errorText(error instanceof Error ? error.message : 'Stock sample unavailable.', q),
        });
      }
    }, 100);
    return () => { clearTimeout(timer); controller.abort(); };
  }, [key]);
  // Never show the previous position while a sample is in flight.
  return reply?.key === key ? reply : undefined;
}

const loadSection = async (q: Section, signal: AbortSignal) => raster(q,
  await api.stockSection(q.job, q.rev, q.setup, q.plane, q.center, q.span, q.clock, q.op, signal));

const loadSurface = async (q: SurfaceQuery, signal: AbortSignal) => surfaceReading(q, await api.stockSurface(q, signal));

function SurfaceSample({w, at}: {w: Inspection, at: number | null}) {
  const {job, rev, setup, surface, reach} = w;
  const result = useSample(at !== null && surface ? {job, rev, setup, ...surface, reach, clock:at} : null,
    loadSurface, (message, q) => stockSectionError(message, {span:q.reach, clock:q.clock}, true));
  const reading = result?.data;
  return <div class="surface-sample">
    <output role="status" aria-label="Local stock remaining">
      <strong>{reading?.text ?? result?.error ?? (!surface ? 'Click a floor, wall or end on the model' :
        at === null ? 'Pause to sample stock' : 'Sampling stock…')}</strong>
      {reading?.nearGrid && <small>Thickness unresolved at this sampling scale.</small>}
      {reading?.grid && reading.step && <small title={`Samples along the local surface normal at ${gridMm(reading.step)} intervals.`}>
        Local grid {gridMm(reading.grid)}<br />
        {reading.mesh === null ? 'Mesh scale unavailable' : `Mesh deflection ${gridMm(reading.mesh)}`}
      </small>}
      {reading?.grid && <small>Planned playback. Thin stock and nearby peaks can be missed.</small>}
    </output>
    {surface && <div class="surface-coordinate num" aria-label="Picked point in setup coordinates">
      {surface.point.map((value, i) => <span key={i}>{'XYZ'[i]} {coord(value)}</span>)}
    </div>}
    <label class="section-bar surface-reach" title="A shorter reach samples a finer local grid.">Sample reach
      <NumberBox label="Surface sample reach in mm" unit="mm" value={coord(reach)} onCommit={text => {
        const value = Number(text);
        if (!(value >= 0.1 && value <= 100)) { toast('Enter a sample reach from 0.1 to 100 mm.'); return; }
        setSection({reach:value});
      }} />
    </label>
  </div>;
}

type Point = [number, number];
type Ruler = {from: Point, to: Point};

function SectionImage({image, w}: {image: Raster, w: Inspection}) {
  const ref = useRef<HTMLCanvasElement>(null);
  const drag = useRef<{pointer: number, start: Point} | null>(null);
  const [ruler, measure] = useState<Ruler | null>(null);
  const [u,v] = axes[w.plane];
  useLayoutEffect(() => {
    const ctx = ref.current!.getContext('2d')!;
    const pixels = ctx.createImageData(image.size, image.size);
    pixels.data.set(image.data);
    ctx.putImageData(pixels, 0, 0);
  }, [image]);
  const point = (e: MouseEvent): Point => {
    const box = ref.current!.getBoundingClientRect();
    const clip = (f: number) => Math.min(1, Math.max(0, f));
    return [clip((e.clientX-box.left)/box.width), clip((e.clientY-box.top)/box.height)];
  };
  const slide = (e: PointerEvent, end = false) => {
    if (e.pointerId !== drag.current?.pointer) return;
    const from = drag.current.start, to = point(e);
    const moved = Math.hypot(to[0]-from[0], to[1]-from[1]) * ref.current!.clientWidth >= 3;
    if (end) drag.current = null;
    measure(moved ? {from, to} : null);
    if (end && !moved) setSection(moveWindow(w, ...to));
  };
  const du = ruler ? (ruler.to[0]-ruler.from[0]) * w.span : 0;
  const dv = ruler ? (ruler.from[1]-ruler.to[1]) * w.span : 0;
  const distance = Math.hypot(du,dv);
  const samplingPitch = Math.max(gridPitch(image.pitch) ?? 0, w.span / image.size);
  // This is a screen ruler. It measures two cursor positions and never
  // interprets a boundary pixel as an exact machined surface.
  const length = (n: number) => String(+Math.abs(n).toFixed(w.span < 1 ? 4 : 3));
  return <>
    <canvas ref={ref} width={image.size} height={image.size} aria-label={w.plane + ' stock section'}
      title="Click to center. Scroll to zoom. Drag a ruler between points in this section."
      onPointerDown={e => {
        if (e.button !== 0 || !e.isPrimary) return;
        drag.current = {pointer:e.pointerId, start:point(e)};
        e.currentTarget.setPointerCapture(e.pointerId);
        measure(null);
      }}
      onPointerMove={e => slide(e)} onPointerUp={e => slide(e, true)}
      onLostPointerCapture={e => {
        if (drag.current?.pointer === e.pointerId) { drag.current = null; measure(null); }
      }}
      onWheel={e => {
        e.preventDefault();
        if (!drag.current && e.deltaY) setSection(moveWindow(w, ...point(e), e.deltaY > 0 ? 2 : 0.5));
      }} />
    <svg viewBox="0 0 256 256" aria-hidden="true">
      {image.emptyLabel && !ruler && <text x="128" y="103" text-anchor="middle">{image.emptyLabel}</text>}
      <path class="hair" d="M115 128h10m6 0h10M128 115v10m0 6v10" />
      <path d="M14 218v24h24m-5-4 5 4-5 4M10 223l4-5 4 5M178 237v5h64v-5" />
      <text x="10" y="212">{'XYZ'[v]}</text><text x="42" y="246">{'XYZ'[u]}</text>
      <text x="210" y="232" text-anchor="middle">{coord(w.span / 4)} mm</text>
      {ruler && <g class="section-rule">
        <line x1={256*ruler.from[0]} y1={256*ruler.from[1]} x2={256*ruler.to[0]} y2={256*ruler.to[1]} />
        {[ruler.from, ruler.to].map(([x,y]) => <circle cx={256*x} cy={256*y} r={2.5} />)}
      </g>}
    </svg>
    {ruler && <output class="num" aria-label="Section ruler" style={ruler.from[1] + ruler.to[1] < .4 ? {bottom:'24%'} : {top:'4%'}}>
      {length(distance)} mm · Δ{'XYZ'[u]} {length(du)} · Δ{'XYZ'[v]} {length(dv)}
      {distance <= samplingPitch && <small>Cursor span near grid scale</small>}
    </output>}
  </>;
}

function Inspector({w}: {w: Inspection}) {
  const [right, dock] = useState(false);
  const [highlight, select] = useState('');
  const {playing,t} = clockSig.value;
  const source = sectionSource();
  const at = source && atTime(source.timeline, source.time);
  const choices = (source?.timeline.ops ?? []).map((op: {id: string; name: string}, i: number) =>
    ({value:op.id, label:(i + 1) + ' · ' + op.name}));
  const sampleClock = !playing && at ? at.index + at.fraction : null;
  const {job, rev, setup, center, span, plane} = w;
  const result = useSample(w.mode === 'section' && sampleClock !== null ?
    {job, rev, setup, center, span, plane, clock:sampleClock, op:highlight || undefined} : null,
    loadSection, stockSectionError);
  const image = result?.data;
  const pitch = gridPitch(image?.pitch);
  const pixel = image ? w.span / image.size : null;
  const which = S.job?.setups.findIndex(s => s.id === w.setup) ?? -1;
  const change = (i: number, text: string) => {
    const n = Number(text);
    if (!text.trim() || !Number.isFinite(n) || Math.abs(n) > 1e7) { toast('Enter a coordinate in millimetres.'); return; }
    const center = [...w.center];
    center[i] = n;
    setSection({center});
  };
  const resize = (text: string) => {
    const span = Number(text);
    if (!(span >= 0.1 && span <= 100)) { toast('Enter a section width from 0.1 to 100 mm.'); return; }
    setSection({span});
  };
  return <section class={'stock-section' + (right ? ' dock-right' : '')} aria-label="Stock inspection">
    <header>
      <b>Inspect stock</b>
      <span class="num" title={[timingTitle(clockTiming(S.timeline)) ?? 'Planned playback', `Revision ${w.rev}`].join(' · ')}>S{which + 1} · {clock(t)}</span>
      <IconButton icon="panel" class="section-dock" label={'Move stock inspector to the ' + (right ? 'left' : 'right')} small onClick={() => dock(!right)} />
      <IconButton icon="close" label="Close stock inspection (Esc)" small onClick={closeInspection} />
    </header>
    <div class="section-bar">
      <Seg label="Stock inspection mode" value={w.mode} choices={[
        {value:'section', label:'Section'}, {value:'surface', label:'Surface'},
      ]} onPick={mode => setSection({mode})} />
    </div>
    {w.mode === 'surface' ? <SurfaceSample w={w} at={sampleClock} /> : <>
    <div class="section-bar">
      <Seg label="Section plane" value={w.plane} choices={planes.map(value => ({value, label:value}))}
        onPick={plane => setSection({plane})} />
      <button class="at-tool" onClick={inspectAtTool} title="Recenter on the tool tip at the playhead"><Icon name="target" />At tool</button>
    </div>
    <div class="section-image">
      {image ? <SectionImage w={w} image={image} /> :
        <span role="status">{playing ? 'Pause to inspect stock' : result?.error || 'Sampling stock…'}</span>}
    </div>
    <div class="section-legend">
      <span><i />Stock</span><span title="Stock sampled outside the model"><i />Excess</span><span><i />Model edge</span>
      {image?.uncertain && <span title="The model boundary is unresolved at these samples."><i />Unknown</span>}
    </div>
    {choices.length > 0 && <div class="section-bar section-removal"
      title="Highlight the material this toolpath removed in the section up to the playhead. Total includes the entire toolpath.">
      <span><i class={highlight ? 'on' : ''} />Removed by</span>
      <Select label="Highlight stock removed by" value={highlight}
        choices={[{value:'', label:'Off'}, ...choices]} onPick={select} />
    </div>}
    {highlight && <div class="section-totals num" role="status">
      <span title="Area removed within this window up to the playhead, estimated from the highlighted pixels.">
        {!image ? 'Section –' : image.sliceMm2 ? 'Here ' + amount(image.sliceMm2) + ' mm²' : 'None in view'}
      </span>
      <span title="Volume removed by this entire toolpath, including moves after the playhead. Estimated on the job grid. Thin cuts can be missed.">
        Total {image?.wholeCutMm3 == null ? '–' : amount(image.wholeCutMm3) + ' mm³'}
      </span>
    </div>}
    <div class="section-center" role="group" aria-label="Section center in setup millimetres">
      {['X','Y','Z'].map((label, i) => <label key={label}>{label}
        <NumberBox label={'Section ' + label + ' in mm'} value={coord(w.center[i])} onCommit={text => change(i,text)} />
      </label>)}
    </div>
    <div class="section-bar section-scale">
      <span class="num" title="Coarsest local replay grid spacing. Thin material can be missed or exaggerated.">
        {pitch ? `Local grid ${gridMm(pitch)}` : '–'}
        {pitch && pixel !== null && pixel > pitch && <small>{`Pixels ${gridMm(pixel)}`}</small>}
      </span>
      <IconButton small label="Zoom out of stock section" icon="zoomOut" disabled={w.span >= 100}
        onClick={() => setSection(moveWindow(w, .5, .5, 2))} />
      <NumberBox label="Section width in mm" unit="mm" value={coord(w.span)} onCommit={resize} />
      <IconButton small label="Zoom into stock section" icon="zoomIn" disabled={w.span <= .1}
        onClick={() => setSection(moveWindow(w, .5, .5, .5))} />
    </div>
    </>}
  </section>;
}

export function InspectionControl({display, showThickness, toggleDisplay}: {display: boolean, showThickness: boolean, toggleDisplay: () => void}) {
  version.value;
  const source = sectionSource();
  const w = inspectionHere();
  useLayoutEffect(() => { if (S.inspection && !w) closeInspection(); }, [w]);
  const enabled = source?.timeline.stockInspection;
  return <>
    <div class="section-switches">
      <button class="vchip" aria-expanded={display} onClick={() => { if (w) closeInspection(); toggleDisplay(); }}><Icon name="eye" />Display</button>
      {S.timeline.total > 0 && <button class={showThickness && enabled ? 'vchip section-inspect' : 'vchip'} disabled={!enabled} aria-expanded={!!w}
        title={!source ? 'Available with a completed setup playback' : enabled
          ? 'Pause and inspect the local stock with a section or a surface sample.'
          : 'Requires round or axis-aligned box stock, aligned setup changes and playback of each preceding setup.'}
        onClick={() => { if (display) toggleDisplay(); if (w) closeInspection(); else inspectAtTool(); }}>
        <Icon name="search" />Inspect stock
      </button>}
    </div>
    {w && <Inspector w={w} />}
  </>;
}

// Project the bounded section back onto the workpiece on each camera render.
export function SectionMarker() {
  version.value;
  const w = inspectionHere();
  const outline = useRef<SVGPathElement>(null);
  useLayoutEffect(() => {
    if (!w) return;
    const draw = () => {
      if (!outline.current) return;
      if (w.mode === 'surface') {
        const picked = w.surface && viewport.project(w.surface.point);
        outline.current.setAttribute('d', !picked || picked.behind ? '' :
          `M${picked.x-7} ${picked.y}h14m-7 -7v14`);
        return;
      }
      const corners = [[0,1], [1,1], [1,0], [0,0]].map(([x,y]) => viewport.project(moveWindow(w,x,y).center));
      const {x,y,behind} = viewport.project(w.center);
      outline.current.setAttribute('d', behind || corners.some(p => p.behind) ? '' :
        'M' + corners.map(p => p.x + ' ' + p.y).join('L') + 'Z M' + (x-6) + ' ' + y + 'h12m-6 -6v12');
    };
    draw();
    viewport.addEventListener('render',draw);
    return () => viewport.removeEventListener('render',draw);
  }, [w]);
  return w && <svg class="section-marker" aria-hidden="true"><path ref={outline} /></svg>;
}
