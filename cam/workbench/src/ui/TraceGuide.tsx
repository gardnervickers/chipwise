// A guide is authored in the operation's XY frame. The first vertex is
// repeated only in the saved polyline, so editing it also moves the seam.
import { useState } from 'preact/hooks';
import { stateOf } from '../../contracts/fields.js';
import { geometryTargets } from '../app/geometry.ts';
import { startOperationPointPick, targetsOf } from '../app/picking.ts';
import { S } from '../app/state.ts';
import { configFields, Required } from './Config.tsx';
import { NumberBox, Seg, cx } from './kit.tsx';
import { Crosshair } from './fields/Fields.tsx';

type XY = [number, number, number?];
const same = (a: XY, b: XY) => a[0] === b[0] && a[1] === b[1];

// Display only. The planner receives exact circular bulges, including the closing arc.
function samples(points:XY[], closed:boolean) {
  return points.flatMap(([x,y,bulge],i):XY[] => {
    if (!bulge || !closed && i === points.length-1) return [[x,y]];
    const [u,v] = points[(i+1)%points.length];
    const k = (1/bulge-bulge)/4;
    const cx = (x+u)/2-(v-y)*k, cy = (y+v)/2+(u-x)*k;
    const sweep = Math.atan(bulge)*4;
    const count = Math.ceil(Math.abs(sweep)*20);
    return Array.from({length:count},(_,j) => {
      const a = j*sweep/count;
      return [cx+(x-cx)*Math.cos(a)-(y-cy)*Math.sin(a),cy+(x-cx)*Math.sin(a)+(y-cy)*Math.cos(a)];
    });
  });
}

function Sketch({points, closed, slot, other}: {points: XY[], closed: boolean, slot:boolean, other?:XY[]}) {
  const path = samples(points,closed), rim = samples(other ?? [],false);
  const bounds = [...path,...rim].reduce(([l,r,b,t], [x,y]) =>
    [Math.min(l,x), Math.max(r,x), Math.min(b,y), Math.max(t,y)], [Infinity,-Infinity,Infinity,-Infinity]);
  const [l,r,b,t] = bounds;
  const scale = Math.min(250 / Math.max(.01, r-l), 82 / Math.max(.01, t-b));
  const project = ([x,y]:XY) => [140 + (x-(l+r)/2)*scale, 54 - (y-(b+t)/2)*scale];
  const xy = points.map(project);
  return <svg viewBox="0 0 280 108" width="100%" height="108" role="img" aria-label={slot ? 'Slot guide in operation XY' : 'Trace guide in operation XY'}>
    {rim.length > 1 && <path fill="none" stroke="currentColor" stroke-dasharray="4 2" d={`M${rim.map(project).join(' L')}`} />}
    <path fill="none" stroke="currentColor" stroke-width="1.5" d={`M${path.map(project).join(' L')}${closed ? ' Z' : ''}`} />
    {xy.map(([x,y],i) => <g key={i}>
      <circle cx={x} cy={y} r={i ? 3 : 5} fill={i ? 'currentColor' : '#dc8538'} />
      <text x={x+(x>245 ? -7 : 7)} y={y+(y<18 ? 13 : -5)} text-anchor={x>245 ? 'end' : 'start'} fill="currentColor" font-size="11">{i+1}</text>
    </g>)}
  </svg>;
}

type Props = {op:any, disabled:boolean};

export function TraceGuide(props:Props) {
  return <GuideEditor {...props} />;
}

