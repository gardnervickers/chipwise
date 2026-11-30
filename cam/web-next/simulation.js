const clamp = (value, min, max) => Math.min(max, Math.max(min, value));
const subtract = (a, b) => a.map((value, i) => value - b[i]);
const dot = (a, b) => a[0]*b[0] + a[1]*b[1] + a[2]*b[2];
const cross = (a, b) => [a[1]*b[2]-a[2]*b[1], a[2]*b[0]-a[0]*b[2], a[0]*b[1]-a[1]*b[0]];
const lerp = (a, b, t) => a.map((value, i) => value + (b[i] - value)*t);
const positive = (...rates) => rates.find((rate) => Number.isFinite(rate) && rate > 0);

export const stockResolutions = { playback:48, finish:256 };
const checkpointBytes = 16*1024*1024;

export function prepareMove(move, rate) {
  const delta = subtract(move.xyz, move.from);
  let length = Math.hypot(...delta);
  let curve;
  if (move.arc) {
    const { center, normal, sweep } = move.arc;
    const offset = subtract(move.from, center);
    const startHeight = dot(offset, normal);
    const origin = center.map((value, i) => value + startHeight*normal[i]);
    const radial = subtract(move.from, origin);
    const tangent = cross(normal, radial);
    const rise = dot(delta, normal);
    length = Math.hypot(Math.hypot(...radial)*sweep, rise);
    curve = { origin, radial, tangent, normal, rise, sweep };
  }
  return { ...move, curve, rate, length, duration:length*60/rate };
}

export function positionAt(move, fraction) {
  if (fraction <= 0) return move.from;
  if (fraction >= 1) return move.xyz;
  if (!move.curve) return lerp(move.from, move.xyz, fraction);
  const { origin, radial, tangent, normal, rise, sweep } = move.curve;
  const cos = Math.cos(sweep*fraction), sin = Math.sin(sweep*fraction);
  return origin.map((value, i) => value + radial[i]*cos + tangent[i]*sin + normal[i]*rise*fraction);
}

export function buildTimeline(paths, ops, tools, machine, profile) {
  const rapid = positive(profile?.rapid, machine?.rapid, profile?.maxFeed, machine?.maxFeed, 5000);
  const opsById = new Map(ops.map((op) => [op.id,op]));
  const toolsById = new Map(tools.map((tool) => [tool.id,tool]));
  const moves = [], displayToMotion = [], opTimes = new Map();
  let time = 0;
  for (const [colorIndex, path] of paths.entries()) {
    const op = opsById.get(path.id);
    const feed = positive(op?.params?.feed?.value, 600);
    const plunge = positive(op?.params?.plunge?.value, feed);
    const toolAxis = path.toolAxis || [0,0,1];
    const start = time;
    for (const motion of path.motions || path.moves) {
      // Native null means rapid travel, including un-fed links and retracts.
      // Preview paths that omit the field inherit the operation's rates.
      const rate = positive(motion.feed,
        motion.feed === null || motion.kind === 'rapid' ? rapid : motion.kind === 'plunge' ? plunge : feed);
      const tool = toolsById.get(motion.tool) || toolsById.get(op?.toolId);
      const move = prepareMove({ ...motion, tool, toolAxis, colorIndex, displayStart:displayToMotion.length }, rate);
      move.start = time;
      move.end = time += move.duration;
      for (let i = 0; i < (move.segments ?? 1); i++) displayToMotion.push(moves.length);
      moves.push(move);
    }
    opTimes.set(path.id, time - start);
  }
  return { moves, total:time, displayToMotion, opTimes };
}

export function atTime({ moves, total }, time) {
  if (!moves.length) return { index:0, fraction:0, time:0 };
  time = clamp(time, 0, total);
  if (time === 0) return { index:0, fraction:0, time };
  if (time === total) return { index:moves.length-1, fraction:1, time };
  let lo = 0, hi = moves.length-1;
  while (lo < hi) {
    const middle = (lo + hi) >>> 1;
    if (moves[middle].end < time) lo = middle + 1;
    else hi = middle;
  }
  const move = moves[lo];
  const fraction = time === move.end ? 1 : clamp((time - move.start)/move.duration, 0, 1);
  return { index:lo, fraction, time };
}

