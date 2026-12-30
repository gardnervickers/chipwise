// What sits over the 3D view: the view cube and camera controls, the
// display switches, the one-setup chip, the picking chip, the tag at the
// cursor, the height-plane labels and the toast.
import { LoadMeters } from './Loads.tsx';
import { AngleDial } from './AngleDial.tsx';
import { InspectionControl, SectionMarker } from './StockInspection.tsx';
import { useLayoutEffect, useRef, useState } from 'preact/hooks';
import { STOCK_SCALE, scalePosition } from '../../view/volume.js';
import { moveCss } from '../../view/moves.js';
import { S, editingOp, lensSig, redraw, tagsSig, toastSig, viewport, version } from '../app/state.ts';
import { overlayGridPitch } from '../app/stockInspection.ts';
import { setFocus, toggleMenu } from '../app/select.ts';
import { dragBottom, pickChip, pickDone, placeTags, syncSnaps } from '../app/picking.ts';
import { consequenceWords, dismissConsequences, liveStatus } from '../app/feedback.ts';
import { store } from '../lib/format.ts';
import { gridMm, stockReadout } from '../lib/stockSection.ts';
import '../styles/feedback.css';
import { Icon, IconButton, cx } from './kit.tsx';

function Cube() {
  version.value;
  // Made once: the viewport turns these faces as the camera moves.
  return <div id="cube" aria-label="View cube">
    {['top', 'front', 'right', 'back', 'left', 'bottom'].map((v) => <button key={v} data-v={v}>{v.toUpperCase()}</button>)}
  </div>;
}

function Nav() {
  version.value;
  const [, set] = useState(0);
  const v = viewport;
  const view = v?.view ?? 'part', lock = v?.lock ?? 'work';
  const act = (fn: () => void) => () => { fn(); set((n) => n + 1); };
  return <div class="navstack">
    <Cube />
    <div class="vtool" role="toolbar" aria-label="View">
      <IconButton icon="home" label="Home view" onClick={() => v.home()} />
      <IconButton icon="fit" label={v?.pathSelection && lock === 'work' ? 'Fit selected cuts (F)' : 'Fit to view (F)'} onClick={() => v.fit()} />
      <hr />
      <IconButton icon="cube" label={view === 'machine' ? 'Show the part' : 'Show the machine'} pressed={view === 'machine'}
        onClick={act(() => { v.undive(); v.setView(view === 'machine' ? 'part' : 'machine'); })} />
      <IconButton icon="lock" label={lock === 'tool' ? 'Camera follows the tool' : 'Camera stays on the workpiece'} pressed={lock === 'tool'}
        onClick={act(() => v.setLock(lock === 'tool' ? 'work' : 'tool'))} />
    </div>
  </div>;
}

// The stock-left colours: how thick the stock stands over the part, in mm.
function Scale({pitch}: {pitch: number}) {
  const stops = STOCK_SCALE.map(({mm, color}: any) => `${color} ${(scalePosition(mm) * 100).toFixed(1)}%`).join(',');
  return <div class="scale stock-depth-scale" role="group" aria-label="Stock thickness legend">
    <small title="Red also covers stock where the sampled directions found no model.">Estimated stock thickness (mm)</small>
    <div class="ramp" aria-hidden="true" style={{background:`linear-gradient(90deg,${stops})`}} />
    <div class="ticks num">{STOCK_SCALE.map(({mm, unlabelled}: any, k: number) => unlabelled ? null :
      <span key={k} style={{left:`${(scalePosition(mm) * 100).toFixed(1)}%`}}>{k === STOCK_SCALE.length - 1 ? `${mm}+` : mm}</span>)}</div>
    <small title="Coarsest spacing of the 3D playback grid. Thin features can be missed or exaggerated.">3D grid {gridMm(pitch)} · Thin stock uncertain</small>
  </div>;
}

