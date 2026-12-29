import { useLayoutEffect, useRef, useState } from 'preact/hooks';
import { featureSketches } from './FeatureSketches.tsx';
import { linkSketches } from './LinkSketches.tsx';
import { passSketches } from './PassSketches.tsx';

interface Help {
  title: string;
  text: string;
  figure?: string;
  labels?: Record<string, string>;
}

// Side views at a common width and height. The blue dimension sits at
// the material surface that the width controls, including at a single peak.
function TabSections({labels}: {labels: Record<string, string>}) {
  const profiles = [
    ['rectangle', 'M-32 0V-22H32V0'],
    ['triangle', 'M-32 0L0 -22L32 0'],
    ['trapezoid', 'M-58 0L-32 -22H32L58 0'],
  ];
  return <svg viewBox="0 0 286 162" aria-hidden="true">
    {profiles.map(([shape, d], i) => <g key={shape} transform={`translate(196 ${[41, 85, 149][i]})`}>
      <text x="-184" y="-7" fill="var(--text)">{labels[shape]}</text>
      <path d="M-76 0H76" stroke="var(--text-3)" />
      <path d={d} fill="var(--amber-bg)" stroke="var(--amber-ink)" stroke-width="1.6" stroke-linejoin="round" />
      <path transform={`translate(0 ${shape === 'triangle' ? 8 : -30})`}
        d="M-32 -5V5M32 -5V5M-32 0H32M-27 -3L-32 0L-27 3M27 -3L32 0L27 3" fill="none" stroke="var(--accent)" />
    </g>)}
  </svg>;
}

// The direction constraint on a one-way row applies at finishing depth.
function RampDirection() {
  return <svg viewBox="0 0 286 112" aria-hidden="true">
    <path d="M14 46H272V77H14Z" fill="var(--amber-bg)" />
    <path d="M14 46H272" stroke="var(--amber-ink)" stroke-dasharray="4 4" />
    <path d="M14 77H272" stroke="var(--text-3)" />
    <path d="M198 14L26 77H258M109 41L98 51L113 52M247 71L258 77L247 83" fill="none"
      stroke="var(--accent)" stroke-width="2.5" stroke-linejoin="round" stroke-linecap="round" />
    <g fill="var(--text)"><text x="18" y="27">Ramp</text><text x="161" y="100">Finishing stroke</text></g>
  </svg>;
}

function RoughingArea() {
  return <svg viewBox="0 0 286 128" aria-hidden="true">
    {['Setup model', 'One pocket'].map((name, i) =>
      <g key={name} transform={`translate(${10 + i * 142} 10)`}>
        <rect width="124" height="86" fill={i ? 'none' : 'var(--amber-bg)'} stroke="var(--text-3)" stroke-dasharray="4 3" />
        <path d="M10 9H114V77H10Z M20 20H64V66H20Z M74 20H104V52H74Z" fill="var(--bg-2)" fill-rule="evenodd" stroke="var(--text-2)" />
        <rect x="20" y="20" width="44" height="46" fill="var(--amber-bg)" stroke="var(--amber-ink)" />
        {!i && <rect x="74" y="20" width="30" height="32" fill="var(--amber-bg)" stroke="var(--amber-ink)" />}
        <text x="62" y="105" text-anchor="middle" fill="var(--text)">{name}</text>
      </g>)}
  </svg>;
}

const drawings = {roughingArea:RoughingArea, ...passSketches, ...linkSketches, ...featureSketches, rampDirection: RampDirection};

// Draw only the visible figure. The text remains available via
// aria-describedby even before the first hover or focus.
export function Figure({figure, labels}: Help) {
  if (figure === 'tabSections' && labels) return <TabSections labels={labels} />;
  if (!figure || !Object.hasOwn(drawings, figure)) return null;
  return drawings[figure as keyof typeof drawings]();
}

// A field can have both keyboard focus and a pointer over another field.
// Show only the most recently requested explanation.
let dismiss: (() => void) | undefined;

export function FieldHelp({id, help, control}: {id: string, help: Help, control?: string}) {
  const ref = useRef<HTMLDivElement>(null);
  const [visible, show] = useState(false);
  useLayoutEffect(() => {
    if (!visible) return;
    const card = ref.current!;
    const row = (control && document.getElementById(control)) || card.parentElement!;
    // Feed rows use display:contents to share a grid. Their labels still
    // have a box in the same left column as a regular field.
    const anchor = row.getClientRects().length ? row : row.querySelector('label');
    if (!anchor) return;
    const r = anchor.getBoundingClientRect();
    const {width, height} = card.getBoundingClientRect();
    const beside = r.left >= width + 20;
    const y = beside ? r.top + (r.height - height) / 2
      : r.top >= height + 20 ? r.top - height - 10 : r.bottom + 10;
    const x = beside ? r.left - width - 10 : r.right - width;
    card.style.left = Math.max(10, Math.min(x, innerWidth - width - 10)) + 'px';
    card.style.top = Math.max(10, Math.min(y, innerHeight - height - 10)) + 'px';
  }, [visible, help, control]);
  useLayoutEffect(() => {
    const card = ref.current!;
    const row = (control && document.getElementById(control)) || card.parentElement!;
    const events = new AbortController();
    const {signal} = events;
    let timer: number | undefined;
    let clicking = false;
    const close = () => {
      clearTimeout(timer);
      if (dismiss !== close) return;
      show(false);
      dismiss = undefined;
      window.removeEventListener('keydown', escape, true);
      window.removeEventListener('scroll', close, true);
      window.removeEventListener('resize', close);
    };
    const escape = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.isComposing) return;
      e.stopPropagation();
      close();
    };
    const open = () => {
      if (dismiss === close) return;
      dismiss?.();
      dismiss = close;
      show(true);
      window.addEventListener('keydown', escape, true);
      window.addEventListener('scroll', close, true);
      window.addEventListener('resize', close);
    };
    row.addEventListener('pointerenter', e => {
      clearTimeout(timer);
      if (e.pointerType !== 'touch' && dismiss !== close) timer = window.setTimeout(open, 500);
    }, {signal});
    row.addEventListener('pointerleave', () => {
      clearTimeout(timer);
      clicking = false;
      if (dismiss === close) timer = window.setTimeout(close, 120);
    }, {signal});
    row.addEventListener('focusin', e => {
      if (!clicking && (e.target as Element).matches('input:focus-visible,select:focus-visible,button[aria-describedby]:focus-visible')) {
        clearTimeout(timer);
        open();
      }
    }, {signal});
    row.addEventListener('focusout', close, {signal});
    row.addEventListener('pointerdown', () => { clicking = true; close(); }, {signal});
    row.addEventListener('pointerup', () => { clicking = false; }, {signal});
    row.addEventListener('pointercancel', () => { clicking = false; }, {signal});
    row.addEventListener('input', close, {signal});
    return () => { events.abort(); close(); };
  }, [control]);
  return <div ref={ref} class="field-help" role="tooltip" id={id} hidden={!visible}>
    <strong>{help.title}</strong>
    {visible && <Figure {...help} />}
    <p>{help.text}</p>
  </div>;
}
