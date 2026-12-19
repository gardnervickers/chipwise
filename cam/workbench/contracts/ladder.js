// The pick ladder: everything a click at one spot could mean, largest first.
// Faces climb from a recognized feature through the features that hold it,
// the tangent faces around it, to the single face. Edges go from their
// tangent chain to the single edge. Tab steps along the rungs the open
// toolpath takes; the hover tag names the current one.
//
// Built only from the feature list the server sends (faces with their
// neighbours and edge angles, recognized features, edges with their ends),
// so no kind id is named here.

import { accepts } from './features.js';

// Neighbouring faces meet tangent when their normals differ by less than this.
const TANGENT_DEG = 1;
// Edges continue a chain when their directions differ by less than this.
const CHAIN_DEG = 8;

export const RUNG_WORDS = {feature:'feature', parent:'whole feature', group:'tangent faces', sameSurface:'same surface', oneFace:'single face', chain:'tangent chain', oneEdge:'single edge'};

export class Ladder {
  constructor(manifest, features) {
    this.manifest = manifest;
    this.features = features ?? [];
    this.faceOf = new Map();
    this.owners = new Map();
    this.floorOwners = new Map();
    this.surfaces = new Map();
    this.edges = [];
    this.openings = [];
    for (const f of this.features) {
      const kind = manifest.feature(f.kind);
      if (kind.address === 'edges') { if (f.points?.length > 1) this.edges.push(f); continue; }
      if (kind.generic) {
        for (const face of f.faces ?? []) {
          this.faceOf.set(face, f);
          if (!f.surfaceKey) continue;
          if (!this.surfaces.has(f.surfaceKey)) this.surfaces.set(f.surfaceKey, []);
          this.surfaces.get(f.surfaceKey).push(face);
        }
        continue;
      }
      if (f.opening) this.openings.push(f);
      // A floor is also a useful handle in Pockets mode. Do not change
      // free selection, hole ownership or the feature's actual reference.
      for (const face of f.floorFaces ?? []) {
        if (!this.floorOwners.has(face)) this.floorOwners.set(face, []);
        this.floorOwners.get(face).push(f);
      }
      for (const face of f.faces ?? []) {
        if (!this.owners.has(face)) this.owners.set(face, []);
        this.owners.get(face).push(f);
      }
    }
    // A counterbore's floor is in no recognized feature: it is the ring
    // between two walls of one hole. A face of nothing that meets two faces
    // of the same hole stands for that hole, so a click on the floor picks
    // the counterbored hole (#346). A top face meets only the hole's mouth.
    for (const [face, single] of this.faceOf) {
      if (this.owners.has(face)) continue;
      const met = new Map();
      for (const n of single.adjacent ?? []) {
        for (const owner of this.owners.get(n.face) ?? []) {
          if (owner.dia == null) continue;
          if (!met.has(owner)) met.set(owner, new Set());
          met.get(owner).add(n.face);
        }
      }
      const holes = [...met].filter(([, faces]) => faces.size >= 2).map(([hole]) => hole);
      if (holes.length) this.owners.set(face, holes);
    }
    this.groups = new Map();
    this.chains = new Map();
  }

  // In Holes mode the visible opening belongs to the bore, even when the
  // ray hits its flat bottom, another body behind it or nothing at all.
  // Stop at the first solid and decline coincident, ambiguous openings.
  openingAt(ray, hit) {
    if (!ray) return null;
    const {origin, direction} = ray;
    const limit = hit ? dot(sub(hit, origin), direction) : Infinity;
    let best = null, nearest = Infinity;
    const eps = 1e-6;
    for (const f of this.openings) {
      const {center, axis, radius, exit} = f.opening;
      const along = dot(direction, axis);
      if (Math.abs(along) < 1e-8) continue;
      const mouth = along > 0 ? center : exit;
      if (!mouth) continue;
      const to = sub(mouth, origin);
      const t = dot(to, axis) / along;
      if (t < 0 || t > limit + eps || t > nearest + eps) continue;
      const offset = to.map((x, i) => x - t * direction[i]);
      if (dot(offset, offset) > radius * radius) continue;
      best = Math.abs(t - nearest) <= eps ? null : f;
      nearest = Math.min(t, nearest);
    }
    return best;
  }

