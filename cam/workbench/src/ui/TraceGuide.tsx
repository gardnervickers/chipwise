// A guide is authored in the operation's XY frame. The first vertex is
// repeated only in the saved polyline, so editing it also moves the seam.
import { useState } from 'preact/hooks';
import { stateOf } from '../../contracts/fields.js';
import { geometryTargets } from '../app/geometry.ts';
import { startOperationPointPick, targetsOf } from '../app/picking.ts';
import { S } from '../app/state.ts';
import { NumberBox, Seg, cx } from './kit.tsx';
import { Crosshair } from './fields/Fields.tsx';

type XY = [number, number];
const same = (a: XY, b: XY) => a[0] === b[0] && a[1] === b[1];

function Sketch({points, closed}: {points: XY[], closed: boolean}) {
  const bounds = points.reduce(([l,r,b,t], [x,y]) =>
    [Math.min(l,x), Math.max(r,x), Math.min(b,y), Math.max(t,y)], [Infinity,-Infinity,Infinity,-Infinity]);
  const [l,r,b,t] = bounds;
  const scale = Math.min(250 / Math.max(.01, r-l), 82 / Math.max(.01, t-b));
  const xy = points.map(([x,y]) => [140 + (x-(l+r)/2)*scale, 54 - (y-(b+t)/2)*scale]);
  return <svg viewBox="0 0 280 108" width="100%" height="108" role="img" aria-label="Trace guide in operation XY">
    <path fill="none" stroke="currentColor" stroke-width="1.5" d={`M${xy.join(' L')}${closed ? ' Z' : ''}`} />
    {xy.map(([x,y],i) => <g key={i}>
      <circle cx={x} cy={y} r={i ? 3 : 5} fill={i ? 'currentColor' : '#dc8538'} />
      <text x={x+(x>245 ? -7 : 7)} y={y+(y<18 ? 13 : -5)} text-anchor={x>245 ? 'end' : 'start'} fill="currentColor" font-size="11">{i+1}</text>
    </g>)}
  </svg>;
}

export function TraceGuide({op, disabled}: {op:any, disabled:boolean}) {
  const [next, setNext] = useState(['','']);
  const targets = targetsOf(op);
  const projected = stateOf(op.params?.depthFrom).value === 'surface';
  const guide: XY[] = targets.traceGuide ?? [];
  const closed = guide.length > 2 && same(guide[0],guide[guide.length-1]);
  const rows = closed ? guide.slice(0,-1) : guide;
  const picked = targets.chains?.length || targets.edges?.length || targets.chainSource || targets.faceContours;
  const picking = S.valuePick?.op === op.id && S.valuePick.key === 'traceGuide';
  const write = (points:XY[], close = closed) => {
    const updated = {...targetsOf(op)};
    if (points.length) updated.traceGuide = close && points.length > 2 ? [...points, points[0]] : points;
    else delete updated.traceGuide;
    geometryTargets(op, {targets:updated});
  };
  const clear = <button type="button" class="btn small" disabled={disabled || picking} onClick={() => write([])}>Remove XY guide</button>;
  if (!projected) return rows.length ? <div class="acts"><span class="warn">Restore Project onto faces or remove the XY guide.</span>{clear}</div> : null;
  const valid = next.every(v => v.trim() !== '' && Number.isFinite(Number(v)));
  const blocked = disabled || picking;
  return <>
    <p class="note">Project along tool −Z. Set axial tip depth from the receiving mesh in Heights. Width and normal depth vary with slope. The ramp angle sets descent relative to the surface. Downhill travel adds to Z slope.</p>
    {picked ? <p class="note">{targets.faceContours ? 'Remove Face Contours to select a guide and receiving faces separately.' :
      'Using picked edges. Remove them to draw an XY guide.'} {rows.length > 0 && clear}</p> :
      <section aria-label="XY guide">
        <p class="note">Draw a guide in operation XY, in mm from the setup origin. Changing the index turns the guide with the axes.</p>
        {rows.length > 0 && <>
          <Sketch points={rows} closed={closed} />
          <Seg label="Guide shape" full value={closed ? 'closed' : 'open'}
            choices={[{value:'open', label:'Open', disabled:blocked}, {value:'closed', label:'Closed', disabled:blocked || rows.length < 3}]}
            onPick={value => write(rows, value === 'closed')} />
        </>}
        <table aria-label="Guide points" style={{width:'100%', tableLayout:'fixed'}}>
          <thead><tr><th style={{width:28}}>#</th><th>X (mm)</th><th>Y (mm)</th><th style={{width:32}} /></tr></thead>
          <tbody>
            {rows.map((row, i) => <tr key={i}><td>{i+1}</td>
              {row.map((value,j) => <td key={j}><NumberBox label={`${j ? 'Y' : 'X'} of guide point ${i+1}`} disabled={blocked} value={String(value)}
                onCommit={text => {
                  if (!text.trim() || !Number.isFinite(Number(text))) return false;
                  const point:XY = [...row];
                  point[j] = Number(text);
                  if (!same(row,point)) write(rows.map((p,k) => i === k ? point : p));
                }} /></td>)}
              <td><button type="button" class="reset" aria-label={`Remove guide point ${i+1}`} disabled={blocked}
                onClick={() => write(rows.filter((_,k) => i !== k))}>×</button></td>
            </tr>)}
            <tr><td>+</td>{next.map((text,i) => <td key={i}>
              <input class="input num" aria-label={`New guide ${i ? 'Y' : 'X'}`} inputMode="decimal" value={text} disabled={blocked}
                onInput={e => setNext(next.map((v,j) => i === j ? e.currentTarget.value : v))} /></td>)}<td /></tr>
          </tbody>
        </table>
        <div class="acts">
          <button type="button" class="btn small" disabled={blocked || !valid}
            onClick={() => { write([...rows, [Number(next[0]),Number(next[1])]]); setNext(['','']); }}>Add point</button>
          <button type="button" class={cx('btn small', picking && 'primary')} aria-pressed={picking} disabled={disabled}
            onClick={() => startOperationPointPick(op, 'traceGuide', point => write([...rows,point]))}>
            <Crosshair />{picking ? 'Picking point…' : 'Pick point'}</button>
          {rows.length > 0 && <button type="button" class="btn small" disabled={blocked} onClick={() => write(rows.slice(0,-1))}>Undo last point</button>}
          {rows.length > 1 && <button type="button" class="btn small" disabled={blocked}
            onClick={() => write(closed ? [rows[0],...rows.slice(1).reverse()] : [...rows].reverse())}>Reverse</button>}
          {rows.length > 0 && clear}
        </div>
      </section>}
  </>;
}
