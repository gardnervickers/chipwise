import { useLayoutEffect, useRef } from 'preact/hooks';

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

// A field can have both keyboard focus and a pointer over another field.
// Show only the most recently requested explanation.
let dismiss: (() => void) | undefined;

export function FieldHelp({id, help}: {id: string, help: Help}) {
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const card = ref.current!;
    const row = card.parentElement!;
    const events = new AbortController();
    const {signal} = events;
    let timer: number | undefined;
    const close = () => {
      clearTimeout(timer);
      card.hidden = true;
      if (dismiss === close) dismiss = undefined;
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
      dismiss?.();
      dismiss = close;
      card.hidden = false;
      const r = row.getBoundingClientRect();
      const {width, height} = card.getBoundingClientRect();
      const beside = r.left >= width + 20;
      const y = beside ? r.top + (r.height - height) / 2
        : r.top >= height + 20 ? r.top - height - 10 : r.bottom + 10;
      card.style.left = Math.max(10, (beside ? r.left - 10 : r.right) - width) + 'px';
      card.style.top = Math.max(10, Math.min(y, innerHeight - height - 10)) + 'px';
      window.addEventListener('keydown', escape, true);
      window.addEventListener('scroll', close, true);
      window.addEventListener('resize', close);
    };
    row.addEventListener('pointerenter', e => {
      clearTimeout(timer);
      if (e.pointerType !== 'touch' && card.hidden) timer = window.setTimeout(open, 500);
    }, {signal});
    row.addEventListener('pointerleave', () => {
      clearTimeout(timer);
      if (!card.hidden) timer = window.setTimeout(close, 120);
    }, {signal});
    row.addEventListener('focusin', e => {
      if ((e.target as Element).matches('input:focus-visible,select:focus-visible')) {
        clearTimeout(timer);
        open();
      }
    }, {signal});
    row.addEventListener('focusout', close, {signal});
    row.addEventListener('pointerdown', close, {signal});
    row.addEventListener('input', close, {signal});
    return () => { events.abort(); close(); };
  }, []);
  return <div ref={ref} class="field-help" role="tooltip" id={id} hidden>
    <strong>{help.title}</strong>
    {help.figure === 'tabSections' && help.labels && <TabSections labels={help.labels} />}
    {help.figure === 'rampDirection' && <RampDirection />}
    <p>{help.text}</p>
  </div>;
}
