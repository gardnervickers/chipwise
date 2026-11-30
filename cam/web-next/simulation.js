import { Matrix4, Vector3 } from './vendor/three.module.min.js';

const clamp = (value, min, max) => Math.min(max, Math.max(min, value));
const radians = Math.PI / 180;
const identity = Object.freeze([1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1]);

function segmentPoint(column, offset, { x, y, z }) {
  return new Vector3(column[offset+x], column[offset+y], column[offset+z]);
}

export function buildTimeline(manifest) {
  const { joints, kinematics, segments, total, ops, tools, problems } = manifest;
  const jointIndex = Object.fromEntries(joints.map((name, index) => [name.toLowerCase(), index]));
  const { count, arc } = segments;
  const from = Float64Array.from(segments.from);
  const to = Float64Array.from(segments.to);
  const curves = new Map();
  for (const [slot, index] of arc.index.entries()) {
    const offset = index * joints.length;
    const point = segmentPoint(from, offset, jointIndex);
    const end = segmentPoint(to, offset, jointIndex);
    const normal = new Vector3().fromArray(arc.normal, slot*3).normalize();
    const origin = new Vector3().fromArray(arc.center, slot*3);
    origin.addScaledVector(normal, point.clone().sub(origin).dot(normal));
    const radial = point.sub(origin);
    const tangent = new Vector3().crossVectors(normal, radial);
    const rise = end.sub(origin).dot(normal);
    curves.set(index, { origin, radial, tangent, normal, rise, sweep:arc.sweep[slot] });
  }
  const workFromPart = new Matrix4().set(...kinematics.workFromPart);
  const rotary = kinematics.rotary.map(({ name, axis, center, sign }) => ({
    index:jointIndex[name.toLowerCase()],
    axis:new Vector3(...axis).normalize(),
    center:new Vector3(...center),
    sign,
  }));
  return {
    joints, jointIndex, kinematics, workFromPart, rotary, ops, tools, problems, count, total,
    t0:Float64Array.from(segments.t0),
    t1:Float64Array.from(segments.t1),
    kind:Uint8Array.from(segments.kind),
    op:Int32Array.from(segments.op),
    tool:Int32Array.from(segments.tool),
    line:Uint32Array.from(segments.line),
    from, to, curves,
  };
}

export function atTime({ count, t0, t1, total }, value) {
  const time = clamp(value, 0, total);
  if (!count) return { index:-1, fraction:0, time };

  // Select the most recent start. During a dwell or tool change we keep the
  // previous segment's endpoint until the next segment begins.
  let lo = 0, hi = count;
  while (lo < hi) {
    const mid = lo + ((hi-lo) >>> 1);
    if (t0[mid] <= time) lo = mid+1;
    else hi = mid;
  }
  const index = Math.max(0, lo-1);
  const start = t0[index], end = t1[index];
  const fraction = time >= end ? 1 : clamp((time-start)/(end-start), 0, 1);
  return { index, fraction, time };
}

export function jointsAt(timeline, { index, fraction }, result = new Float64Array(timeline.joints.length)) {
  if (index < 0) return result.fill(0);
  const { length } = timeline.joints;
  const { from, to, jointIndex, curves } = timeline;
  const offset = index * length;
  if (fraction === 0 || fraction === 1) {
    const column = fraction === 0 ? from : to;
    for (let i = 0; i < length; i++) result[i] = column[offset+i];
    return result;
  }
  for (let i = 0; i < length; i++) {
    const start = from[offset+i];
    result[i] = start + (to[offset+i]-start)*fraction;
  }
  const curve = curves.get(index);
  if (curve) {
    const { origin, radial, tangent, normal, rise, sweep } = curve;
    const angle = sweep*fraction;
    const point = origin.clone()
      .addScaledVector(radial, Math.cos(angle))
      .addScaledVector(tangent, Math.sin(angle))
      .addScaledVector(normal, rise*fraction);
    result[jointIndex.x] = point.x;
    result[jointIndex.y] = point.y;
    result[jointIndex.z] = point.z;
  }
  return result;
}

export function poseAt({ jointIndex, workFromPart, rotary }, joints, view = 'machine') {
  const tip = segmentPoint(joints, 0, jointIndex);
  const axis = new Vector3(0, 0, 1);
  const part = workFromPart.clone();
  const rotation = new Matrix4();
  const translation = new Vector3();
  // Each rotary axis and pivot is in work coordinates, applied in manifest order.
  for (const joint of rotary) {
    const angle = (joints[joint.index] ?? 0) * joint.sign * radians;
    if (angle === 0) continue;
    rotation.makeRotationAxis(joint.axis, angle);
    translation.copy(joint.center).applyMatrix4(rotation).negate().add(joint.center);
    part.premultiply(rotation.setPosition(translation));
  }
  if (view === 'part') {
    const inverse = part.invert();
    tip.applyMatrix4(inverse);
    axis.transformDirection(inverse);
    return { tip:tip.toArray(), axis:axis.toArray(), partMatrix:identity };
  }
  return { tip:tip.toArray(), axis:axis.toArray(), partMatrix:part.transpose().toArray() };
}

export function cutterProfile(tool) {
  const radius = (tool?.diameter > 0 ? tool.diameter : 6)/2;
  const corner = tool?.kind === 'ball' ? radius :
    tool?.kind === 'bullnose' ? clamp(tool.cornerRadius ?? tool.corner_radius ?? 0, 0, radius) : 0;
  return { radius, corner };
}