  // Explicit surface picking starts on the actual face, even when a
  // recognized feature happens to own exactly the same set of faces.
  // Wider targets are deliberate Tab alternatives. Never trim a group
  // down to the subset that would be eligible.
  faceChoices(id, eligible) {
    const face = this.faceOf.get(id);
    if (!face) return [];
    const choices = [{rung:'oneFace', faces:face.faces}];
    const add = (rung, ids) => {
      if (!ids || ids.length < 2 || !ids.every(f => eligible(this.faceOf.get(f)))) return;
      const members = new Set(ids);
      if (!choices.some(c => c.faces.length === members.size && c.faces.every(f => members.has(f)))) {
        choices.push({rung, faces:ids});
      }
    };
    add('group', this.group(id)?.faces);
    add('sameSurface', this.surfaces.get(face.surfaceKey));
    return choices;
  }

  // Every rung at a face and, near an edge, at that edge; largest first.
  rungs(face, edge, opening = null, pockets = false) {
    const out = [];
    const sizes = new Set();
    const add = (rung, feature) => {
      const key = `${feature.faces?.slice().sort().join()}|${feature.edges?.join() ?? (feature.points ? feature.id : '')}`;
      if (sizes.has(key)) return;
      sizes.add(key);
      out.push({rung, feature});
    };
    if (opening) add('feature', opening);
    if (face) {
      if (pockets) for (const floor of this.floorOwners.get(face) ?? []) add('feature', floor);
      const owners = (this.owners.get(face) ?? []).slice().sort((a, b) => a.faces.length - b.faces.length);
      owners.forEach((f, i) => add(i ? 'parent' : 'feature', f));
      const single = this.faceOf.get(face);
      const same = this.surfaces.get(single?.surfaceKey);
      if (same?.length > 1) add('sameSurface', {id:`surface:${same[0]}`, kind:single.kind, name:single.name, faces:same, synthetic:true});
      const group = this.group(face);
      if (group) add('group', group);
      if (single) add('oneFace', single);
    }
    if (edge) {
      const chain = this.chain(edge);
      if (chain) add('chain', chain);
      add('oneEdge', edge);
    }
    return out;
  }

  // The rungs a toolpath of this kind takes, and the one a click starts on.
  // A kind that aims at surfaces rather than recognized features starts at
  // the tangent faces; one whose picks are already single faces starts there.
  options(rungs, kind, targets, takes = (feature) => accepts(this.manifest, kind, feature)) {
    const spec = kind && this.manifest.kind(kind)?.schema?.targets;
    // Tangent faces bend, so only a kind that takes curved surfaces takes them.
    const bends = !spec || (spec.faces ?? []).some((f) => /surface/i.test(f));
    // A feature of one face stands for that face on the ladder. A kind that
    // takes faces but not the feature takes the face itself.
    const asFace = (r) => {
      const single = r.feature.faces?.length === 1 && this.faceOf.get(r.feature.faces[0]);
      return kind && single && !takes(r.feature) ? {rung:'oneFace', feature:single} : r;
    };
    const taken = kind ? rungs.map(asFace).filter((r) => takes(r.feature) &&
      (!['group', 'sameSurface'].includes(r.rung) || bends)) : rungs;
    if (!taken.length) return {rungs:taken, start:-1};
    // Surface toolpaths take the face clicked, as Fusion does; Tab reaches
    // the tangent faces round it.
    const surfaces = spec && !(spec.featureKinds ?? []).some((k) => k !== 'any') && spec.faces?.length;
    const singles = targets?.faces?.length && !targets.features?.length &&
      targets.faces.every((id) => !this.group(id) || !this.group(id).faces.every((f) => targets.faces.includes(f)));
    const prefer = singles || surfaces ? 'oneFace' : null;
    const at = prefer ? taken.findIndex((r) => r.rung === prefer) : -1;
    return {rungs:taken, start:at >= 0 ? at : 0};
  }

