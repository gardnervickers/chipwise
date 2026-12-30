// Small pictures of toolpath shapes, named by the manifest's `picker.glyph`.
// Each is drawn in a 40×30 box with strokes only, so it takes the ink of
// whatever holds it.
import type { JSX } from 'preact';
import { cx } from './kit.tsx';

const PATHS: Record<string, () => JSX.Element> = {
  'face-pass':() => <path d="M3 6h34M37 6v6M37 12H3M3 12v6M3 18h34M37 18v6M37 24H3" />,
  'rolling-cuts':() => <>
    <path d="M3 5h34M3 25h34" opacity=".35" />
    <path d="M3 22C17 22 17 8 9 8S3 22 12 22S25 8 17 8S11 22 20 22S33 8 25 8S19 22 28 22Q34 22 37 16" />
  </>,
  terraces:() => <path d="M3 26h34M6 21h28M10 16h20M14 11h12M17 6h6" />,
  'offset-rings':() => <><rect x="3" y="4" width="34" height="22" rx="3" /><rect x="9" y="9" width="22" height="12" rx="2" /><path d="M15 15h10" /></>,
  corner:() => <><path d="M3 26V4h34" opacity=".35" /><path d="M5 22c0-8 4-14 12-16M5 16c0-4 2-8 6-10" /></>,
  'wall-pass':() => <><rect x="5" y="5" width="30" height="20" rx="4" /><rect x="2" y="2" width="36" height="26" rx="6" opacity=".35" /></>,
  'floor-pass':() => <path d="M3 8h34M3 13h34M3 18h34M3 23h34" />,
  outline:() => <><path d="M6 6h22l6 6v12H6z" /><path d="M2 2h28l8 8v18H2z" opacity=".35" /></>,
  'keyway-symbol':() => <><rect x="3" y="11" width="34" height="8" rx="4" /><path d="M7 15h26" /></>,
  'guided-rows':() => <>
    <path d="M3 13C13 -4 27 15 37 3M3 27C13 16 27 31 37 12" opacity=".4" />
    <path d="M3 17C13 1 27 19 37 6M3 20C13 6 27 23 37 8M3 23C13 11 27 27 37 10" />
  </>,
  raster:() => <path d="M3 5h34v4H3v4h34v4H3v4h34v4H3" />,
  'level-rings':() => <><ellipse cx="20" cy="15" rx="17" ry="11" /><ellipse cx="20" cy="15" rx="11" ry="7" /><ellipse cx="20" cy="15" rx="5" ry="3" /></>,
  'even-rings':() => <><path d="M4 15c0-9 32-9 32 0s-32 9-32 0" /><path d="M10 15c0-5 20-5 20 0s-20 5-20 0" /><path d="M16 15c0-2 8-2 8 0" /></>,
  crease:() => <><path d="M3 22c10 0 12-16 34-16" /><path d="M3 25c11 0 14-16 34-16" opacity=".5" /></>,
  flank:() => <path d="M6 26 12 4M14 26l5-22M22 26l4-22M30 26l3-22" />,
  points:() => <><circle cx="10" cy="15" r="4" /><circle cx="30" cy="15" r="4" /><path d="M10 15h.01M30 15h.01" stroke-width="3" /></>,
  pecks:() => <path d="M20 3v24M16 9h8M16 15h8M16 21h8" />,
  helix:() => <><circle cx="20" cy="15" r="11" /><circle cx="20" cy="15" r="7" opacity=".55" /></>,
  seat:() => <path d="M8 4v8h24V4M14 12v14h12V12" />,
  'thread-pitch':() => <path d="M14 3l12 4-12 4 12 4-12 4 12 4-12 4" />,
  stroke:() => <path d="M4 22c6-14 10-14 16 0s10 14 16 0" />,
  bevel:() => <><path d="M3 24h20l14-14V4" /><path d="M3 20h18l12-12V4" opacity=".5" /></>,
  turn:() => <><ellipse cx="20" cy="15" rx="6" ry="12" /><path d="M20 3h14M20 27h14M34 3v24" opacity=".5" /><path d="M14 9l12 2M14 15l12 2M14 21l12 2" /></>,
  wrap:() => <><ellipse cx="20" cy="15" rx="16" ry="10" /><path d="M8 12c8 6 16-6 24 0" /></>,
};
const Blank = () => <rect x="6" y="6" width="28" height="18" rx="4" opacity=".4" />;

export function Glyph({name, class:className}: {name?: string | null, class?: string}) {
  const Shape = (name && PATHS[name]) || Blank;
  return <svg class={cx('glyph', className)} viewBox="0 0 40 30" aria-hidden="true"><Shape /></svg>;
}