// What the view shows: stock, toolpaths, workholding, the depth lens.
function Layers() {
  version.value;
  const open = S.menu === 'display';
  const [, set] = useState(0);
  if (!S.manifest || !viewport) return null;
  const toggle = (id: string) => {
    const on = viewport.layers[id] === false;
    viewport.setLayer(id, on);
    if (!on && id === 'lens') lensSig.value = null;
    if (id === 'guides') syncSnaps();
    set((n) => n + 1);
  };
  const heat = () => {
    viewport.setHeat(!viewport.heat);
    store('chipwise.workbench.heat', viewport.heat ? '1' : '0');
    set((n) => n + 1);
  };
  const stock = !viewport.modelOnly && viewport.layers.stock !== false;
  const pitch = stock && viewport.heat && !viewport.transition ? overlayGridPitch() : null;
  const layer = (id: string, label: string, title?: string, style?: string) =>
    <button key={id} class={cx('row', style)} title={title} aria-pressed={viewport.layers[id] !== false} onClick={() => toggle(id)}><i />{label}</button>;
  return <div class="layers">
    <InspectionControl display={open} showThickness={pitch !== null} toggleDisplay={() => toggleMenu('display')} />
    {!open && pitch !== null && <Scale pitch={pitch} />}
    {open && <div class="pop" role="group" aria-label="Show or hide">
      {S.manifest.layers.map((l: any) => l.id === 'part' ? layer('edges', 'Model edges') : <>
        {layer(l.id, l.label, undefined, l.accent)}
        {l.id === 'stock' && stock && <>
          <button class="row sub" aria-pressed={viewport.heat} onClick={heat} title="Colour the stock by estimated thickness on the planned playback grid"><i />By thickness</button>
          {pitch !== null && <Scale pitch={pitch} />}
        </>}
        {l.id === 'paths' && <>
          {viewport.layers.paths !== false && layer('travel', 'Travel moves', 'Show links, rapids and retracts in the path. The live cutter trail always follows the motion.', 'sub')}
          {layer('toolAssembly', 'Tool and holder')}
        </>}
      </>)}
      {layer('guides', 'Keep setup guides', 'Keep the work origin and original stock outline in view after setup.')}
    </div>}
    {!open && !S.inspection && !editingOp() && !viewport.modelOnly && viewport.layers.paths && S.timeline.total > 0 &&
      <div class="motion-key" aria-label="Toolpath legend">
        <span><i style={{color:moveCss('cut')}} />Cutting</span>
        {viewport.layers.travel && <span><i class="travel" style={{color:moveCss('rapid')}} />Rapid</span>}
      </div>}
  </div>;
}

// The open toolpath's result while the view shows another (its previous
// path, none, or another toolpath's), and what the edit being looked at
// changed downstream. At the top edge of the view, clear of the view cube
// and the chips beside it, below the picking chip when both show. State and
// whose path is shown come first; every phrase wraps whole, never clipped.
function EditStatus() {
  version.value;
  const live = liveStatus(), cq = consequenceWords();
  if (!live && !cq) return null;
  return <div class={cx('es-wrap', pickChip() && 'low')}>
    <div class={cx('editstatus', live?.tone)} role="status">
      {live && <div class="es-row es-live"><b>{live.name}</b><span class="es-state">{live.state}</span>{live.shown && <small>Path shown: {live.shown}</small>}</div>}
      {cq && <div class="es-row es-cq">{cq.words.map((w, k) => <span key={k}>{w}</span>)}
        {cq.kind === 'reorder' && <button onClick={dismissConsequences} aria-label="Put away" title="Put away"><svg viewBox="0 0 12 12"><path d="M3 3l6 6M9 3 3 9" /></svg></button>}
      </div>}
    </div>
  </div>;
}

function PickChip() {
  version.value;
  const chip = pickChip();
  if (!chip) return null;
  return <div class={cx('pickchip', chip.role && `geometry-${chip.role}`)} role="status">
    <b>{chip.what}</b><small>{chip.state}</small>
    {chip.done !== false && <button type="button" class="btn small primary" onClick={pickDone}>Done</button>}
  </div>;
}