  // The faces joined to this one without a crease, when there are others.
  group(face) {
    if (this.groups.has(face)) return this.groups.get(face);
    const seen = new Set([face]);
    const queue = [face];
    while (queue.length) {
      const id = queue.pop();
      for (const n of this.faceOf.get(id)?.adjacent ?? []) {
        if (typeof n.angleDeg !== 'number' || n.angleDeg > TANGENT_DEG || seen.has(n.face) || !this.faceOf.has(n.face)) continue;
        seen.add(n.face);
        queue.push(n.face);
      }
    }
    const faces = [...seen].sort(byNumber);
    const group = faces.length > 1 ? {id:`tangent:${faces[0]}`, kind:this.faceOf.get(face).kind, name:'Region', faces, count:faces.length, synthetic:true} : null;
    for (const id of faces) this.groups.set(id, group);
    return group;
  }

  // The edges that run on from this one without a corner, when there are others.
  chain(edge) {
    if (this.chains.has(edge.id)) return this.chains.get(edge.id);
    const ends = (e) => [e.points[0], e.points.at(-1)];
    // Outward direction at an end. A curve comes as chords, and its end
    // chord leans in by half a chord's turn, so with three points the
    // tangent is read off the parabola through them, unless the chords are
    // too uneven for that to beat the end chord. Points a hair from the end
    // (closing chords of a few microns) say nothing about direction.
    const dir = (e, end) => {
      const all = end ? e.points : e.points.slice().reverse();
      const tip = all.at(-1), near = Math.max(.05, (e.size ?? 0)*.02);
      const p = [...all.slice(0, -1).filter((q) => Math.hypot(...sub(tip, q)) > near), tip];
      const [c, a, b] = [p.at(-3), p.at(-2), p.at(-1)];
      const chord = unit(sub(b, a));
      if (!c) return chord;
      const curve = unit(b.map((v, i) => 3*v - 4*a[i] + c[i]));
      return angle(chord, curve) < 20 ? curve : chord;
    };
    const key = (p) => p.map((v) => Math.round(v*1e3)).join();
    const at = new Map();
    for (const e of this.edges) for (const [i, p] of ends(e).entries()) {
      const k = key(p);
      if (!at.has(k)) at.set(k, []);
      at.get(k).push([e, i === 1]);
    }
    const seen = new Set([edge.id]);
    const members = [edge];
    const queue = [edge];
    while (queue.length) {
      const e = queue.pop();
      for (const [i, p] of ends(e).entries()) {
        const out = dir(e, i === 1);
        for (const [next, nextEnd] of at.get(key(p)) ?? []) {
          if (seen.has(next.id)) continue;
          // Leaving this edge along `out` should enter the next one smoothly.
          const into = dir(next, nextEnd).map((v) => -v);
          if (angle(out, into) > CHAIN_DEG) continue;
          seen.add(next.id);
          members.push(next);
          queue.push(next);
        }
      }
    }
    const length = members.reduce((sum, e) => sum + (e.size ?? 0), 0);
    const chain = members.length > 1 ? {
      id:`chain:${edge.id}`, kind:edge.kind, name:`Tangent chain, ${members.length} edges`, size:Math.round(length*100)/100,
      edges:members.map((e) => e.id).sort(byNumber), faces:[...new Set(members.flatMap((e) => e.faces ?? []))],
      points:members.flatMap((e) => e.points), synthetic:true,
    } : null;
    for (const e of members) this.chains.set(e.id, chain);
    return chain;
  }

  projectedEdges(project, x, y, radius, face = null) {
    const near = [];
    for (const e of this.edges) {
      if (face && !e.faces?.includes(face)) continue;
      const pts = e.points.map(project);
      let best = null;
      for (let i = 1; i < pts.length; i++) {
        if (pts[i].behind || pts[i-1].behind) continue;
        const d = segmentDistance(x, y, pts[i-1], pts[i]);
        if (d <= radius && (!best || d < best.d)) best = {edge:e, d, i};
      }
      if (best) near.push(best);
    }
    near.sort((a, b) => a.d - b.d);
    return near;
  }

