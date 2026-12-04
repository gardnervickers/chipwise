// The pick ladder: everything a click at one spot could mean, largest first.
// Faces climb from a recognized feature through the features that hold it,
// the tangent faces around it, to the single face. Edges go from their
// tangent chain to the single edge. Tab steps along the rungs the open
// toolpath takes; the hover tag names the current one.
//
// Built only from the feature list the server sends (faces with their
// neighbours and edge angles, recognized features, edges with their ends),
// so no kind id is named here.

import { accepts } from './proposals.js';

// Neighbouring faces meet tangent when their normals differ by less than this.
const TANGENT_DEG = 1;
// Edges continue a chain when their directions differ by less than this.
const CHAIN_DEG = 3;

export const RUNG_WORDS = {feature:'feature', parent:'whole feature', group:'tangent faces', oneFace:'single face', chain:'tangent chain', oneEdge:'single edge'};

export class Ladder {
  constructor(manifest, features) {
    this.manifest = manifest;
    this.features = features ?? [];
    this.faceOf = new Map();
    this.owners = new Map();
    this.edges = [];
    for (const f of this.features) {
      const kind = manifest.feature(f.kind);
      if (kind.address === 'edges') { if (f.points?.length > 1) this.edges.push(f); continue; }
      if (kind.generic) { for (const face of f.faces ?? []) this.faceOf.set(face, f); continue; }
      for (const face of f.faces ?? []) {
        if (!this.owners.has(face)) this.owners.set(face, []);
        this.owners.get(face).push(f);
      }
    }
    this.groups = new Map();
    this.chains = new Map();
  }

  // Every rung at a face and, near an edge, at that edge; largest first.
  rungs(face, edge) {
    const out = [];
    const sizes = new Set();
    const add = (rung, feature) => {
      const key = `${feature.faces?.slice().sort().join()}|${feature.edges?.join() ?? (feature.points ? feature.id : '')}`;
      if (sizes.has(key)) return;
      sizes.add(key);
      out.push({rung, feature});
    };
    if (face) {
      const owners = (this.owners.get(face) ?? []).slice().sort((a, b) => a.faces.length - b.faces.length);
      owners.forEach((f, i) => add(i ? 'parent' : 'feature', f));
      const group = this.group(face);
      if (group) add('group', group);
      const single = this.faceOf.get(face);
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
  options(rungs, kind, targets) {
    const spec = kind && this.manifest.kind(kind)?.schema?.targets;
    // Tangent faces bend, so only a kind that takes curved surfaces takes them.
    const bends = !spec || (spec.faces ?? []).some((f) => /surface/i.test(f));
    const taken = kind ? rungs.filter((r) => accepts(this.manifest, kind, r.feature) && (r.rung !== 'group' || bends)) : rungs;
    if (!taken.length) return {rungs:taken, start:-1};
    const surfaces = spec && !(spec.featureKinds ?? []).some((k) => k !== 'any') && spec.faces?.length;
    const singles = targets?.faces?.length && !targets.features?.length &&
      targets.faces.every((id) => !this.group(id) || !this.group(id).faces.every((f) => targets.faces.includes(f)));
    const prefer = singles ? 'oneFace' : surfaces ? 'group' : null;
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
    const group = faces.length > 1 ? {id:`tangent:${faces[0]}`, kind:this.faceOf.get(face).kind, name:'Tangent faces', faces, count:faces.length, synthetic:true} : null;
    for (const id of faces) this.groups.set(id, group);
    return group;
  }

  // The edges that run on from this one without a corner, when there are others.
  chain(edge) {
    if (this.chains.has(edge.id)) return this.chains.get(edge.id);
    const ends = (e) => [e.points[0], e.points.at(-1)];
    const dir = (e, end) => {
      const p = e.points;
      const [a, b] = end ? [p.at(-2), p.at(-1)] : [p[1], p[0]];
      return unit(sub(b, a));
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

  // The edge nearest a screen point, within `radius` pixels. Only edges of
  // the face under the cursor count, which keeps hidden edges out; with no
  // face under the cursor any edge can be the silhouette.
  nearestEdge(project, x, y, face, radius) {
    let best = null;
    for (const e of this.edges) {
      if (face && !e.faces?.includes(face)) continue;
      const pts = e.points.map(project);
      for (let i = 1; i < pts.length; i++) {
        if (pts[i].behind || pts[i-1].behind) continue;
        const d = segmentDistance(x, y, pts[i-1], pts[i]);
        if (d <= radius && (!best || d < best.d)) best = {edge:e, d};
      }
    }
    return best?.edge ?? null;
  }

  // At most one quiet way to grow what a toolpath cuts from its latest pick:
  // more features the same size, or the rest of a face's tangent faces.
  grow(kind, targets, pick) {
    if (!pick) return null;
    const cut = new Set([...targets.features ?? [], ...targets.edges ?? [], ...targets.faces ?? []]);
    const takes = (f) => !kind || accepts(this.manifest, kind, f);
    const kindOf = this.manifest.feature(pick.kind);
    if (!kindOf.generic) {
      const {dimensions} = kindOf;
      const label = (f) => dimensions.replace(/\{(\w+)\}/g, (_, k) => f[k] ?? '');
      const like = this.features.filter((f) => f.kind === pick.kind && f.id !== pick.id && !cut.has(f.id) &&
        label(f) === label(pick) && takes(f));
      if (!like.length) return null;
      const dims = label(pick).split(' · ')[0];
      const name = kindOf.label.toLowerCase();
      return {features:like, text:`+ ${like.length} more ${dims ? `${dims} ` : ''}${name}${like.length > 1 ? 's' : ''}`};
    }
    if (kindOf.address === 'faces') {
      const group = this.group(pick.faces?.[0]);
      const rest = group?.faces.filter((f) => !cut.has(f)) ?? [];
      const spec = kind && this.manifest.kind(kind)?.schema?.targets;
      if (!rest.length || !takes(group) || spec && !(spec.faces ?? []).some((f) => /surface/i.test(f))) return null;
      return {features:[{...group, faces:rest}], text:`+ ${rest.length} tangent face${rest.length > 1 ? 's' : ''}`};
    }
    if (kindOf.address === 'edges') {
      const chain = this.chain(pick);
      const rest = chain?.edges.filter((e) => !cut.has(e)) ?? [];
      if (!rest.length || !takes(chain)) return null;
      return {features:[{...chain, edges:rest}], text:`+ ${rest.length} edge${rest.length > 1 ? 's' : ''} of its tangent chain`};
    }
    return null;
  }
}

function byNumber(a, b) { return Number(String(a).replace(/\D+/g, '')) - Number(String(b).replace(/\D+/g, '')); }
function sub(a, b) { return a.map((v, i) => v - b[i]); }
function unit(v) { const n = Math.hypot(...v) || 1; return v.map((x) => x / n); }
function angle(a, b) { return Math.acos(Math.max(-1, Math.min(1, a.reduce((s, v, i) => s + v*b[i], 0)))) * 180 / Math.PI; }

function segmentDistance(x, y, a, b) {
  const dx = b.x - a.x, dy = b.y - a.y;
  const len = dx*dx + dy*dy;
  const t = len ? Math.max(0, Math.min(1, ((x - a.x)*dx + (y - a.y)*dy) / len)) : 0;
  return Math.hypot(x - (a.x + t*dx), y - (a.y + t*dy));
}