export function cutterProfile(tool) {
  const radius = positive(tool?.diameter, 6)/2;
  const corner = tool?.kind === 'ball' ? radius :
    tool?.kind === 'bullnose' ? Math.min(radius, positive(tool.cornerRadius, tool.corner_radius) ?? 0) : 0;
  return { radius, corner };
}

function cutterHeight(distance, flat, corner) {
  const offset = Math.max(0, distance - flat);
  return offset ? corner - Math.sqrt(Math.max(0, corner*corner - offset*offset)) : 0;
}

export class Heightfield {
  constructor(min, max, resolution = stockResolutions.playback) {
    this.min = min;
    this.max = max;
    const width = max[0]-min[0], height = max[1]-min[1];
    this.columns = Math.max(1, Math.ceil(width/Math.max(width,height)*resolution));
    this.rows = Math.max(1, Math.ceil(height/Math.max(width,height)*resolution));
    this.dx = width/this.columns;
    this.dy = height/this.rows;
    this.x = Float64Array.from({ length:this.columns }, (_, i) => min[0] + (i+.5)*this.dx);
    this.y = Float64Array.from({ length:this.rows }, (_, i) => min[1] + (i+.5)*this.dy);
    this.heights = new Float64Array(this.rows*this.columns).fill(max[2]);
    // Store the lower surface as a height measured from the opposite side.
    this.underside = new Float64Array(this.heights.length).fill(-min[2]);
    this.operations = new Int32Array(this.heights.length).fill(-1);
    this.dirty = new Set();
  }

  restore(checkpoint) {
    for (let i = 0; i < this.heights.length; i++) {
      const z = checkpoint?.heights[i] ?? this.max[2];
      const lower = checkpoint?.underside[i] ?? -this.min[2];
      const op = checkpoint?.operations[i] ?? -1;
      if (z === this.heights[i] && lower === this.underside[i] && op === this.operations[i]) continue;
      this.heights[i] = z;
      this.underside[i] = lower;
      this.operations[i] = op;
      this.dirty.add(i);
    }
  }

  sweep(a, b, { radius, corner }, op, axis = 1) {
    const [ax,ay] = a, [bx,by] = b;
    const az = a[2]*axis, bz = b[2]*axis;
    const surface = axis > 0 ? this.heights : this.underside;
    const opposite = axis > 0 ? this.underside : this.heights;
    const low = Math.min(az,bz);
    if (low >= (axis > 0 ? this.max[2] : -this.min[2])) return;
    const col0 = Math.max(0, Math.ceil((Math.min(ax,bx)-radius-this.x[0])/this.dx));
    const col1 = Math.min(this.columns-1, Math.floor((Math.max(ax,bx)+radius-this.x[0])/this.dx));
    const row0 = Math.max(0, Math.ceil((Math.min(ay,by)-radius-this.y[0])/this.dy));
    const row1 = Math.min(this.rows-1, Math.floor((Math.max(ay,by)+radius-this.y[0])/this.dy));
    const dx = bx-ax, dy = by-ay, dz = bz-az;
    const length = Math.hypot(dx,dy), ux = length ? dx/length : 0, uy = length ? dy/length : 0;
    const radiusSq = radius*radius, flat = radius-corner;

    for (let row = row0; row <= row1; row++) {
      for (let col = col0; col <= col1; col++) {
        const i = row*this.columns+col;
        const old = surface[i];
        if (old <= -opposite[i] || low >= old) continue;
        const x = this.x[col]-ax, y = this.y[row]-ay;
        let z;
        if (!length) {
          const distanceSq = x*x + y*y;
          if (distanceSq > radiusSq) continue;
          z = low + cutterHeight(Math.sqrt(distanceSq),flat,corner);
        } else {
          const projection = x*ux + y*uy;
          const perpendicular = x*uy - y*ux;
          const acrossSq = perpendicular*perpendicular;
          if (acrossSq > radiusSq) continue;
          const reach = Math.sqrt(radiusSq - acrossSq);
          const lo = Math.max(-projection, -reach);
          const hi = Math.min(length-projection, reach);
          if (lo > hi) continue;

          const grade = dz/length;
          const heightAt = (u) => az + (projection+u)*grade +
            cutterHeight(Math.sqrt(acrossSq+u*u),flat,corner);
          if (!corner) {
            z = heightAt(dz >= 0 ? lo : hi);
          } else if (!dz) {
            z = heightAt(clamp(0,lo,hi));
          } else if (!flat) {
            // The ball's lower surface and linear Z give a closed-form minimum.
            z = heightAt(clamp(-reach*(dz/Math.hypot(length,dz)),lo,hi));
          } else {
            // The height is convex along the sweep, including the flat centre.
            let left = lo, right = hi;
            for (let pass = 0; pass < 24; pass++) {
              const third = (right-left)/3;
              if (heightAt(left+third) < heightAt(right-third)) right -= third;
              else left += third;
            }
            z = Math.min(heightAt(lo), heightAt(hi), heightAt((left+right)/2));
          }
        }
        z = Math.max(-opposite[i], z);
        if (z >= old) continue;
        surface[i] = z;
        this.operations[i] = op;
        this.dirty.add(i);
      }
    }
  }
}