// The tag at the cursor. Its stock line is one sample of the simulated stock
// at that point and playhead time: none found, or how thick it stands.
function Lens() {
  version.value;
  const lens = lensSig.value;
  const box = useRef<HTMLDivElement>(null);
  const showing = lens !== null;
  useLayoutEffect(() => {
    const el = box.current;
    const view = el?.offsetParent;
    if (!el || !view) return;
    const beside = (at: number, gap: number, size: number, limit: number) => {
      const far = limit - size - 8;
      const start = at + gap <= far ? at + gap : at - gap - size;
      return Math.max(8, Math.min(start, far));
    };
    const place = () => {
      const at = lensSig.peek();
      if (!at) return;
      el.style.left = `${beside(at.x, 16, el.offsetWidth, view.clientWidth)}px`;
      el.style.top = `${beside(at.y, 14, el.offsetHeight, view.clientHeight)}px`;
    };
    const observer = new ResizeObserver(place);
    observer.observe(view);
    observer.observe(el);
    // A new pointer position need not change either element's dimensions.
    const unsubscribe = lensSig.subscribe(place);
    return () => { observer.disconnect(); unsubscribe(); };
  }, [showing]);
  if (!lens) return null;
  const pitch = lens.left == null ? null : overlayGridPitch();
  const stock = lens.left == null ? null : stockReadout(lens.left, pitch);
  return <div class="lens" ref={box}>
    {lens.kind === 'tag' ? <>
      {lens.title && <div class={cx('what', lens.on && 'on')}><b>{lens.title}</b>{lens.word && <span class="rung">{lens.word}{lens.step ? ` ${lens.step}` : ''}</span>}</div>}
      {lens.no && <span class="no">{lens.no}</span>}
      {stock && <div class="left">{stock.text}{stock.nearGrid && pitch !== null && <span class="sub"> · Near {gridMm(pitch)} grid scale</span>}</div>}
    </> : lens.kind === 'why' ? <span class="no">{lens.title}</span> : <>
      <div class="what"><b>{lens.title}</b></div>
      {lens.sub && <div class="sub">{lens.sub}</div>}
    </>}
  </div>;
}

// Plane labels sit in a column beside the planes, stacked so none covers
// another, each with a leader to its plane.
function PlaneTags() {
  version.value;
  const tags = tagsSig.value;
  const box = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const labels = [...box.current?.querySelectorAll<HTMLElement>('.ptag') ?? []];
    if (!labels.length) return;
    const width = Math.max(...labels.map(label => label.offsetWidth));
    const height = Math.max(...labels.map(label => label.offsetHeight));
    if (S.tagWidth === width && S.tagHeight === height) return;
    S.tagWidth = width;
    S.tagHeight = height;
    placeTags();
  });
  if (!tags) return null;
  return <div class="planetags" ref={box} aria-hidden="true">
    <svg width={tags.w} height={tags.h}>{tags.rows.map((t: any, i: number) =>
      <line key={i} x1={t.ax.toFixed(1)} y1={t.ay.toFixed(1)} x2={tags.x.toFixed(1)} y2={t.y.toFixed(1)} stroke={t.color} stroke-width="1.5" />)}</svg>
    {tags.rows.map((t: any, i: number) => <div key={t.key ?? i} onPointerDown={t.draggable ? dragBottom : undefined}
      class={cx('ptag', t.draggable && 'movable', t.strong && 'on', t.ghost && 'ghost')}
      style={{left:`${tags.x.toFixed(1)}px`, top:`${t.y.toFixed(1)}px`, '--hc':t.color} as any}><b>{t.label}</b><span>{t.text}</span></div>)}
  </div>;
}

export function Toast() {
  const t = toastSig.value;
  if (!t) return null;
  return <div class={cx('toast', t.bad && 'bad')} role="status" key={t.id}>{t.text}</div>;
}

export function ViewOverlays() {
  version.value;
  const setup = S.job?.setups.find((s) => s.id === S.focus);
  const op = !setup && S.leftOpen !== false && !S.showLoads && !S.panel && !S.sel && !editingOp() &&
    !viewport?.modelOnly && S.doc?.ops.get(S.selected ?? S.current);
  return <>
    <Nav />
    <Layers />
    <SectionMarker />
    {op && <div class="operation-readout">
      <span class="label">Operation {op.n}</span>
      <strong>{op.name}</strong>
      {op.toolDescription && <span class="num">{op.toolNumber == null ? '' : `T${op.toolNumber} · `}{op.toolDescription}</span>}
    </div>}
    {setup && <div class="scope">Setup {S.job!.setups.indexOf(setup) + 1} only
      <button onClick={() => setFocus(null)} aria-label="Play the whole job" title="Play the whole job (Esc)"><svg viewBox="0 0 12 12"><path d="M3 3l6 6M9 3 3 9" /></svg></button></div>}
    {S.leftOpen === false && <button class="vchip" style={{position:'absolute', left:'12px', top:setup ? '50px' : '12px', zIndex:2}} onClick={() => { S.leftOpen = true; redraw(); }}><Icon name="panel" />Job</button>}
    {S.showLoads && <LoadMeters top={12 + (setup ? 38 : 0) + (S.leftOpen === false ? 38 : 0)} />}
    <PickChip />
    <EditStatus />
    <PlaneTags />
    <AngleDial />
    <Lens />
  </>;
}
