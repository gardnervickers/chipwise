// Drawings for the Shop and the tool drawer, to scale: a tool in its
// holder from the gauge line down, and a machine's travel envelope.
import { dims } from '../../contracts/shop.js';
import { num } from '../lib/format.ts';

const n1 = (x: number) => num(x, 1);
export interface Dims {d: number, hd: number, hl: number, stick: number, fl: number, shank: number}
export const toolDims = (t: any): Dims => dims(t);

// The holder, its flange at the gauge line (y = 0), tapering to its nose.
export function Holder({hd, hl, k}: {hd: number, hl: number, k: number}) {
  const w = hd*k, l = hl*k;
  return <path class="d-hold" d={`M${-w/2-4} 0H${w/2+4}V6H${w/2}L${w*.4} ${l}H${-w*.4}L${-w/2} 6H${-w/2-4}Z`} />;
}

// The cutter from the holder's nose (`top`) to its end. Its end follows its
// geometry: a point angle gives a cone, a corner radius rounds the corners
// (a full radius is a ball). The fluted length is hatched.
export function Cutter({t, k, top, end}: {t: any, k: number, top: number, end: number}) {
  const {d, fl, shank} = toolDims(t);
  const r = d/2*k, sr = Math.min(shank, d*1.5)/2*k, f0 = end - fl*k;
  const angle = +t.point_angle || +t.pointAngle || +t.angle;
  const corner = Math.min(+t.corner_radius || +t.cornerRadius || 0, d/2)*k;
  let tipEnd: number, body: string;
  if (angle > 0 && angle < 180) {
    const tipR = Math.min(r,(+t.tip_diameter || 0)*k/2);
    const tipH = Math.min((r-tipR)/Math.tan(angle/2*Math.PI/180), fl*k);
    tipEnd = end - tipH;
    body = `M${-r} ${f0}H${r}V${tipEnd}L${tipR} ${end}H${-tipR}L${-r} ${tipEnd}Z`;
  } else if (corner > 0) {
    tipEnd = end - corner;
    body = `M${-r} ${f0}H${r}V${tipEnd}A${corner} ${corner} 0 0 1 ${r-corner} ${end}H${-r+corner}A${corner} ${corner} 0 0 1 ${-r} ${tipEnd}Z`;
  } else {
    tipEnd = end;
    body = `M${-r} ${f0}H${r}V${end}H${-r}Z`;
  }
  const neck = Math.min(Math.max(0, f0-top), (+t.neck_length || 0)*k);
  const nr = (+t.neck_diameter || shank)*k/2;
  let hatch = '';
  for (let y = f0; y + r <= tipEnd + .01; y += Math.max(1,r*1.4)) hatch += `M${-r} ${y}L${r} ${y+r}`;
  return <>
    {f0-neck > top && <rect class="d-tool" x={-sr} y={top} width={sr*2} height={f0-neck-top} />}
    {neck > 0 && <rect class="d-tool" x={-nr} y={f0-neck} width={nr*2} height={neck} />}
    <path class="d-tool" d={body} />
    {hatch && <path class="d-hatch" d={hatch} />}
  </>;
}

// A tool in its holder at scale k, the gauge line at y = 0.
export const Mounted = ({t, k}: {t: any, k: number}) => {
  const {hd, hl, stick} = toolDims(t);
  return <><Holder hd={hd} hl={hl} k={k} /><Cutter t={t} k={k} top={hl*k} end={(hl+stick)*k} /></>;
};

// One scale for a set of tools, so a 3 mm and a 12 mm look different at a
// glance: the longest fits `len` and the widest holder `wide`.
export function rackScale(tools: any[], len: number, wide: number, most: number) {
  const all = tools.map(toolDims);
  if (!all.length) return most;
  return Math.min(most, len/Math.max(...all.map((t) => t.hl + t.stick)), wide/Math.max(...all.map((t) => t.hd)));
}

// The tool, large, with its diameter, flute length and stickout dimensioned.
export function ToolDrawing({t}: {t: any}) {
  const {d, hd, hl, stick, fl} = toolDims(t);
  const len = hl + stick, wide = Math.max(hd+8, d);
  const k = Math.min(3.4, 370/len, 240/wide);
  const end = len*k, top = hl*k, ex = wide*k/2 + 26;
  const vd = (x: number, y0: number, y1: number) => <path class="d-dim" d={`M${x} ${y0}V${y1}M${x-4} ${y0}h8M${x-4} ${y1}h8`} />;
  return <figure class="drawing">
    <svg viewBox="0 0 520 470" role="img" aria-label={`${t.name ?? 'Tool'} in its holder, drawn to scale`}><g transform="translate(260 34)">
      <path class="d-env" d="M-230 0H230" /><text class="d-txt faint" x={-230} y={-8}>Gauge line</text>
      <Mounted t={t} k={k} />
      <path class="d-dim" d={`M${-d/2*k} ${end+16}H${d/2*k}M${-d/2*k} ${end+11}v10M${d/2*k} ${end+11}v10`} />
      <text class="d-txt" text-anchor="middle" y={end+36}>Ø{n1(d)}</text>
      {vd(ex, end-fl*k, end)}<text class="d-txt" x={ex+10} y={end-fl*k/2+4}>{t.type === 'slot_mill' ? 'Head' : 'Flute'} {n1(fl)}</text>
      {vd(-ex, top, end)}<text class="d-txt" text-anchor="end" x={-ex-10} y={(top+end)/2+4}>Stickout {n1(stick)}</text>
    </g></svg>
    <figcaption><span class="label">Gauge length</span><span class="num">{n1(len)} mm</span></figcaption>
  </figure>;
}