export class StockPlayback {
  constructor(field, moves, checkpointInterval = 128) {
    this.field = field;
    this.moves = moves;
    this.profiles = moves.map(({tool}) => cutterProfile(tool));
    const bytes = field.heights.byteLength + field.underside.byteLength + field.operations.byteLength;
    const checkpointLimit = Math.max(1,Math.floor(checkpointBytes/bytes));
    this.interval = Math.max(checkpointInterval,Math.ceil(moves.length/checkpointLimit));
    const chordTolerance = .1*Math.min(field.dx,field.dy);
    this.chords = moves.map(({curve,segments}) => {
      if (!curve) return 1;
      const radius = Math.hypot(...curve.radial);
      if (radius <= chordTolerance) return segments ?? 1;
      const angle = 2*Math.acos(1-chordTolerance/radius);
      return Math.max(segments ?? 1,Math.ceil(Math.abs(curve.sweep)/angle));
    });
    this.checkpoints = new Map();
    this.index = 0;
    this.fraction = 0;
  }

  advance(target, budget = 256, deadline = Infinity) {
    const completed = target.index + Number(target.fraction === 1);
    const remaining = target.fraction === 1 ? 0 : target.fraction;
    const backwards = completed < this.index || (completed === this.index && remaining < this.fraction);
    let boundary = backwards ? 0 : this.index;
    for (const index of this.checkpoints.keys()) {
      if (index > boundary && index <= completed) boundary = index;
    }
    if (backwards || boundary > this.index) {
      this.field.restore(this.checkpoints.get(boundary));
      this.index = boundary;
      this.fraction = 0;
    }

    // The stock follows fixed arc chords so pausing or changing the playback rate
    // does not change which material is removed at the same program position.
    for (let i = 0; i < budget && (i === 0 || performance.now() < deadline); i++) {
      if (this.index > target.index) return target;
      const end = this.index === target.index ? target.fraction : 1;
      if (this.fraction >= end) return target;
      const move = this.moves[this.index];
      let next = end;
      if (move.kind !== 'rapid' && Math.abs(move.toolAxis[2]) > .9999) {
        const parts = this.chords[this.index];
        // Round only the chord lookup so a completed chord cannot repeat
        // due to division followed by multiplication.
        const part = Math.floor(this.fraction*parts + 1e-9);
        next = Math.min(end, (part+1)/parts);
        const a = positionAt(move,part/parts), b = positionAt(move,(part+1)/parts);
        const from = this.fraction*parts-part, to = next*parts-part;
        this.field.sweep(from > 0 ? lerp(a,b,from) : a,to < 1 ? lerp(a,b,to) : b,
          this.profiles[this.index],move.colorIndex,Math.sign(move.toolAxis[2]));
      }
      this.fraction = next;
      if (next === 1) {
        this.index++;
        this.fraction = 0;
        if (this.index % this.interval === 0 && !this.checkpoints.has(this.index)) {
          this.checkpoints.set(this.index, {
            heights:this.field.heights.slice(), underside:this.field.underside.slice(),
            operations:this.field.operations.slice(),
          });
        }
      }
    }

    if (this.index > target.index || (this.index === target.index && this.fraction === target.fraction)) return target;
    const move = this.moves[this.index];
    return { index:this.index, fraction:this.fraction, time:move.start + move.duration*this.fraction };
  }
}