export function SlotGuides({op,disabled}:Props) {
  const [tab,setTab] = useState('0');
  const mode = stateOf(op.params?.slotGuideMode).value;
  const guides = targetsOf(op).slotGuides ?? [];
  const pair = mode === 'rims';
  const width = op.readouts?.slot?.widthsMm?.[0];
  const index = guides.length && (pair || guides.length > 1) ? Number(tab) : 0;
  const outline = mode !== 'centerline' && !pair;
  if (outline && !guides.length) return null;
  const picking = S.valuePick?.op === op.id;
  return <>
    {outline && <p class="warn">Choose Centerline or Paired rims, or remove the drawn guides to select an outline.</p>}
    {pair && op.status === 'generated' && Number.isFinite(width) && <strong>Measured width {width.toFixed(3)} mm</strong>}
    <p class="note">{pair ? 'Pick two matching wall chains or draw both rims. Start and finish follow the first rim.' :
      'Pick a chain or draw a centerline.'} Set the bottom Z in Heights. The opening pass cuts the full tool width.</p>
    {(pair || guides.length > 1) && guides.length > 0 &&
      <Seg label="Edit rim" full value={String(index)} choices={[
        {value:'0',label:'First rim',disabled:picking || disabled},
        {value:'1',label:'Second rim',disabled:picking || disabled},
      ]} onPick={setTab} />}
    <GuideEditor key={index} op={op} disabled={disabled} rim={index} />
  </>;
}

