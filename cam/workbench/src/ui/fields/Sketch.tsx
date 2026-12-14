// Small orthographic drawings for field help. A solid blue stroke shows
// tool motion or a dimension, amber highlights material and dashed lines
// mark references. Arrowheads are local so multiple SVGs need no DOM ids.
import type { ComponentChildren } from 'preact';

export const blue = 'var(--accent)', gold = 'var(--amber-ink)', ink = 'var(--text)';
export const faint = 'var(--text-3)', grey = 'var(--text-2)';

export function sketch(body: ComponentChildren, height = 118) {
  return <svg viewBox={`0 0 286 ${height}`} fill="none" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">{body}</svg>;
}

export function note(x: number, y: number, text: string, color = ink, anchor = 'middle') {
  return <text x={x} y={y} fill={color} text-anchor={anchor}>{text}</text>;
}

export function line(d: string, stroke = blue, width = 2, dash?: string) {
  return <path d={d} stroke={stroke} stroke-width={width} stroke-dasharray={dash} />;
}

export const guide = (d: string) => line(d, faint, 1.3, '4 4');
export const part = (d: string) => <path d={d} fill="var(--press)" stroke={grey} stroke-width="1.4" />;
export const stock = (d: string) => <path d={d} fill="var(--amber-bg)" stroke={gold} stroke-width="1.4" />;
export const dot = (x: number, y: number, color = blue) => <circle cx={x} cy={y} r={3} fill={color} />;

export function tool(x: number, y: number, r: number, color = blue) {
  return <g>
    <circle cx={x} cy={y} r={r} stroke={color} stroke-width="1.6" fill="var(--accent-bg)" />
    {dot(x,y,color)}
  </g>;
}

export function arrow(x: number, y: number, toX: number, toY: number, color = blue, both = false) {
  const length = Math.hypot(toX-x, toY-y);
  const angle = Math.atan2(toY-y, toX-x) * 180 / Math.PI;
  const size = Math.min(6, length/3);
  return <g transform={`translate(${x} ${y}) rotate(${angle})`} stroke={color} stroke-width={both ? 1.5 : 2}>
    <path d={`M0 0H${length}m-${size} -${size * .6}l${size} ${size * .6}l-${size} ${size * .6}`} />
    {both && <path d={`M${size} -${size * .6}L0 0l${size} ${size * .6}`} />}
  </g>;
}
export const span = (x: number, y: number, toX: number, toY: number) => arrow(x,y,toX,toY,blue,true);
