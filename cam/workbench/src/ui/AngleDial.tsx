import { useLayoutEffect, useRef } from 'preact/hooks';
import { blockedArcs, reachableAt, ringPoint } from '../../contracts/angledial.js';
import { activeDial, cancelAngle, closeDial, commitAngle, dial, dialShape, draftAngle, dragAngle } from '../app/angle.ts';
import { clockSig, version, viewport } from '../app/state.ts';
import { num } from '../lib/format.ts';

export function AngleDial() {
  version.value;
  const opened = dial.value;
  const playing = clockSig.value.playing;
  const state = activeDial();
  const shape = state && dialShape(state);
  const handle = useRef<HTMLButtonElement>(null);
  const ring = useRef<SVGPathElement>(null);
  const blocked = useRef<SVGPathElement>(null);
  const ticks = useRef<SVGPathElement>(null);
  const drag = useRef<number | null>(null);
  const stepping = useRef(false);

  useLayoutEffect(() => {
    // Playback can follow another operation without running the edit sync.
    if (opened && (playing || !state)) closeDial();
  }, [opened, playing, state]);

  useLayoutEffect(() => {
    if (!shape || !state || !viewport) return;
    const projected = (a: number, r: number) => viewport.project(ringPoint(shape, a, r), true);
    const point = (a: number, r: number) => {
      const {x, y} = projected(a, r);
      return `${x.toFixed(1)} ${y.toFixed(1)}`;
    };
    const arc = (start: number, end: number) => {
      const count = Math.max(1, Math.ceil((end - start) / 4));
      return Array.from({length:count+1}, (_, i) =>
        `${i === 0 ? 'M' : 'L'}${point(start + (end - start) * i / count, shape.radius)}`).join('');
    };
    const paint = () => {
      const visible = viewport.active === state.setup && !viewport.transition;
      const button = handle.current!;
      const p = projected(state.angle, shape.radius);
      button.hidden = !visible || p.behind;
      button.style.transform = `translate(${p.x}px, ${p.y}px)`;
      button.classList.toggle('label-left', p.x > viewport.canvas.clientWidth - 96);
      ring.current!.setAttribute('d', visible ? arc(0, 360) : '');
      blocked.current!.setAttribute('d', visible ? blockedArcs(shape.travel).map(([a, b]: number[]) => arc(a, b)).join('') : '');
      ticks.current!.setAttribute('d', visible ? [...new Set<number>(shape.stops.map((a: number) => a % 360))].map((a: number) =>
        `M${point(a, shape.radius * .94)}L${point(a, shape.radius * 1.06)}`).join('') : '');
    };
    paint();
    viewport.addEventListener('render', paint);
    return () => viewport.removeEventListener('render', paint);
  }, [shape, state]);

  useLayoutEffect(() => {
    // Scope a captured pointer to the open operation.
    drag.current = null;
    stepping.current = false;
  }, [state?.session]);

  if (!state || !shape) return null;
  const valid = reachableAt(shape.travel, state.angle);
  const finish = (e: PointerEvent, commit: boolean) => {
    if (drag.current !== e.pointerId) return;
    drag.current = null;
    const angle = activeDial();
    if (commit && angle && angle.angle !== angle.saved) commitAngle(angle.angle);
    else cancelAngle();
  };
  const keyCommit = () => {
    if (!stepping.current) return;
    stepping.current = false;
    const angle = activeDial();
    if (angle && angle.angle !== angle.saved) commitAngle(angle.angle);
  };
  return <div class="angle-overlay">
    <svg aria-hidden="true"><path ref={ring} class="angle-ring" /><path ref={blocked} class="angle-blocked" /><path ref={ticks} class="angle-ticks" /></svg>
    <button ref={handle} type="button" class={`angle-handle${valid ? '' : ' invalid'}`} aria-label={`A angle ${num(state.angle, 1)} degrees`}
      aria-disabled={!!state.pending} title="Drag to set A. Hold Alt for free rotation."
      onPointerDown={(e) => {
        if (e.button !== 0 || state.pending || drag.current !== null) return;
        e.currentTarget.setPointerCapture(e.pointerId);
        drag.current = e.pointerId;
      }}
      onPointerMove={(e) => { if (drag.current === e.pointerId) dragAngle(e.clientX, e.clientY, e.altKey); }}
      onPointerUp={(e) => finish(e, true)} onPointerCancel={(e) => finish(e, false)}
      onLostPointerCapture={(e) => finish(e, false)}
      onKeyDown={(e) => {
        const step = e.key === 'ArrowUp' || e.key === 'ArrowRight' ? 1 : e.key === 'ArrowDown' || e.key === 'ArrowLeft' ? -1 : 0;
        const angle = activeDial();
        if (!step || !angle || angle.pending) return;
        e.preventDefault();
        e.stopPropagation();
        stepping.current = true;
        draftAngle(angle.angle + step * (e.shiftKey ? 15 : 1));
      }}
      onKeyUp={(e) => { if (e.key.startsWith('Arrow')) keyCommit(); }} onBlur={keyCommit}>
      <span class="angle-knob" /><span class="angle-label num">A{num(state.angle, 1)}°</span>
    </button>
  </div>;
}