  // Let a deliberate Tab pick through a visible rim to its lower lip.
  // Compare the two nearest projected points (not just their distances
  // to the cursor), so unrelated edges across a gap don't enter the list.
  edgeStack(project, x, y, radius, seen) {
    const near = this.projectedEdges(project, x, y, radius);
    const closest = ({edge, i}) => {
      const a = edge.points[i-1], b = edge.points[i];
      const pa = project(a), pb = project(b);
      const screen = segmentParam(x, y, pa, pb);
      return {x:pa.x + screen*(pb.x-pa.x), y:pa.y + screen*(pb.y-pa.y),
        point:pointBetween(a, b, edgeParam(screen, pa, pb))};
    };
    const first = near.find(item => seen(closest(item).point));
    if (!first) return [];
    const hit = closest(first);
    const stack = [first.edge];
    for (const item of near) {
      if (item === first) continue;
      const p = closest(item);
      if (Math.hypot(p.x-hit.x, p.y-hit.y) <= 2) stack.push(item.edge);
    }
    return stack;
  }

  // The edge nearest a screen point, within `radius` pixels. With `seen`
  // (whether a setup-frame point is in sight), the nearest edge in sight
  // wins, whatever face the cursor is over: a rim seen edge-on belongs to
  // the face beside it as much as the one under the cursor. Without it,
  // only edges of the face under the cursor count, which keeps hidden edges
  // out; with no face under the cursor any edge can be the silhouette.
  nearestEdge(project, x, y, face, radius, seen = null, prefer = null) {
    const near = this.projectedEdges(project, x, y, radius, seen ? null : face);
    if (!seen && !prefer) return near[0]?.edge ?? null;
    let first = null;
    for (const {edge, i} of near) {
      if (seen) {
        const a = edge.points[i-1], b = edge.points[i];
        const pa = project(a), pb = project(b);
        const screen = segmentParam(x, y, pa, pb);
        if (!seen(pointBetween(a, b, edgeParam(screen, pa, pb)))) continue;
      }
      first ??= edge;
      if (!prefer || prefer(edge, first)) return edge;
    }
    // Keep the nearest visible refusal when nothing eligible is within reach.
    return first;
  }

  // The edges round a pick's outside: for a closed edge chain, its own
  // edges; for faces, the closed loop of edges that border them, the widest
  // one where there are several (holes inside a face border it too).
  outline(feature) {
    if (!feature) return null;
    const own = feature.edges ?? (feature.points ? [feature.id] : null);
    if (own) return closedLoops(own.map((id) => this.edges.find((e) => e.id === id)).filter(Boolean))[0]?.ids ?? null;
    const faces = new Set(feature.faces ?? []);
    if (!faces.size) return null;
    const border = this.edges.filter((e) => (e.faces ?? []).filter((f) => faces.has(f)).length === 1);
    const loops = closedLoops(border);
    loops.sort((a, b) => area(b.box) - area(a.box));
    return loops[0]?.ids ?? null;
  }

  // A boundary needs one authored loop. STEP knows a single face's outer
  // trim even when setup XY sees that face edge-on.
  boundaryLoop(feature) {
    const own = feature?.edges ?? (feature?.points ? [feature.id] : null);
    const faces = new Set(feature?.faces ?? []);
    const face = faces.size === 1 ? this.faceOf.get([...faces][0]) : null;
    const ids = own ?? (face?.outerWireCount === 1 ? face.wires?.[0] : null);
    const border = ids
      ? this.edges.filter((edge) => ids.includes(edge.id))
      : this.edges.filter((edge) => (edge.faces ?? []).filter((id) => faces.has(id)).length === 1);
    if (ids && border.length !== ids.length) return null;
    const loops = closedLoops(border);
    return loops.length === 1 && loops[0].ids.length === border.length ? loops[0].ids : null;
  }

  // The model references for a picked envelope. The planner measures
  // their extent in the operation chart.
  envelopeEdges(feature) {
    if (feature?.edges?.length) return feature.edges;
    if (feature?.points) return [feature.id];
    const faces = new Set(feature?.faces ?? []);
    return this.edges.filter((e) => (e.faces ?? []).some((f) => faces.has(f))).map((edge) => edge.id);
  }

  // Setup-view extents used for chain labels and classification.
  box(feature) {
    const ids = this.outline(feature);
    const faces = new Set(feature?.faces ?? []);
    const edges = ids ? ids.map((id) => this.edges.find((e) => e.id === id)) : this.edges.filter((e) => (e.faces ?? []).some((f) => faces.has(f)));
    const points = edges.filter(Boolean).flatMap((edge) => edge.points);
    if (!points.length) return null;
    const box = boxOf(points);
    return box.maxX - box.minX > 1e-6 && box.maxY - box.minY > 1e-6 ? box : null;
  }