// Travel envelope, table and spindle in a simple isometric, to scale.
export function MachineDrawing({m}: {m: any}) {
  const X = +m.travelX, Y = +m.travelY, Z = +m.travelZ;
  if (!(X > 0 && Y > 0 && Z > 0)) return null;
  const W = 500, H = 440, c = .866, s = .5;
  const k = Math.min((W-150)/((X+Y)*c), (H-100)/((X+Y)*s+Z));
  const ox = W/2 + (Y-X)*c*k/2, oy = H - 46 - (X+Y)*s*k;
  type V = [number, number, number];
  const P = (x: number, y: number, z: number): [number, number] => [+(ox+(x-y)*c*k).toFixed(1), +(oy+(x+y)*s*k-z*k).toFixed(1)];
  const poly = (cls: string, pts: V[]) => <polygon class={cls} points={pts.map((p) => P(...p).join(',')).join(' ')} />;
  const box = (a: V, b: V, cls: string) => <>
    {poly(cls, [[a[0],b[1],a[2]],[b[0],b[1],a[2]],[b[0],b[1],b[2]],[a[0],b[1],b[2]]])}
    {poly(cls, [[b[0],a[1],a[2]],[b[0],b[1],a[2]],[b[0],b[1],b[2]],[b[0],a[1],b[2]]])}
    {poly(cls+'2', [[a[0],a[1],b[2]],[b[0],a[1],b[2]],[b[0],b[1],b[2]],[a[0],b[1],b[2]]])}
  </>;
  const line = (a: V, b: V, cls: string) => <path class={cls} d={`M${P(...a)}L${P(...b)}`} />;
  const tt = Math.max(16, Z*.07);
  const r = Math.min(X, Y)*.09, a = P(X/2, Y/2, Z*.5), b = P(X/2, Y/2, Z*1.02), rx = r*k, ry = r*k*.5, tl = Z*.12*k;
  const lx = P(X/2, Y, 0), ly = P(X, Y/2, 0), lz = P(X, 0, Z/2);
  return <figure class="drawing">
    <svg viewBox={`0 0 ${W} ${H}`} role="img" aria-label={`${m.name ?? 'Machine'}: travel envelope, table and spindle, to scale`}>
      {poly('d-floor', [[0,0,0],[X,0,0],[X,Y,0],[0,Y,0]])}
      {poly('d-env', [[0,0,Z],[X,0,Z],[X,Y,Z],[0,Y,Z]])}
      {([[0,0],[X,0],[X,Y],[0,Y]] as [number, number][]).map(([x, y]) => line([x,y,0], [x,y,Z], 'd-env'))}
      {box([X*.08,Y*.28,0], [X*.92,Y*.72,tt], 'd-solid')}
      {line([X*.08,Y*.43,tt], [X*.92,Y*.43,tt], 'd-hatch')}
      {line([X*.08,Y*.57,tt], [X*.92,Y*.57,tt], 'd-hatch')}
      <path class="d-solid" d={`M${a[0]-rx} ${a[1]}V${b[1]}H${a[0]+rx}V${a[1]}`} />
      <ellipse class="d-solid2" cx={a[0]} cy={a[1]} rx={rx} ry={ry} />
      <path class="d-tool" d={`M${a[0]-3} ${a[1]}v${tl}h6v${-tl}`} />
      <text class="d-txt" text-anchor="end" x={lx[0]-12} y={lx[1]+18}>X {n1(X)}</text>
      <text class="d-txt" x={ly[0]+12} y={ly[1]+18}>Y {n1(Y)}</text>
      <text class="d-txt" x={lz[0]+10} y={lz[1]}>Z {n1(Z)}</text>
    </svg>
    <figcaption><span class="label">Travel</span><span class="num">{n1(X)} × {n1(Y)} × {n1(Z)} mm</span></figcaption>
  </figure>;
}

// The drawing a section names for its record, if any.
export function Drawing({kind, record}: {kind?: string, record: any}) {
  if (kind === 'tool') return <ToolDrawing t={record} />;
  if (kind === 'machine') return <MachineDrawing m={record} />;
  return null;
}
export const hasDrawing = (kind: string | undefined, record: any) =>
  kind === 'tool' || (kind === 'machine' && +record?.travelX > 0 && +record?.travelY > 0 && +record?.travelZ > 0);
