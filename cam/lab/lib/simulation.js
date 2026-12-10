import { Matrix4, Vector3 } from '../vendor/three.module.min.js';

const clamp = (value, min, max) => Math.min(max, Math.max(min, value));
const radians = Math.PI / 180;
const identity = Object.freeze([1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1]);
const linearAxes = {x:[1,0,0],y:[0,1,0],z:[0,0,1]};
const arcStride = 13;
const sweepColumn = 12;
const splineStride = 12;
export const volumeBrickSize = 8;
const littleEndianHost = new Uint8Array(new Uint16Array([1]).buffer)[0] === 1;

// Range inputs serialize user input to 15 significant digits.
export const scrubberEnd = (duration) => Number(duration.toPrecision(15));
export const scrubberTime = (value, max, start, end) => value >= max ? end : start + value;

function segmentPoint(column, offset, { x, y, z }) {
  return new Vector3(column[offset+x], column[offset+y], column[offset+z]);
}

function prepareTimeline(manifest) {
  const { joints, kinematics, segments, total, ops, tools, problems } = manifest;
  const jointIndex = Object.fromEntries(joints.map((name, index) => [name.toLowerCase(), index]));
  const { count, arc, spline } = segments;
  const from = Float64Array.from(segments.from);
  const to = Float64Array.from(segments.to);
  // The worker transfers the lookup and all curve coefficients as two buffers.
  // Slots are one-based so zero marks a segment without an arc.
  const arcSlots = new Uint32Array(count);
  const curves = new Float64Array(arc.index.length * arcStride);
  const point = new Vector3(), end = new Vector3(), origin = new Vector3();
  const normal = new Vector3(), radial = new Vector3(), tangent = new Vector3();
  // Arc data and XYZ endpoints share their segment's frame. The frame is
  // applied only after interpolation, when computing the rendered pose.
  for (const [slot, index] of arc.index.entries()) {
    const offset = index * joints.length;
    const {x,y,z} = jointIndex;
    point.set(from[offset+x],from[offset+y],from[offset+z]);
    end.set(to[offset+x],to[offset+y],to[offset+z]);
    normal.fromArray(arc.normal,slot*3).normalize();
    origin.fromArray(arc.center,slot*3);
    origin.addScaledVector(normal,radial.copy(point).sub(origin).dot(normal));
    radial.copy(point).sub(origin);
    tangent.crossVectors(normal,radial);
    const rise = end.sub(origin).dot(normal);
    const base = slot * arcStride;
    origin.toArray(curves,base);
    radial.toArray(curves,base+3);
    tangent.toArray(curves,base+6);
    normal.multiplyScalar(rise).toArray(curves,base+9);
    curves[base+sweepColumn] = arc.sweep[slot];
    arcSlots[index] = slot+1;
  }
  const splineSlots = new Uint32Array(spline ? count : 0);
  const splineSteps = new Uint16Array(spline ? count : 0);
  const splineControls = Float64Array.from(spline?.controls ?? []);
  for (const [slot, index] of (spline?.index ?? []).entries()) {
    const base = slot*splineStride;
    const [a,b,c,d] = Array.from({length:4},(_,i) => new Vector3().fromArray(splineControls,base+i*3));
    const first = a.addScaledVector(b,-2).add(c).length();
    const last = b.addScaledVector(c,-2).add(d).length();
    // Maximum chord error is bounded by the second derivative times h²/8.
    splineSlots[index] = slot+1;
    splineSteps[index] = clamp(Math.ceil(Math.sqrt(.75*Math.max(first,last)/.05)),1,4096);
  }
  return {
    joints, jointIndex, kinematics, ops, tools, problems, count, total,
    t0:Float64Array.from(segments.t0),
    t1:Float64Array.from(segments.t1),
    kind:Uint8Array.from(segments.kind),
    interp:segments.interp ? Uint8Array.from(segments.interp) : new Uint8Array(count),
    op:Int32Array.from(segments.op),
    tool:Int32Array.from(segments.tool),
    line:Uint32Array.from(segments.line),
    from, to, arcSlots, curves, splineSlots, splineSteps, splineControls,
  };
}