function GuideEditor({op, disabled, rim}:Props & {rim?:number}) {
  const [next, setNext] = useState(['','']);
  const targets = targetsOf(op);
  const slot = rim !== undefined;
  const key = slot ? 'slotGuides' : 'traceGuide';
  const projected = stateOf(op.params?.depthFrom).value === 'surface';
  const guide: XY[] = (slot ? targets.slotGuides?.[rim] : targets.traceGuide) ?? [];
  const closed = guide.length > 2 && same(guide[0],guide[guide.length-1]);
  const rows = closed ? guide.slice(0,-1) : guide;
  const minimum = slot ? 2 : 3;
  const picked = targets.chains?.length || targets.edges?.length || targets.chainSource || targets.faceContours
    || slot && (targets.faces?.length || targets.features?.length);
  const picking = S.valuePick?.op === op.id && S.valuePick.key === key;
  const write = (points:XY[], close = closed) => {
    const updated = {...targetsOf(op)};
    const loop = close && points.length >= minimum;
    if (slot) {
      const paths = [...(updated.slotGuides ?? [])];
      const path = points.map(([x,y,b],i) => [x,y,loop || i+1 < points.length ? b ?? 0 : 0]);
      if (loop) path.push([points[0][0],points[0][1],0]);
      if (path.length) paths[rim] = path;
      else paths.splice(rim,1);
      if (paths.length) updated.slotGuides = paths;
      else delete updated.slotGuides;
    } else if (points.length) updated.traceGuide = loop ? [...points,points[0]] : points;
    else delete updated.traceGuide;
    geometryTargets(op, {targets:updated});
  };
  const reverse = () => {
    const order = closed ? [0,...rows.slice(1).map((_,i) => rows.length-1-i)] : rows.map((_,i) => rows.length-1-i);
    write(order.map(i => slot ? [rows[i][0],rows[i][1],-(rows[(i+rows.length-1)%rows.length][2] ?? 0)] : rows[i]));
  };
  const clear = <button type="button" class="btn small" disabled={disabled || picking} onClick={() => write([])}>Remove XY guide</button>;
  if (!slot && !projected) return rows.length ? <div class="acts"><span class="warn">Restore Project onto faces or remove the XY guide.</span>{clear}</div> : null;
  const valid = next.every(v => v.trim() !== '' && Number.isFinite(Number(v)));
  const blocked = disabled || picking;
  // A single point cannot describe a path. Before the first point the user
  // can still use a model selection instead of entering an XY pair.
  const fields = configFields(next.map((value, i) => ({
    id:key + '-' + i, label:'New guide ' + (i ? 'Y' : 'X'), value,
    active:!picked && !blocked, required:rows.length === 1 || next.some(v => v.trim()),
  })));
  return <>
    {!slot && <p class="note">Project along tool −Z. Set axial tip depth from the receiving mesh in Heights. Width and normal depth vary with slope. The ramp angle sets descent relative to the surface. Downhill travel adds to Z slope.</p>}
    {picked ? <p class="note">{slot ? 'Remove model picks to draw an XY guide.' : targets.faceContours ? 'Remove Face Contours to select a guide and receiving faces separately.' :
      'Using picked edges. Remove them to draw an XY guide.'} {rows.length > 0 && clear}</p> :
      <section aria-label="XY guide">
        <p class="note">Draw a guide in operation XY, in mm from the setup origin. Changing the index turns the guide with the axes.</p>
        {rows.length > 0 && <>
          <Sketch points={rows} closed={closed} slot={slot} other={slot ? targets.slotGuides?.[1-rim] : undefined} />
          <Seg label="Guide shape" full value={closed ? 'closed' : 'open'}
            choices={[{value:'open', label:'Open', disabled:blocked}, {value:'closed', label:'Closed', disabled:blocked || rows.length < minimum}]}
            onPick={value => write(rows, value === 'closed')} />
        </>}
        {slot && <p class="note">Arc ° turns from this point to the next. Use positive for counterclockwise, negative for clockwise, zero for a line. Join spans tangentially.</p>}
        <table aria-label="Guide points" style={{width:'100%', tableLayout:'fixed'}}>
          <thead><tr><th style={{width:28}}>#</th><th>X (mm)</th><th>Y (mm)</th>{slot && <th>Arc °</th>}<th style={{width:32}} /></tr></thead>
          <tbody>
            {rows.map((row, i) => <tr key={i}><td>{i+1}</td>
              {row.slice(0,2).map((value,j) => <td key={j}><NumberBox label={`${j ? 'Y' : 'X'} of guide point ${i+1}`} disabled={blocked} value={String(value)}
                onCommit={text => {
                  if (!text.trim() || !Number.isFinite(Number(text))) return false;
                  const point:XY = [...row];
                  point[j] = Number(text);
                  if (!same(row,point)) write(rows.map((p,k) => i === k ? point : p));
                }} /></td>)}
              {slot && <td>{(closed || i < rows.length-1) && <NumberBox label={`Arc degrees from point ${i+1}`} disabled={blocked}
                value={String(Number((Math.atan(row[2] ?? 0)*720/Math.PI).toFixed(8)))}
                onCommit={text => {
                  const degrees = Number(text);
                  if (!text.trim() || !Number.isFinite(degrees) || Math.abs(degrees) >= 360) return false;
                  write(rows.map((p,k) => i === k ? [p[0],p[1],Math.tan(degrees*Math.PI/720)] : p));
                }} />}</td>}
              <td><button type="button" class="reset" aria-label={`Remove guide point ${i+1}`} disabled={blocked}
                onClick={() => write(rows.filter((_,k) => i !== k))}>×</button></td>
            </tr>)}
            <tr><td>+</td>{next.map((text,i) => {
              const field = fields.get(key + '-' + i);
              return <td key={i} data-missing={field?.missing || undefined}>
                <input class="input num" id={key + '-' + i} required={field?.required} aria-label={`New guide ${i ? 'Y' : 'X'}`} inputMode="decimal" value={text} disabled={blocked}
                  onInput={e => setNext(next.map((v,j) => i === j ? e.currentTarget.value : v))} />
                {field?.missing && <Required field={field} />}
              </td>;
            })}{slot && <td />}<td /></tr>
          </tbody>
        </table>
        <div class="acts">
          <button type="button" class="btn small" disabled={blocked || !valid}
            onClick={() => { write([...rows, [Number(next[0]),Number(next[1])]]); setNext(['','']); }}>Add point</button>
          <button type="button" class={cx('btn small', picking && 'primary')} aria-pressed={picking} disabled={disabled}
            onClick={() => startOperationPointPick(op, key, point => write([...rows,point]))}>
            <Crosshair />{picking ? 'Picking point…' : 'Pick point'}</button>
          {rows.length > 0 && <button type="button" class="btn small" disabled={blocked} onClick={() => write(rows.slice(0,-1))}>Undo last point</button>}
          {rows.length > 1 && <button type="button" class="btn small" disabled={blocked}
            onClick={reverse}>Reverse</button>}
          {rows.length > 0 && clear}
        </div>
      </section>}
  </>;
}
