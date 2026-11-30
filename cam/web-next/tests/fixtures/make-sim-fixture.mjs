import { mkdir, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const workFromPart = [1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1];
const timeScale = .01;
const radians = Math.PI / 180;
const clamp = (value, low, high) => Math.min(high, Math.max(low,value));
const stock = 65535;
const flat = {id:'T1',number:1,kind:'flat',diameter:6,cornerRadius:0,fluteLength:10,stickout:16,
  shankDiameter:6,holder:[{diameter:13,length:10},{diameter:17,length:14}]};
const ball = {...flat,id:'T2',number:2,kind:'ball',diameter:4,cornerRadius:2,fluteLength:9};

function program(initial) {
  const segments = {count:0,t0:[],t1:[],kind:[],op:[],tool:[],line:[],from:[],to:[],arc:{index:[],center:[],normal:[],sweep:[]}};
  const ops = [];
  let time = 0, from = initial, op, tool;
  function start(name, cutter, dwell = 0) {
    time += dwell;
    op = ops.length;
    tool = cutter;
    ops.push({id:`op-${op+1}`,name,colorIndex:op,t0:time,t1:time,tool:[flat,ball][tool].id});
  }
  function move(to, seconds, kind = 1, arc) {
    const i = segments.count++;
    const t0 = time;
    segments.t0.push(t0);
    segments.t1.push(time += seconds);
    segments.kind.push(kind);
    segments.op.push(op);
    segments.tool.push(tool);
    segments.line.push(i+8);
    segments.from.push(...from);
    segments.to.push(...to);
    if (arc) {
      segments.arc.index.push(i);
      segments.arc.center.push(...arc.center);
      segments.arc.normal.push(...arc.normal);
      segments.arc.sweep.push(arc.sweep);
    }
    ops[op].t1 = time;
    const result = {from,to,t0,t1:time,line:i+8};
    from = to;
    return result;
  }
  return {ops,segments,start,move,total:() => time};
}

function pocket() {
  const p = program([-30,-18,6,0]);
  const rows = [-11,-6.6,-2.2,2.2,6.6,11];
  const bounds = {min:[-36,-22,-16],max:[36,22,0]};
  p.start('Rough pocket',0);
  p.move([-21,rows[0],6,0],1,0);
  const entry = p.move([-21,rows[0],-6,0],4,3,{center:[-21,rows[0]+1,6],normal:[0,0,1],sweep:2*Math.PI});
  const passes = rows.map((y,index) => {
    const x = index%2 === 0 ? 21 : -21;
    if (index) p.move([-x,y,-6,0],1.5);
    return p.move([x,y,-6,0],12);
  });
  p.move([-21,11,6,0],1,0);
  p.start('Finish pocket',0,1.5);
  p.move([-21,11,-8,0],4);
  const finish = [p.move([21,11,-8,0],13),p.move([21,-11,-8,0],7),
    p.move([-21,-11,-8,0],13),p.move([-21,11,-8,0],7)];
  for (const [i,y] of [6.6,2.2,-2.2,-6.6].entries()) {
    const startX = i%2 ? 21 : -21;
    p.move([startX,y,-8,0],1.5);
    finish.push(p.move([-startX,y,-8,0],13));
  }
  p.move([-21,-6.6,12,0],1.25,0);
  p.move([29,-10,12,0],2,0);
  const gougePass = finish[2];
  const problems = [{id:1,kind:'left',severity:'note',op:'op-1',xyz:[-21,-11,-6],depth:.23,t:entry.t1,line:entry.line,
    detail:'Material left near entry.'},
  {id:2,kind:'gouge',severity:'error',op:'op-2',xyz:[17,-13.5,-8],depth:.15,t:gougePass.t0+1.2,line:gougePass.line,
    detail:'Floor gouge near the wall.'}];
  return {bounds,p,problems,summary:{remainingMm3:0.42,leftoverMaxMm:.23,gougeMaxMm:.15,collisions:0},
    prepare(x,y) {
      return [sweepTime(passes,x,y,3),sweepTime(finish,x,y,3)];
    },
    sample(x,y,z,[rough,finished]) {
      if (z >= -6 && rough < Infinity) return [rough,0,0];
      if (z >= -8 && finished < Infinity) return [finished,1,x > 13 && x < 18 && y < -12 ? 3 : 0];
      return [0,255,z > -6 && x < -21 && y < -11 ? 1 : 2];
    }};
}

function sweepTime(passes,x,y,radius) {
  let earliest = Infinity;
  for (const {from,to,t0,t1} of passes) {
    // The linear test passes are aligned with X or Y. Solve when the leading edge reaches this voxel.
    const a = from[0] === to[0] ? 1 : 0, b = 1-a;
    const cross = (b ? y : x)-from[b];
    if (Math.abs(cross) > radius) continue;
    const span = to[a]-from[a];
    const along = (a ? y : x)-from[a];
    const reach = Math.sqrt(radius*radius-cross*cross);
    const center = along/span, margin = reach/Math.abs(span);
    if (center+margin < 0 || center-margin > 1) continue;
    earliest = Math.min(earliest,t0+Math.max(0,center-margin)*(t1-t0));
  }
  return earliest;
}

function rotary() {
  const p = program([-24,-8,14,0]);
  const bounds = {min:[-29,-12,-12],max:[29,12,12]};
  p.start('Index and mill flat',0);
  p.move([-24,0,15,0],1,0);
  p.move([-24,0,15,90],8,0);
  p.move([-24,0,8.25,90],3);
  const facet = p.move([24,0,8.25,90],38);
  p.move([24,0,15,90],1,0);
  p.start('Helical groove',1,4);
  p.move([-20,0,15,90],2.5,0);
  p.move([-20,0,7.1,90],4);
  const helix = p.move([20,0,7.1,810],120);
  p.move([20,0,15,810],1,0);
  p.move([25,-4,16,843],4,0);
  const problems = [{id:1,kind:'left',severity:'note',op:'op-1',xyz:[12,8,-2],depth:.28,t:facet.t0+28,line:facet.line,
    detail:'Material left at indexed flat.'},
  {id:2,kind:'holder',severity:'error',op:'op-2',xyz:[9,9,0],depth:.18,t:helix.t0+87,line:helix.line,
    detail:'Holder collision at helical groove.'}];
  return {bounds,p,problems,summary:{remainingMm3:0.7,leftoverMaxMm:.28,gougeMaxMm:0,collisions:1}, rotary:true,
    prepare(x,y) { return Math.abs(x) > 21.5 ? (x > 0 ? 1 : -1) : 0; },
    sample(x,y,z,lug) {
      const radius = Math.hypot(y,z);
      if (lug ? Math.abs(y) > 10 || z < -9 || z > (lug > 0 ? 9 : 11) : radius > 10.25) return [0,255,0];
      if (x > -24 && x < 24 && y >= 8.25 && Math.abs(z) < 3) return [facet.t0+(x+24)*(facet.t1-facet.t0)/48,0,0];
      if (x > -21 && x < 21 && radius > 7.1) {
        const angle = Math.atan2(y,z);
        const angleAtX = (90+720*clamp((x+20)/40,0,1))*radians;
        const angularError = Math.abs(Math.atan2(Math.sin(angle-angleAtX),Math.cos(angle-angleAtX)));
        if (Math.hypot((radius-8.9)*.6,angularError*8.9) < 2.1) {
          return [helix.t0+clamp((x+20)/40,0,1)*(helix.t1-helix.t0),1,x > 8 && x < 10 ? 4 : 0];
        }
      }
      return [0,255,lug && Math.abs(y) > 8.9 ? 1 : 2];
    }};
}

function stress() {
  const bounds = {min:[-48,-45,-44],max:[48,45,44]};
  const radius = 22, pointsPerTurn = 512, count = pointsPerTurn*407;
  const step = 2*Math.PI/pointsPerTurn;
  const secondsPerSegment = .04;
  const ring = Array.from({length:pointsPerTurn},(_,i) => [radius*Math.cos(i*step),radius*Math.sin(i*step)]);
  const p = program([radius,0,40,0]);
  p.start('Dense roughing',0);
  p.move([radius,0,39,0],.5);
  for (let i = 1; i < count; i++) {
    if (i === 104_448) p.start('Dense finishing',1);
    const next = [...ring[i % pointsPerTurn],39,0];
    if (i % 4 === 0) p.move(next,secondsPerSegment,3,{center:[0,0,39],normal:[0,0,1],sweep:step});
    else p.move(next,secondsPerSegment);
  }
  const problems = [
    {id:1,kind:'left',severity:'note',op:'op-1',xyz:[22,0,39],depth:.28,t:p.segments.t1[1],line:p.segments.line[1],
      detail:'Material left inside the circular path.'},
    {id:2,kind:'gouge',severity:'error',op:'op-2',xyz:[0,22,39],depth:.15,t:p.segments.t1[104_448],line:p.segments.line[104_448],
      detail:'Circular finish overlaps the checked wall.'},
  ];
  return {bounds,p,problems,summary:{remainingMm3:.8,leftoverMaxMm:.28,gougeMaxMm:.15,collisions:0},
    fillVolume(buffer,[nx,ny,nz],center,scale) {
      const n = nx*ny*nz, plane = nx*ny;
      const cut = new Uint16Array(plane);
      for (let y = 0; y < ny; ++y) for (let x = 0; x < nx; ++x) {
        const xx = center(0,x), yy = center(1,y);
        if (Math.abs(Math.hypot(xx,yy)-radius) < 3) {
          const angle = (Math.atan2(yy,xx)+2*Math.PI) % (2*Math.PI);
          cut[y*nx+x] = Math.ceil((.5 + angle/step*secondsPerSegment)/scale);
        }
      }
      const removal = new DataView(buffer.buffer,buffer.byteOffset,2*n);
      const operation = buffer.subarray(2*n,3*n);
      const classification = buffer.subarray(3*n);
      operation.fill(255);
      classification.fill(2);
      for (let z = 0; z < nz; ++z) {
        const atCutDepth = center(2,z) >= 39;
        const base = z*plane;
        for (let i = 0; i < plane; ++i) {
          const code = atCutDepth ? cut[i] : 0, index = base+i;
          removal.setUint16(2*index,code || stock,true);
          if (code) {
            operation[index] = 0;
            classification[index] = 0;
          }
        }
      }
    }};
}

let denseFixture;
const scenarios = {pocket,rotary,stress:() => denseFixture ??= stress()};
export const simFixtureNames = Object.keys(scenarios);
export function makeSimFixture(name, {rev=7,setup='setup-1',resolution=192,jobId=name} = {}) {
  const fixture = scenarios[name]();
  const {p, bounds:{min,max}, problems, summary} = fixture;
  resolution = clamp(Math.trunc(resolution),32,384);
  const size = max.map((value,i) => value-min[i]);
  const dims = size.map((value) => Math.max(1,Math.round(value*resolution/Math.max(...size))));
  const search = new URLSearchParams({rev,setup,resolution});
  const kinematics = {kind:fixture.rotary ? 'xyza' : 'xyz',workFromPart,rotary:fixture.rotary ? [
    {name:'A',axis:[1,0,0],center:[0,0,0],sign:1,wrapped:false,min:-99999,max:99999},
  ] : []};
  const scale = Math.max(timeScale,p.total()/65534);
  const manifest = {rev,setup,source:'posted',joints:['x','y','z','a'],kinematics,tools:[flat,ball],ops:p.ops,segments:p.segments,
    total:p.total(),timing:'feed',volume:{url:`/api/jobs/${encodeURIComponent(jobId)}/sim/volume?${search}`,dims,min,max,timeScale:scale},
    summary,problems};
  return {manifest,volume:() => {
    const n = dims[0]*dims[1]*dims[2];
    const buffer = Buffer.allocUnsafe(4*n);
    const center = (axis,i) => min[axis]+(i+.5)*size[axis]/dims[axis];
    if (fixture.fillVolume) {
      fixture.fillVolume(buffer,dims,center,scale);
      return buffer;
    }
    for (let y = 0; y < dims[1]; y++) for (let x = 0; x < dims[0]; x++) {
      const xx = center(0,x), yy = center(1,y), prepared = fixture.prepare(xx,yy);
      for (let z = 0; z < dims[2]; z++) {
        const i = (z*dims[1]+y)*dims[0]+x;
        const [removed,op,category] = fixture.sample(xx,yy,center(2,z),prepared);
        const clock = removed > 0 ? Math.ceil(removed/scale) : category ? stock : 0;
        buffer.writeUInt16LE(clock,2*i);
        buffer[2*n+i] = op;
        buffer[3*n+i] = category;
      }
    }
    return buffer;
  }};
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  const output = resolve(process.argv[2] ?? 'sim-fixtures');
  await mkdir(output,{recursive:true});
  for (const name of simFixtureNames) {
    const {manifest,volume} = makeSimFixture(name,{resolution:Number(process.argv[3] ?? 192)});
    await writeFile(resolve(output,name+'.json'), JSON.stringify(manifest,null,2)+'\n');
    await writeFile(resolve(output,name+'.bin'), volume());
  }
}