  // A name for a picked loop: the feature or tangent faces it runs round.
  loopName(ids) {
    const key = [...ids].sort().join();
    this.names ??= new Map();
    if (!this.names.has(key)) this.names.set(key, this.findLoop(key));
    return this.names.get(key);
  }

  findLoop(key) {
    for (const f of this.features) {
      const kind = this.manifest.feature(f.kind);
      if (kind.address === 'edges') continue;
      const candidates = kind.generic ? [this.group(f.faces?.[0]), f] : [f];
      for (const c of candidates) if (c && this.outline(c)?.slice().sort().join() === key) return c;
    }
    return null;
  }

  // Ways to grow what a toolpath cuts from its latest pick, for holes only:
  // every other hole of the same size, and those of them that start at the
  // same height. Nothing else grows by matching.
  grow(kind, targets, pick) {
    if (!pick || !Number.isFinite(pick.dia) || pick.dia <= 0) return [];
    const cut = new Set([...targets.features ?? [], ...targets.edges ?? [], ...targets.faces ?? []]);
    const takes = (f) => !kind || accepts(this.manifest, kind, f);
    const kindOf = this.manifest.feature(pick.kind);
    if (kindOf.generic) return [];
    const {dimensions} = kindOf;
    const label = (f) => dimensions.replace(/\{(\w+)\}/g, (_, k) => f[k] ?? '');
    // The label may also contain depth or start height. These belong to
    // each hole, and changing the displayed dimensions must not change a pick.
    const like = this.features.filter((f) => f.kind === pick.kind && f.id !== pick.id && !cut.has(f.id) &&
      f.dia === pick.dia && takes(f));
    if (!like.length) return [];
    const dims = label(pick).split(' · ')[0];
    const level = like.filter((f) => f.z != null && pick.z != null && Math.abs(f.z - pick.z) < 1e-3);
    const name = (n) => `${kindOf.label.toLowerCase()}${n > 1 ? 's' : ''}`;
    const offers = [{features:like, text:`+ ${like.length} more ${dims ? `${dims} ` : ''}${name(like.length)}`}];
    if (level.length && level.length < like.length) offers.push({features:level, text:`+ ${level.length} at this start height`});
    return offers;
  }
}

// Edges joined end to end by their B-rep vertices into closed loops, each
// with its plan-view box. Edges that branch or dangle close no loop.
function closedLoops(edges) {
  const at = new Map();
  for (const e of edges) for (const v of e.vertices ?? []) {
    if (!at.has(v)) at.set(v, []);
    at.get(v).push(e);
  }
  const seen = new Set();
  const loops = [];
  for (const start of edges) {
    if (seen.has(start.id) || (start.vertices ?? []).length !== 2) continue;
    const members = [];
    const queue = [start];
    seen.add(start.id);
    let closed = true;
    while (queue.length) {
      const e = queue.pop();
      members.push(e);
      for (const v of e.vertices) {
        const next = at.get(v) ?? [];
        if (next.length !== 2) closed = false;
        for (const n of next) if (!seen.has(n.id)) { seen.add(n.id); queue.push(n); }
      }
    }
    // A single edge closes on itself when both its ends are one vertex.
    if (members.length === 1 && start.vertices[0] !== start.vertices[1]) closed = false;
    if (closed) loops.push({ids:members.map((e) => e.id).sort(byNumber), box:boxOf(members.flatMap((e) => e.points))});
  }
  return loops;
}

function boxOf(points) {
  const xs = points.map((p) => p[0]), ys = points.map((p) => p[1]);
  return {minX:Math.min(...xs), maxX:Math.max(...xs), minY:Math.min(...ys), maxY:Math.max(...ys)};
}

const area = (b) => (b.maxX - b.minX) * (b.maxY - b.minY);