function hydrateTimeline(timeline) {
  const {kinematics,jointIndex} = timeline;
  const workFromPart = new Matrix4().set(...kinematics.workFromPart);
  const rotary = kinematics.rotary.map(({ name, axis, center, sign, moves = 'table', parallelTo }) => ({
    index:jointIndex[name.toLowerCase()],
    axis:new Vector3(...(axis ?? linearAxes[parallelTo])).normalize(),
    center:new Vector3(...center),
    sign,
    moves,
  }));
  const gaugeLengths = timeline.tools.map((tool) => tool.gaugeLength ??
    ((tool.stickout ?? 0) + (tool.holder ?? []).reduce((length,section) => length + section.length,0)));
  return {...timeline,workFromPart,rotary,gaugeLengths};
}

export function buildTimeline(manifest) {
  return hydrateTimeline(prepareTimeline(manifest));
}

export function sweepAt({arcSlots,curves}, index) {
  const slot = arcSlots[index];
  return slot ? curves[(slot-1)*arcStride+sweepColumn] : 0;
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

// The stock and motion clocks always stay in setup time, even when the
// scrubber presents a single operation starting at zero.
export function playbackRange(s) {
  const ops = s.job?.setups.find(({id}) => id === s.simSetup)?.ops || [];
  const selected = s.op;
  const op = selected && ops.find(({id}) => id === selected);
  if (s.planning) return disabledRange('Planning');
  if (s.job?.verification?.error && !s.pending) return disabledRange('Check failed');
  if (s.job?.planRevision === null && !s.pending) return disabledRange('Plan failed');
  if (s.job?.programEmpty) return disabledRange(op?.enabled === false ? 'Off' : 'No path');
  if (s.pending || !s.verified || s.verification?.rev !== s.job?.rev) return disabledRange('Checking');
  return focusRange(s.timeline,ops,selected,s.simError ? 'Unavailable' : s.simPending ? 'Loading' : 'No path');
}

const disabledRange = (status, time = 0) => ({t0:time,t1:time,playable:false,status});

export function focusRange(timeline, ops, selected, unavailable = 'No path') {
  const index = selected ? ops.findIndex(({id}) => id === selected) : -1;
  const op = ops[index];
  if (!timeline?.count) {
    if (op?.enabled === false) return disabledRange('Off');
    if (op?.status === 'refused') return disabledRange('No path');
    return disabledRange(unavailable);
  }
  if (!selected) return {t0:0,t1:timeline.total,playable:true,status:''};
  const path = timeline.ops.find(({id,t0,t1}) => id === selected && t1 > t0);
  if (op?.enabled !== false && op?.status !== 'refused' && path) return {t0:path.t0,t1:path.t1,op:selected,playable:true,status:''};
  // Operations without motion meet the result of the last earlier path.
  for (let i = index-1; i >= 0; i--) {
    const previous = timeline.ops.find(({id,t0,t1}) => id === ops[i].id && t1 > t0);
    if (previous) return disabledRange(op.enabled === false ? 'Off' : 'No path',previous.t1);
  }
  return disabledRange(op?.enabled === false ? 'Off' : 'No path');
}

export function selectionHead(timeline, range, time) {
  const head = atTime(timeline,clamp(time,range.t0,range.t1));
  // At a shared boundary atTime picks the next operation's first move.
  // Keep the ending operation's tool and endpoint at that same stock time.
  if (range.op && head.time === range.t1) {
    let index = head.index;
    while (index >= 0 && timeline.ops[timeline.op[index]]?.id !== range.op) index--;
    if (index >= 0) return {index,fraction:1,time:head.time};
  }
  return head;
}

export function jointsAt(timeline, { index, fraction }, result = new Float64Array(timeline.joints.length)) {
  if (index < 0) return result.fill(0);
  const { length } = timeline.joints;
  const { from, to, jointIndex, arcSlots, curves, splineSlots, splineControls } = timeline;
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
  const slot = arcSlots[index];
  if (slot) {
    const base = (slot-1)*arcStride;
    const angle = curves[base+sweepColumn]*fraction;
    const cos = Math.cos(angle), sin = Math.sin(angle);
    const coordinate = (i) => curves[base+i] + cos*curves[base+i+3] + sin*curves[base+i+6] + fraction*curves[base+i+9];
    result[jointIndex.x] = coordinate(0);
    result[jointIndex.y] = coordinate(1);
    result[jointIndex.z] = coordinate(2);
  }
  const splineSlot = splineSlots?.[index];
  if (splineSlot) {
    const base = (splineSlot-1)*splineStride;
    const t = fraction, u = 1-t;
    const coordinate = (i) => u*u*u*splineControls[base+i] + 3*u*u*t*splineControls[base+i+3] +
      3*u*t*t*splineControls[base+i+6] + t*t*t*splineControls[base+i+9];
    result[jointIndex.x] = coordinate(0);
    result[jointIndex.y] = coordinate(1);
    result[jointIndex.z] = coordinate(2);
  }
  return result;
}

export function poseAt({ jointIndex, workFromPart, rotary, interp, tool, gaugeLengths }, joints, view = 'machine', index = -1) {
  const tcp = interp[index] === 1;
  const tip = segmentPoint(joints, 0, jointIndex);
  const axis = new Vector3(0, 0, 1);
  const part = workFromPart.clone();
  const rotation = new Matrix4();
  const translation = new Vector3();
  const gaugeLength = gaugeLengths[tool[index]] ?? 0;
  let headTip;
  // Table pivots are in work coordinates. Head pivots are relative to the
  // zero-angle gauge point and affect the tool only.
  for (const joint of rotary) {
    const angle = (joints[joint.index] ?? 0) * joint.sign * radians;
    if (angle === 0) continue;
    rotation.makeRotationAxis(joint.axis, angle);
    if (joint.moves === 'head') {
      axis.transformDirection(rotation);
      if (!tcp) {
        headTip ??= new Vector3(0,0,-gaugeLength);
        headTip.sub(joint.center).applyMatrix4(rotation).add(joint.center);
      }
    } else {
      translation.copy(joint.center).applyMatrix4(rotation).negate().add(joint.center);
      part.premultiply(rotation.setPosition(translation));
    }
  }
  if (headTip) {
    headTip.z += gaugeLength;
    tip.add(headTip);
  }
  if (view === 'part') {
    const inverse = part.invert();
    if (!tcp) tip.applyMatrix4(inverse);
    axis.transformDirection(inverse);
    return { tip:tip.toArray(), axis:axis.toArray(), partMatrix:identity, originMatrix:inverse.transpose().toArray() };
  }
  if (tcp) tip.applyMatrix4(part);
  return { tip:tip.toArray(), axis:axis.toArray(), partMatrix:part.transpose().toArray(), originMatrix:identity };
}

export function cutterProfile(tool) {
  const radius = (tool?.diameter > 0 ? tool.diameter : 6)/2;
  const corner = tool?.kind === 'ball' ? radius :
    tool?.kind === 'bullnose' ? clamp(tool.cornerRadius ?? tool.corner_radius ?? 0, 0, radius) : 0;
  return { radius, corner };
}

// Sample the exact exported meridian for display. Stock removal uses the
// analytic arcs on the server and is independent of this mesh resolution.
export function revolvedSections({revolved}) {
  const sections = [];
  for (const [index, segment] of revolved.profile.segments.entries()) {
    const {start,end} = segment;
    const kind = revolved.components[index];
    let section = sections.at(-1);
    if (!section || section.kind !== kind) {
      section = {kind, points:[[0,start.z]]};
      if (start.r > 0) section.points.push([start.r,start.z]);
      sections.push(section);
    }
    if (segment.kind === 'arc') {
      const {center,ccw} = segment;
      const angle = (p) => Math.atan2(p.z-center.z,p.r-center.r);
      const begin = angle(start);
      const tau = 2*Math.PI;
      const sign = ccw ? 1 : -1;
      const sweep = ((sign*(angle(end)-begin))%tau+tau)%tau;
      const radius = Math.hypot(start.r-center.r,start.z-center.z);
      const count = Math.ceil(sweep*64/Math.PI);
      for (let i = 1; i < count; i++) {
        const a = begin+sign*sweep*i/count;
        section.points.push([Math.max(0,center.r+radius*Math.cos(a)),center.z+radius*Math.sin(a)]);
      }
    }
    section.points.push([end.r,end.z]);
  }
  for (const {points} of sections) points.push([0,points.at(-1)[1]]);
  return sections.filter(({points}) => points[0][1] < points.at(-1)[1]);
}

function volumeBricks(removal, classification, [nx,ny,nz]) {
  const side = volumeBrickSize;
  const brickDims = [nx,ny,nz].map((size) => Math.ceil(size/side));
  const bricks = new Uint16Array(2*brickDims[0]*brickDims[1]*brickDims[2]);
  let dest = 0;
  for (let z = 0; z < nz; z += side) {
    for (let y = 0; y < ny; y += side) {
      for (let x = 0; x < nx; x += side) {
        let latest = 0, diagnostic = 0;
        brickCells: for (let k = z; k < Math.min(z+side,nz); k++) {
          for (let j = y; j < Math.min(y+side,ny); j++) {
            const start = (k*ny+j)*nx+x;
            const end = start+Math.min(side,nx-x);
            for (let i = start; i < end; i++) {
              const code = removal[i];
              if (code === 65535) {
                // This brick can never be skipped, so its class flag no longer matters.
                latest = code;
                break brickCells;
              }
              latest = Math.max(latest,code);
              if (code && classification[i] >= 3) diagnostic = 1;
            }
          }
        }
        bricks[dest++] = latest;
        bricks[dest++] = diagnostic;
      }
    }
  }
  return {bricks,brickDims};
}

export function decodeVolume({ dims, min, max, timeScale }, buffer) {
  if (dims.length !== 3 || dims.some((n) => !Number.isInteger(n) || n < 1 || n > 384) ||
      min.length !== 3 || max.length !== 3 || max.some((v,i) => !Number.isFinite(v-min[i]) || v <= min[i]) ||
      !Number.isFinite(timeScale) || timeScale <= 0) throw new Error('Invalid simulation volume bounds');
  const count = dims[0]*dims[1]*dims[2];
  if (buffer.byteLength !== 4*count) throw new Error('Incomplete simulation volume');
  const removal = new Uint16Array(buffer,0,count);
  if (!littleEndianHost) {
    const wire = new DataView(buffer,0,2*count);
    for (let i = 0; i < count; i++) removal[i] = wire.getUint16(2*i,true);
  }
  const operation = new Uint8Array(buffer,2*count,count);
  const classification = new Uint8Array(buffer,3*count,count);
  return {removal,operation,classification,...volumeBricks(removal,classification,dims)};
}

let worker;
let nextRequest = 0;
const pendingRequests = new Map();

function simulationWorker() {
  if (worker) return worker;
  const instance = new Worker(new URL('./simulation.js',import.meta.url),{type:'module',name:'Chipwise simulation'});
  instance.addEventListener('message',({data:{id,value,error}}) => {
    pendingRequests.get(id)?.(value,error && Object.assign(new Error(error.message),error));
  });
  const failed = (event) => {
    if (worker !== instance) return;
    worker = undefined;
    instance.terminate();
    for (const finish of pendingRequests.values()) finish(undefined,new Error(event.message || 'Simulation worker failed.'));
  };
  instance.addEventListener('error',failed);
  instance.addEventListener('messageerror',failed);
  worker = instance;
  return instance;
}

function requestWorker(kind, parameters, signal) {
  return new Promise((resolve,reject) => {
    signal?.throwIfAborted();
    const instance = simulationWorker();
    const id = ++nextRequest;
    const finish = (value,error) => {
      pendingRequests.delete(id);
      signal?.removeEventListener('abort',abort);
      if (error) reject(error);
      else resolve(value);
    };
    const abort = () => {
      instance.postMessage({id,kind:'abort'});
      finish(undefined,signal.reason);
    };
    pendingRequests.set(id,finish);
    signal?.addEventListener('abort',abort,{once:true});
    instance.postMessage({id,kind,...parameters});
  });
}

export async function loadSimulationManifest(url, expected, signal) {
  const result = await requestWorker('manifest',{url,expected},signal);
  if (result.timeline) result.timeline = hydrateTimeline(result.timeline);
  return result;
}

export function loadSimulationVolume(url, metadata, signal) {
  return requestWorker('volume',{url,metadata},signal);
}

// Motion and stock follow the plan. Requests and manifest diagnostics follow the job revision.
export class SimulationStockCache {
  entries = new Map();

  constructor(viewport, url, changed, {
    manifest = loadSimulationManifest, volume = loadSimulationVolume,
    failure,
    idle = () => new Promise((resolve) => globalThis.requestIdleCallback ?
      requestIdleCallback(resolve) : setTimeout(resolve,50)),
  } = {}) {
    Object.assign(this,{viewport,url,changed,manifest,volume,idle,failure});
  }

  select(plan, rev, setup) {
    // A pending plan has no identity yet. Keep completed volumes detached until it is known.
    const newPlan = plan !== undefined && plan !== this.plan;
    if (!newPlan && this.rev === rev && this.setup === setup) return false;
    for (const entry of this.entries.values()) {
      for (const controller of entry.requests.values()) controller.abort();
      entry.requests.clear();
      if (this.rev !== rev) entry.errors.clear();
    }
    if (newPlan) {
      this.entries.clear();
      this.viewport.disposeVolumeCache();
      this.plan = plan;
    } else if (this.setup !== setup) this.viewport.discardFineVolume(this.setup);
    this.rev = rev;
    this.setup = setup;
    return true;
  }

  entry(setup) {
    if (!this.entries.has(setup)) this.entries.set(setup,{requests:new Map(),errors:new Map()});
    return this.entries.get(setup);
  }

  warm(setups, playing) {
    if (this.rev == null || !this.setup) return;
    if (this.request(this.setup,192)) return;
    if (!this.viewport.canRenderVolume) return;
    if (playing) this.entry(this.setup).requests.get(384)?.abort();
    else if (this.viewport.hasVolume(this.setup,192)) this.request(this.setup,384);
    for (const {id} of setups) {
      if (id !== this.setup && this.request(id,192)) break;
    }
  }

  request(setup, resolution) {
    const entry = this.entry(setup);
    if (entry.requests.has(resolution)) return true;
    if (entry.empty || entry.errors.has(resolution) || this.viewport.hasVolume(setup,resolution) ||
        (entry.timeline && (!this.viewport.canRenderVolume || entry.noVolume)) ||
        (resolution === 384 && entry.coarseOnly)) return false;
    const controller = new AbortController();
    entry.requests.set(resolution,controller);
    void this.load(entry,setup,resolution,controller);
    return true;
  }

  async load(entry, setup, resolution, controller) {
    const {signal} = controller;
    const rev = this.rev;
    let stage = 'simulation_manifest';
    try {
      if (resolution === 384) await this.idle();
      signal.throwIfAborted();
      const url = this.url(rev,setup,resolution);
      const result = await this.manifest(url,{rev,setup,timeline:!entry.timeline},signal);
      signal.throwIfAborted();
      if (result.empty) { entry.empty = true; return; }
      if (result.timeline) {
        entry.timeline = result.timeline;
        entry.timelineRev = rev;
        if (setup === this.setup) this.changed();
      }
      if (!this.viewport.canRenderVolume) return;
      if (!this.viewport.supportsVolume(result.volume.dims)) {
        if (resolution === 384) entry.coarseOnly = true;
        else entry.noVolume = true;
        return;
      }
      stage = 'simulation_volume';
      const decoded = await this.volume(new URL(result.volume.url,url).href,result.volume,signal);
      signal.throwIfAborted();
      stage = 'simulation_upload';
      const uploaded = await this.viewport.uploadVolume(setup,resolution,result.volume,decoded,signal,entry.timeline.ops);
      if (!uploaded && !signal.aborted) throw new Error('The GPU could not display the stock volume.');
    } catch (error) {
      if (!signal.aborted) {
        this.failure?.(stage,error,rev);
        entry.errors.set(resolution,{resolution,message:error.status === 404 ?
          'Simulation is unavailable on this server.' : error.message});
        if (error.status === 409) this.changed(error);
      }
    } finally {
      if (entry.requests.get(resolution) === controller) {
        entry.requests.delete(resolution);
        this.changed();
      }
    }
  }
}

async function fetchSimulation(url, format, signal) {
  let response;
  try {
    response = await fetch(url,{signal,cache:'no-store'});
  } catch (error) {
    if (signal.aborted) throw error;
    throw new Error(`Server not reachable at ${new URL(url).host}`);
  }
  if (!response.ok) {
    const text = await response.text();
    let message = text || response.statusText;
    let details;
    try {
      const payload = JSON.parse(text);
      message = payload.message || payload.error?.message || payload.error || message;
      details = payload.details;
    } catch { /* Keep a plain-text server error. */ }
    throw Object.assign(new Error(message),{status:response.status,details});
  }
  if (response.status === 204) return undefined;
  if (format === 'json' && response.status === 202) {
    const text = await response.text();
    return text ? JSON.parse(text) : undefined;
  }
  return response[format]();
}

async function fetchManifest(url, expected, signal) {
  let manifest;
  while (!manifest) {
    signal.throwIfAborted();
    try {
      manifest = await fetchSimulation(url,'json',signal);
    } catch (error) {
      if (error.status !== 425) throw error;
    }
    if (!manifest) await new Promise((resolve) => setTimeout(resolve,400));
  }
  if (manifest.rev !== expected.rev || manifest.setup !== expected.setup) {
    throw new Error('The simulation refers to a different revision or setup.');
  }
  if (manifest.programEmpty) return {empty:true};
  return {volume:manifest.volume,timeline:expected.timeline ? prepareTimeline(manifest) : undefined};
}

function listenForSimulationRequests(scope) {
  const requests = new Map();
  scope.addEventListener('message',async ({data:{id,kind,url,expected,metadata}}) => {
    if (kind === 'abort') {
      requests.get(id)?.abort();
      return;
    }
    const controller = new AbortController();
    const {signal} = controller;
    requests.set(id,controller);
    try {
      const value = kind === 'manifest' ? await fetchManifest(url,expected,signal) :
        decodeVolume(metadata,await fetchSimulation(url,'arrayBuffer',signal));
      if (signal.aborted) return;
      const arrays = kind === 'volume' ? Object.values(value) : Object.values(value.timeline || {});
      // Each of the three decoded wire planes can reference the same buffer.
      const transfer = [...new Set(arrays.filter(ArrayBuffer.isView).map((array) => array.buffer))];
      scope.postMessage({id,value},transfer);
    } catch (error) {
      if (!signal.aborted) scope.postMessage({id,error:{message:error.message,status:error.status,details:error.details}});
    } finally {
      requests.delete(id);
    }
  });
}

// The same static asset can be imported by the workbench and launched as the worker entry.
if (typeof WorkerGlobalScope !== 'undefined' && self instanceof WorkerGlobalScope) listenForSimulationRequests(self);
