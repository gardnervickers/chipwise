import { Matrix4, Vector3 } from 'three';

export const jointNames = ['X','Y','Z','A','B','C'];
const z = new Vector3(0,0,1);
const radians = Math.PI/180;
const clamp = (n) => Math.min(1,Math.max(0,n));
const lerp = (a,b,f) => a+(b-a)*f;

function lastStart(moves, clock, time) {
  let lo = 0, hi = moves.length;
  while (lo < hi) {
    const mid = lo + ((hi-lo) >>> 1);
    if (moves[mid][clock][0] <= time) lo = mid+1;
    else hi = mid;
  }
  return lo-1;
}

export function machineHead({moves,total_s}, seconds) {
  const time = Math.max(0,Math.min(total_s,seconds));
  const index = Math.max(0,lastStart(moves,'times',time));
  const [start,end] = moves[index].times;
  const fraction = end > start ? clamp((time-start)/(end-start)) : 1;
  return {index,time,fraction};
}

export function mapTime(moves, seconds, from, to, fromEnd, toEnd) {
  if (seconds <= 0) return 0;
  if (seconds >= fromEnd) return toEnd;
  const i = lastStart(moves,from,seconds);
  const previous = moves[i], next = moves[i+1];
  const a = previous?.[from] ?? [0,0], b = previous?.[to] ?? [0,0];
  if (seconds < a[1]) return lerp(b[0],b[1],(seconds-a[0])/(a[1]-a[0]));
  const end = next?.[from][0] ?? fromEnd;
  return end > a[1]
    ? lerp(b[1],next?.[to][0] ?? toEnd,(seconds-a[1])/(end-a[1]))
    : b[1];
}

function arcGeometry({arc,tcp_from,tcp_to}) {
  const normal = new Vector3(...arc.normal).normalize();
  const origin = new Vector3(...arc.center);
  const start = new Vector3(...tcp_from).sub(origin);
  origin.addScaledVector(normal,start.dot(normal));
  const radial = new Vector3(...tcp_from).sub(origin);
  const end = new Vector3(...tcp_to).sub(origin);
  const rise = end.dot(normal);
  const radius = radial.length();
  const delta = end.addScaledVector(normal,-rise).length()-radius;
  radial.divideScalar(radius);
  const tangent = new Vector3().crossVectors(normal,radial);
  return {normal,origin,radial,tangent,rise,radius,delta,sweep:arc.sweep};
}

// Pivots use millimetres in zero-angle work (table) or relative to the
// zero-angle gauge (head). Each side lists its innermost stage first.
export function machineKinematics(profile) {
  const mount = new Matrix4().set(...profile.work_from_part);
  const workOrigin = new Matrix4().makeTranslation(...profile.work_offset);
  const stages = profile.rotaries.map((rotary) => ({
    ...rotary, index:jointNames.indexOf(rotary.name), axis:new Vector3(...rotary.axis).normalize(),
    pivot:new Vector3(...rotary.pivot), frame:new Matrix4(),
  }));
  const arcs = new Map();
  for (const [i,move] of profile.moves.entries()) if (move.arc) arcs.set(i,arcGeometry(move));
  const result = {
    joints:new Float64Array(6), tip:new Vector3(), axis:new Vector3(),
    part:new Matrix4(), spindle:new Matrix4(),
    stages:Object.fromEntries(stages.map(({name,frame}) => [name,frame])),
  };
  const table = new Matrix4(), head = new Matrix4(), rotation = new Matrix4();
  const offset = new Vector3(), zeroTip = new Vector3(), tcp = new Vector3();
  const carriage = new Vector3(), carriageMatrix = new Matrix4();
  return ({index,fraction:f}) => {
    const move = profile.moves[index];
    const {joints,tip,axis,part,spindle} = result;
    for (let j = 3; j < joints.length; j++) joints[j] = lerp(move.from[j],move.to[j],f);
    table.copy(workOrigin);
    head.identity();
    for (let i = stages.length-1; i >= 0; i--) {
      const stage = stages[i];
      const matrix = stage.side === 'table' ? table : head;
      rotation.makeRotationAxis(stage.axis,(joints[stage.index]%360)*stage.sign*radians);
      offset.copy(stage.pivot).applyMatrix4(rotation).negate().add(stage.pivot);
      matrix.multiply(rotation.setPosition(offset));
      stage.frame.copy(matrix);
    }
    part.multiplyMatrices(table,mount);
    zeroTip.set(0,0,-move.gauge_length);
    if (f === 0 || f === 1) {
      carriage.fromArray(f === 0 ? move.from : move.to);
    } else {
      // TCP retains a part-frame chord or arc. Its actual carriage trace is
      // nonlinear when a rotary moves, even when the commanded tip is parked.
      const arc = arcs.get(index);
      if (arc) {
        const angle = arc.sweep*f, radius = arc.radius+arc.delta*f;
        tcp.copy(arc.origin).addScaledVector(arc.radial,radius*Math.cos(angle))
          .addScaledVector(arc.tangent,radius*Math.sin(angle)).addScaledVector(arc.normal,f*arc.rise);
      } else {
        tcp.fromArray(move.tcp_from).lerp(offset.fromArray(move.tcp_to),f);
      }
      carriage.copy(tcp).applyMatrix4(part).sub(offset.copy(zeroTip).applyMatrix4(head));
    }
    carriage.toArray(joints);
    carriageMatrix.makeTranslation(carriage.x,carriage.y,carriage.z);
    spindle.multiplyMatrices(carriageMatrix,head);
    for (const stage of stages) {
      if (stage.side === 'head') stage.frame.premultiply(carriageMatrix);
    }
    tip.copy(zeroTip).applyMatrix4(spindle);
    axis.copy(z).transformDirection(spindle);
    return result;
  };
}

export function nearLimit({min,max}, value) {
  const band = min != null && max != null ? (max-min)*.05 : 0;
  return (min != null && value <= min+band) || (max != null && value >= max-band);
}