function byNumber(a, b) { return Number(String(a).replace(/\D+/g, '')) - Number(String(b).replace(/\D+/g, '')); }
function sub(a, b) { return a.map((v, i) => v - b[i]); }
function dot(a, b) { return a[0]*b[0] + a[1]*b[1] + a[2]*b[2]; }
function unit(v) { const n = Math.hypot(...v) || 1; return v.map((x) => x / n); }
function angle(a, b) { return Math.acos(Math.max(-1, Math.min(1, a.reduce((s, v, i) => s + v*b[i], 0)))) * 180 / Math.PI; }

// The point of an edge nearest a screen position, and how far along the
// edge it is (0 at its first end, 1 at its last). `points` are the edge's
// points and `seen` their screen positions, as {x, y, behind, clipW?}.
export function nearestOnEdge(points, seen, x, y) {
  const lengths = points.slice(1).map((p, i) => Math.hypot(...p.map((v, k) => v - points[i][k])));
  const total = lengths.reduce((sum, length) => sum + length, 0);
  let best = null;
  let before = 0;
  for (let i = 1; i < points.length; i++) {
    const [a, b] = [seen[i-1], seen[i]];
    const length = lengths[i-1];
    if (!a.behind && !b.behind) {
      const screen = segmentParam(x, y, a, b);
      const d = Math.hypot(a.x + screen*(b.x-a.x) - x, a.y + screen*(b.y-a.y) - y);
      if (!best || d < best.d) {
        const t = edgeParam(screen, a, b);
        best = {d, point:pointBetween(points[i-1], points[i], t), at:total ? (before + t * length) / total : 0};
      }
    }
    before += length;
  }
  return best && {point:best.point, at:best.at};
}

const pointBetween = (a, b, t) => a.map((v, k) => v + (b[k] - v)*t);

// Undo perspective division: the two screen weights must first be divided
// by their endpoints' clip-space W, then normalized. An affine projection
// and callers supplying plain screen points use the screen fraction as-is.
function edgeParam(screen, a, b) {
  const wa = a.clipW, wb = b.clipW;
  if (wa === wb || !(Number.isFinite(wa) && wa > 0 && Number.isFinite(wb) && wb > 0)) return screen;
  const right = screen / wb;
  return right / ((1-screen) / wa + right);
}

function segmentParam(x, y, a, b) {
  const dx = b.x - a.x, dy = b.y - a.y;
  const len = dx*dx + dy*dy;
  return len ? Math.max(0, Math.min(1, ((x - a.x)*dx + (y - a.y)*dy) / len)) : 0;
}

function segmentDistance(x, y, a, b) {
  const t = segmentParam(x, y, a, b);
  return Math.hypot(x - (a.x + t*(b.x - a.x)), y - (a.y + t*(b.y - a.y)));
}

// An edge's direction across the setup's XY plane, in degrees between -90
// and 90 (a row runs either way along it), from its longest straight run.
// None for an edge that runs straight up.
export function edgeAngle(points = []) {
  let dx = 0, dy = 0;
  for (let i = 1; i < points.length; i++) {
    const [x, y] = [points[i][0] - points[i - 1][0], points[i][1] - points[i - 1][1]];
    if (Math.hypot(x, y) > Math.hypot(dx, dy)) [dx, dy] = [x, y];
  }
  if (Math.hypot(dx, dy) < 1e-6) return null;
  let angle = Math.atan2(dy, dx) * 180 / Math.PI;
  if (angle > 90) angle -= 180;
  if (angle <= -90) angle += 180;
  return Math.round(angle * 100) / 100 + 0;
}

// A face's slope from a normal in the setup frame: 0° lies flat, 90° stands
// upright.
// A chamfer's width across its edge, as Fusion's chamfer width: how far
// the sloped face reaches sideways, along the level part of its normal.
// A face that is level or upright is no chamfer.
export function chamferWidth([x, y, z], vertices) {
  const level = Math.hypot(x, y);
  if (level < 1e-3 || Math.abs(z) < 1e-3 || !vertices.length) return null;
  const along = vertices.map(([px, py]) => (px * x + py * y) / level);
  return Math.round((Math.max(...along) - Math.min(...along)) * 1000) / 1000;
}

export function faceSlope([x, y, z]) {
  const length = Math.hypot(x, y, z);
  if (!length) return null;
  return Math.round(Math.acos(Math.min(1, Math.abs(z) / length)) * 180 / Math.PI * 10) / 10 + 0;
}
