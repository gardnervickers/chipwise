// What one pick does to the edge chain being drawn: the route a hovered edge
// would add, the edge a click would take away, or the route that closes the
// chain. Routes follow B-rep vertices only. A pick takes the least total
// edge length. Planar closure can also follow a face's complete trimming wire.
// Only edges drawn by finite samples of positive length are offered.
// A route never branches the chain, passes through one of its vertices or
// uses another chain's edges, and a loop forms only when the picked edge
// joins the two ends or Auto close is asked for.
import { chainPath } from '../../contracts/chains.js';
import { toWork } from '../../contracts/items.js';

export type ChainEdge = {id: string, faces?: readonly string[], vertices?: readonly number[], points?: readonly (readonly number[])[]};
export type Chain = {edges: string[], closed: boolean, reversed: boolean, waypoints?: string[]};
// `path` holds only the edges the pick adds, from the chain's end outward,
// or the one it removes.
export type EdgePick = {path: string[], chain: Chain | null, remove: boolean, pin?: 'add' | 'remove'};
export type Closure = {chain: Chain, rim: boolean};
type Face = {shape?: string, normal?: number[] | null, wires?: string[][]};

type Link = {id: string, n: number, a: number, b: number, length: number};
type Tree = {dist: Map<number, number>, hops: Map<number, number>, via: Map<number, Link>};
type Graph = {links: Map<string, Link>, at: Map<number, Link[]>, state?: {key: string, trees: Map<number, Tree>}};

// Lengths closer than this (mm) tie.
const EPS = 1e-6;
const graphs = new WeakMap<readonly ChainEdge[], Graph>();

// A short path can return along the opposite lip of a wall via two seams.
// Given a tool axis, prefer the complete trim of a plane normal to it.
// The operator can still take the shortest route when it differs. A wire
// must contain the whole draft and respect the same reservations as a pick.
export function closingChoices(edges: readonly ChainEdge[], current: Chain, reserved: readonly string[],
  faces: Iterable<Face>, axis?: readonly number[]): Closure[] {
  const shortest = planEdgePick(edges, current, reserved, null)?.chain;
  if (!shortest?.closed) return [];
  const fallback = {chain:shortest, rim:false};
  if (!axis) return [fallback];
  const graph = graphOf(edges);
  const before = travel(graph, shortest).filter(step => step.id === current.edges[0]);
  const rims = new Map<string, Closure>();
  for (const {shape, normal, wires} of faces) {
    if (shape !== 'plane' || !normal || !wires) continue;
    // A lower lip is just as level as an upper one.
    if (!axisNormal(normal, axis)) continue;
    for (const wire of wires) {
      if (!current.edges.every(id => wire.includes(id)) || wire.some(id => reserved.includes(id) || !drawn(graph.links.get(id)))) continue;
      let chain: Chain;
      try { chain = canonical(graph, wire, before); } catch { continue; }
      if (chain.closed) rims.set(chain.edges.join(), {chain:withWaypoints(chain, current.waypoints), rim:true});
    }
  }
  const choices = [...rims.values()].sort((a, b) => a.chain.edges.join().localeCompare(b.chain.edges.join()));
  if (!rims.has(shortest.edges.join())) choices.push(fallback);
  return choices;
}

// Start with a declared trimming wire through the picked edge. Face
// seams can share an edge, so accept only one distinct wire, even when
// another selection holds part of it. If there is no face trim, a connected
// component entirely at the picked height can supply a loop when it has no
// branches or ends.
export function planClosedContourPick(edges: readonly ChainEdge[], reserved: readonly string[], target: string,
  faces: Iterable<Face>, axis: readonly number[]): {plan: EdgePick} | {reason: 'ambiguous' | 'reserved' | 'open'} {
  const graph = graphOf(edges);
  const link = graph.links.get(target);
  if (!drawn(link)) return {reason:'open'};
  const levels = edges.find(edge => edge.id === target)!.points!.map(p => dot(p, axis));
  const height = levels[0];
  if (levels.some(z => Math.abs(z - height) > EPS)) return {reason:'open'};
  const candidates = new Map<string, Chain>();
  for (const {shape, normal, wires} of faces) {
    if (shape !== 'plane' || !normal || !axisNormal(normal, axis) || !wires) continue;
    for (const wire of wires) {
      if (!wire.includes(target) || wire.some(id => !graph.links.has(id))) continue;
      let chain: Chain;
      try { chain = canonical(graph, wire, null); } catch { continue; }
      if (chain.closed) candidates.set(chain.edges.join(), chain);
    }
  }
  if (candidates.size > 1) return {reason:'ambiguous'};
  let chain = candidates.values().next().value;
  if (!chain) {
    const points = new Map(edges.map(edge => [edge.id, edge.points]));
    const pending = [link];
    const component = new Set([target]);
    for (const current of pending) {
      for (const v of [current.a, current.b]) {
        for (const next of graph.at.get(v) ?? []) {
          if (component.has(next.id) || !points.get(next.id)!.every(p => Math.abs(dot(p, axis) - height) <= EPS)) continue;
          component.add(next.id);
          pending.push(next);
        }
      }
    }
    try { chain = canonical(graph, [...component], null); } catch { return {reason:'ambiguous'}; }
  }
  if (!chain?.closed || chain.edges.some(id => !drawn(graph.links.get(id)))) return {reason:'open'};
  if (chain.edges.some(id => reserved.includes(id))) return {reason:'reserved'};
  return {plan:{path:chain.edges, chain, remove:false}};
}

// A closed contour can move to another planar trimming wire through all
// its waypoints. Restrict candidates to the connected neighborhood of the
// current loop, so an edit cannot jump to a different feature.
export function planContourLoopPick(edges: readonly ChainEdge[], current: Chain, reserved: readonly string[],
  target: string, faces: Iterable<Face>, axis: readonly number[]): EdgePick | null {
  const graph = graphOf(edges);
  const pins = current.waypoints ?? [];
  const remove = pins.includes(target);
  const nextPins = remove ? pins.filter(id => id !== target) : [...pins, target];
  const previous = new Set(current.edges);
  const blocked = new Set(reserved);
  if (current.edges.some(id => !drawn(graph.links.get(id)))) return null;
  let order: Chain;
  try { order = chainPath(current.edges.map(id => edgeRecord(graph.links.get(id)!)), current.edges); } catch { return null; }
  const travelBefore = travel(graph, {...order, reversed:current.reversed});
  const candidates = [current.edges];
  for (const {shape, normal, wires} of faces) {
    if (shape === 'plane' && normal && axisNormal(normal, axis) && wires) candidates.push(...wires);
  }
  let best: {chain: Chain, cost: number, hops: number, route: string[]} | null = null;
  for (const wire of candidates) {
    if (!nextPins.every(id => wire.includes(id)) || !wire.some(id => previous.has(id))
      || wire.some(id => blocked.has(id) || !drawn(graph.links.get(id)))) continue;
    const sharedTravel = travelBefore.filter(step => wire.includes(step.id));
    let chain: Chain;
    try { chain = canonical(graph, wire, sharedTravel); } catch { continue; }
    if (!chain.closed) continue;
    const candidate = {chain, cost:wire.reduce((mm, id) => mm + graph.links.get(id)!.length, 0),
      hops:wire.length, route:chain.edges};
    if (!best || ahead(graph, candidate, best)) best = candidate;
  }
  if (!best) return null;
  const path = best.chain.edges.filter(id => !previous.has(id));
  return {path:path.length ? path : [target], chain:{...best.chain, waypoints:nextPins}, remove:false,
    pin:remove ? 'remove' : 'add'};
}

function axisNormal(normal: readonly number[], axis: readonly number[]) {
  const parallel = (sign: number) => Math.hypot(normal[0]-sign*axis[0], normal[1]-sign*axis[1], normal[2]-sign*axis[2]) <= EPS;
  return parallel(1) || parallel(-1);
}

type FloorFace = Face & {outerWireCount?: number, adjacent?: {face: string, angleDeg: number}[]};
type Vec = readonly number[];
const dot = (a: Vec, b: Vec) => a[0]*b[0] + a[1]*b[1] + a[2]*b[2];
const minus = (a: Vec, b: Vec) => [a[0]-b[0], a[1]-b[1], a[2]-b[2]];
const cross = (a: Vec, b: Vec) => [a[1]*b[2]-a[2]*b[1], a[2]*b[0]-a[0]*b[2], a[0]*b[1]-a[1]*b[0]];

// Feature samples are in setup coordinates, while the rotary line is in
// model coordinates. Restrict shortest paths to edges that can share a
// floor radius with every selected trim. The kernel still checks the
// resolved loops against their actual mean radius.
type RotarySetup = {frame?: {rotation?: number[][], originModel?: number[]}, rotaryAxis?: {point?: number[], direction?: number[]}};
const floorGraphs = new WeakMap<readonly ChainEdge[], {key:string, edges:ChainEdge[]}>();
export function floorEdges(edges: readonly ChainEdge[], selected: string[], setup: RotarySetup | undefined,
  tolerance: number | undefined): readonly ChainEdge[] {
  const {point, direction} = setup?.rotaryAxis ?? {};
  if (tolerance == null || !point || !direction) return edges;
  const origin = toWork(setup?.frame, point);
  const axis = toWork({rotation:setup?.frame?.rotation}, direction);
  const norm = Math.hypot(...axis);
  if (!(norm > 0) || !Number.isFinite(norm)) return edges;
  const key = JSON.stringify([origin, axis, tolerance, selected]);
  const cached = floorGraphs.get(edges);
  if (cached?.key === key) return cached.edges;
  const held = new Set(selected);
  let low = Infinity, high = -Infinity;
  const ranges = edges.map(edge => {
    let min = Infinity, max = -Infinity;
    for (const p of edge.points ?? []) {
      const r = Math.hypot(...cross(minus(p, origin), axis)) / norm;
      min = Math.min(min, r);
      max = Math.max(max, r);
    }
    if (held.has(edge.id)) {
      low = Math.min(low, min);
      high = Math.max(high, max);
    }
    return {min, max};
  });
  // Two points farther apart radially than twice the tolerance cannot
  // belong to one floor. Keep authored edges available for removal.
  const allowed = edges.filter(({id}, i) => held.has(id) ||
    Math.max(high, ranges[i].max) - Math.min(low, ranges[i].min) <= 2 * tolerance + EPS);
  floorGraphs.set(edges, {key, edges:allowed});
  return allowed;
}

// Split a floor's outer wire at its open lips. In positive winding the
// floor is on the left. A wall's outward normal points into the floor,
// whereas a drop points away, even when that face rises elsewhere.
// Curved walls have no single normal. Require an orthogonal cylinder
// trimmed entirely on one side of the floor. Never guess across a gap.
export function openWallRuns(edges: readonly ChainEdge[], faces: ReadonlyMap<string, FloorFace>,
  floorId: string, axis: Vec): (Chain & {side:'inside'})[] {
  const floor = faces.get(floorId);
  const wire = floor?.wires?.[0];
  if (floor?.shape !== 'plane' || !floor.normal || !axisNormal(floor.normal, axis) || dot(floor.normal, axis) <= 0
    || floor.outerWireCount !== 1 || !wire || wire.length < 2) return [];
  const graph = graphOf(edges);
  if (wire.some(id => !drawn(graph.links.get(id)))) return [];
  let loop: Chain;
  try { loop = canonical(graph, wire, null); } catch { return []; }
  if (!loop.closed) return [];
  const edgeOf = new Map(edges.map(edge => [edge.id, edge]));
  const origin = edgeOf.get(wire[0])!.points![0];
  const oriented = ({id, from}: Step) => {
    const edge = edgeOf.get(id)!;
    return edge.vertices![0] === from ? edge.points! : edge.points!.slice().reverse();
  };
  let area = 0;
  for (const step of travel(graph, loop)) {
    const points = oriented(step);
    for (let i = 1; i < points.length; ++i) {
      area += dot(axis, cross(minus(points[i-1], origin), minus(points[i], origin)));
    }
  }
  if (!Number.isFinite(area) || Math.abs(area) <= EPS * EPS) return [];
  const steps = travel(graph, {...loop, reversed:area < 0});
  const raised = new Set<string>();
  for (const step of steps) {
    const ids = edgeOf.get(step.id)!.faces;
    if (ids?.length !== 2 || !ids.includes(floorId)) return [];
    const other = ids.find(id => id !== floorId);
    const face = other && faces.get(other);
    if (!face) return [];
    if (face.shape === 'plane' && face.normal && Math.abs(dot(face.normal, axis)) <= EPS) {
      const points = oriented(step);
      const inward = dot(face.normal, cross(axis, minus(points.at(-1)!, points[0])));
      if (!Number.isFinite(inward) || Math.abs(inward) <= EPS) return [];
      if (inward > 0) raised.add(step.id);
    } else if (face.shape === 'cylinder' && face.wires && floor.adjacent?.some(a => a.face === other && a.angleDeg === 90)) {
      let above = false, below = false;
      for (const id of face.wires.flat()) {
        const points = edgeOf.get(id)?.points;
        if (!points?.length) return [];
        for (const point of points) {
          const height = dot(axis, minus(point, origin));
          if (!Number.isFinite(height)) return [];
          above ||= height > EPS;
          below ||= height < -EPS;
        }
      }
      if (above === below) return [];
      if (above) raised.add(step.id);
    } else return [];
  }
  const gap = steps.findIndex(step => !raised.has(step.id));
  if (gap < 0) return [];
  // Start just beyond an opening so a run crossing the wire seam stays whole.
  const runs: (Chain & {side:'inside'})[] = [];
  let run: Step[] = [];
  for (const step of [...steps.slice(gap+1), ...steps.slice(0, gap+1)]) {
    if (raised.has(step.id)) run.push(step);
    else if (run.length) {
      runs.push({...canonical(graph, run.map(s => s.id), run), side:'inside'});
      run = [];
    }
  }
  return runs;
}

// Selecting a run may extend a drafted path, while preserving the travel
// along its existing edges. The floor remains on the cutter side.
export function fitWallRun(edges: readonly ChainEdge[], run: Chain, current: Chain | null,
  reserved: ReadonlySet<string>): (Chain & {side:'inside' | 'outside'}) | null {
  if (run.edges.some(id => reserved.has(id))) return null;
  if (!current) return {...run, side:'inside'};
  if (current.closed || current.edges.some(id => !run.edges.includes(id))) return null;
  const graph = graphOf(edges);
  const before = travel(graph, current)[0];
  const after = travel(graph, run).find(step => step.id === before?.id);
  if (!after) return null;
  return before.from === after.from ? {...run, side:'inside'} : {...run, reversed:!run.reversed, side:'outside'};
}

// `target` null asks for Auto close. Null when the pick cannot apply.
export function planEdgePick(edges: readonly ChainEdge[], current: Chain | null, reserved: readonly string[], target: string | null,
  pinPicks = false): EdgePick | null {
  const graph = graphOf(edges);
  const ids = current?.edges ?? [];
  if (!ids.length) {
    const link = target == null ? undefined : graph.links.get(target);
    if (!drawn(link) || reserved.includes(link.id)) return null;
    const chain = canonical(graph, [link.id], null);
    return {path:[link.id], chain:withWaypoints(chain, pinPicks ? [link.id] : undefined), remove:false};
  }
  // Taking the last edge away needs nothing known about it.
  if (ids.length === 1 && target === ids[0]) return {path:[target], chain:null, remove:true};
  let order: Chain;
  try { order = chainPath(ids.map(id => graph.links.get(id) && edgeRecord(graph.links.get(id)!)).filter(Boolean), ids); } catch { return null; }
  const trip = travel(graph, {...order, reversed:current!.reversed});
  const waypoints = current?.waypoints ?? [];
  // Removal needs only topology, so an undrawable edge can always leave.
  if (target != null && ids.includes(target)) {
    const at = trip.findIndex(step => step.id === target);
    if (!order.closed && at !== 0 && at !== trip.length - 1) {
      if (!pinPicks) return null;
      const on = waypoints.includes(target);
      const pins = on ? waypoints.filter(id => id !== target) : [...waypoints, target];
      return {path:[target], chain:{...current!, waypoints:pins}, remove:false, pin:on ? 'remove' : 'add'};
    }
    let rest: Step[];
    if (order.closed) rest = [...trip.slice(at + 1), ...trip.slice(0, at)];
    else {
      // A clicked end releases its waypoint. Stop cutting back at the next pin.
      const fromEnd = at === 0 ? trip : trip.slice().reverse();
      const nextPin = pinPicks ? fromEnd.slice(1).findIndex(step => waypoints.includes(step.id)) : -1;
      const kept = fromEnd.slice(nextPin > 0 ? nextPin + 1 : 1);
      rest = at === 0 ? kept : kept.reverse();
    }
    const remaining = rest.map(step => step.id);
    const kept = new Set(remaining);
    return {path:ids.filter(id => !kept.has(id)), chain:withWaypoints(canonical(graph, remaining, rest), waypoints.filter(id => kept.has(id))), remove:true};
  }
  // A chain that cannot be drawn whole does not grow or close.
  if (order.closed || !ids.every(id => drawn(graph.links.get(id)))) return null;
  const start = trip[0].from, end = trip.at(-1)!.to;
  const trees = treesFor(graph, ids, reserved, start, end);
  let route: string[] | null;
  if (target == null) route = pathTo(trees.get(end)!, end, start);
  else {
    const link = graph.links.get(target);
    if (!drawn(link) || reserved.includes(target)) return null;
    route = bestRoute(graph, trees, ids, link, start, end);
  }
  if (!route?.length) return null;
  const next = [...ids, ...route];
  const pins = pinPicks && target !== null ? [...waypoints, target] : waypoints;
  try { return {path:route, chain:withWaypoints(canonical(graph, next, trip), pins), remove:false}; } catch { return null; }
}

function withWaypoints(chain: Chain, waypoints?: string[]): Chain {
  return waypoints?.length ? {...chain, waypoints} : chain;
}

// The cheapest route from either end that runs through the picked edge and
// leaves it at an unused vertex, or at the other end to close the chain.
function bestRoute(graph: Graph, trees: Map<number, Tree>, ids: string[], link: Link, start: number, end: number) {
  if (link.a === link.b) return null;
  const used = new Set(ids.flatMap(id => [graph.links.get(id)!.a, graph.links.get(id)!.b]));
  let best: {cost: number, hops: number, route: string[]} | null = null;
  for (const [tip, other] of [[end, start], [start, end]]) {
    const tree = trees.get(tip)!;
    for (const [entry, exit] of [[link.a, link.b], [link.b, link.a]]) {
      const reach = tree.dist.get(entry);
      if (reach == null || entry === other || (used.has(exit) && exit !== other)) continue;
      const before = pathTo(tree, tip, entry)!;
      if (exit === tip || before.some(id => { const l = graph.links.get(id)!; return l.a === exit || l.b === exit; })) continue;
      const candidate = {cost:reach + link.length, hops:before.length + 1, route:[...before, link.id]};
      if (!best || ahead(graph, candidate, best)) best = candidate;
    }
  }
  return best?.route ?? null;
}

function ahead(graph: Graph, x: {cost: number, hops: number, route: string[]}, y: typeof x) {
  if (Math.abs(x.cost - y.cost) > EPS) return x.cost < y.cost;
  if (x.hops !== y.hops) return x.hops < y.hops;
  for (let i = 0; i < x.route.length; i++) {
    const d = graph.links.get(x.route[i])!.n - graph.links.get(y.route[i])!.n;
    if (d) return d < 0;
  }
  return false;
}

// Shortest-path trees from both ends, cached while only the hovered edge
// changes. Each tree skips the chain's own edges and vertices, and reaches
// the other end without passing through it.
function treesFor(graph: Graph, ids: string[], reserved: readonly string[], start: number, end: number) {
  const key = `${ids.join()}|${reserved.join()}`;
  if (graph.state?.key !== key) {
    const blocked = new Set([...ids, ...reserved]);
    const used = new Set(ids.flatMap(id => [graph.links.get(id)!.a, graph.links.get(id)!.b]));
    graph.state = {key, trees:new Map([[start, grow(graph, start, end, blocked, used)], [end, grow(graph, end, start, blocked, used)]])};
  }
  return graph.state.trees;
}

function grow(graph: Graph, source: number, terminal: number, blocked: Set<string>, used: Set<number>): Tree {
  const dist = new Map([[source, 0]]), hops = new Map([[source, 0]]), via = new Map<number, Link>();
  const done = new Set<number>();
  const heap = new Heap();
  heap.push(0, 0, source);
  for (let top = heap.pop(); top; top = heap.pop()) {
    const [d, h, v] = top;
    if (done.has(v)) continue;
    done.add(v);
    if (v === terminal) continue;
    for (const link of graph.at.get(v) ?? []) {
      const w = link.a === v ? link.b : link.a;
      if (w === v || done.has(w) || blocked.has(link.id) || (used.has(w) && w !== terminal)) continue;
      const nd = d + link.length, nh = h + 1, cur = dist.get(w);
      const better = cur == null || nd < cur - EPS || (nd <= cur + EPS && (nh < hops.get(w)! || (nh === hops.get(w) && link.n < via.get(w)!.n)));
      if (!better) continue;
      dist.set(w, nd);
      hops.set(w, nh);
      via.set(w, link);
      heap.push(nd, nh, w);
    }
  }
  return {dist, hops, via};
}

// Edge IDs from the tree's source to `to`, or null when unreachable.
function pathTo(tree: Tree, source: number, to: number) {
  if (!tree.dist.has(to)) return null;
  const ids: string[] = [];
  for (let v = to; v !== source;) {
    const link = tree.via.get(v)!;
    ids.push(link.id);
    v = link.a === v ? link.b : link.a;
  }
  return ids.reverse();
}

type Step = {id: string, from: number, to: number};

// The chain's edges in travel order, each with the vertex it starts from,
// matching the resolver: from the lowest end (any vertex when closed) unless
// reversed.
function travel(graph: Graph, chain: Chain): Step[] {
  const count = new Map<number, number>();
  for (const id of chain.edges) for (const v of vertsOf(graph, id)) count.set(v, (count.get(v) ?? 0) + 1);
  let v = Math.min(...[...count].filter(([, n]) => chain.closed || n === 1).map(([w]) => w));
  const steps = chain.edges.map(id => {
    const [a, b] = vertsOf(graph, id), from = v;
    v = a === v ? b : a;
    return {id, from, to:v};
  });
  return chain.reversed ? steps.reverse().map(s => ({id:s.id, from:s.to, to:s.from})) : steps;
}

// The resolver's order for these edges, reversed when needed so the edges
// kept from `before` run the same way they did.
function canonical(graph: Graph, ids: string[], before: Step[] | null): Chain {
  const path = chainPath(ids.map(id => edgeRecord(graph.links.get(id)!)), ids);
  const kept = before?.find(s => s.from !== s.to);
  const forward = kept && travel(graph, path).find(s => s.id === kept.id);
  return {edges:path.edges, closed:path.closed, reversed:Boolean(forward && forward.from !== kept!.from)};
}

function vertsOf(graph: Graph, id: string) {
  const link = graph.links.get(id)!;
  return [link.a, link.b];
}

function edgeRecord(link: Link) {
  return {id:link.id, vertices:[link.a, link.b]};
}

// Edges that chainPath accepts, each with the length of its drawn polyline.
// An ID listed twice names no one edge and is left out. Only drawn edges
// join the routing graph, indexed by vertex in ID order; the rest keep their
// topology so a chain holding them can still give them up.
function graphOf(edges: readonly ChainEdge[]): Graph {
  let graph = graphs.get(edges);
  if (graph) return graph;
  graph = {links:new Map(), at:new Map()};
  const twice = new Set<string>();
  for (const edge of edges) {
    const [a, b] = edge.vertices ?? [];
    if (!/^edge-(0|[1-9][0-9]*)$/.test(edge.id) || edge.vertices?.length !== 2 || ![a, b].every(v => Number.isSafeInteger(v) && v >= 0)) continue;
    if (graph.links.has(edge.id)) twice.add(edge.id);
    graph.links.set(edge.id, {id:edge.id, n:Number(edge.id.slice(5)), a, b, length:drawnLength(edge.points)});
  }
  for (const id of twice) graph.links.delete(id);
  for (const link of graph.links.values()) {
    if (!(link.length > 0)) continue;
    for (const v of link.a === link.b ? [link.a] : [link.a, link.b]) {
      if (!graph.at.has(v)) graph.at.set(v, []);
      graph.at.get(v)!.push(link);
    }
  }
  for (const list of graph.at.values()) list.sort((x, y) => x.n - y.n);
  graphs.set(edges, graph);
  return graph;
}

// The length of a polyline of two or more finite 3D points, or NaN when the
// samples cannot draw the edge. A zero length draws nothing either.
function drawnLength(points: ChainEdge['points']) {
  if (!Array.isArray(points) || points.length < 2) return NaN;
  let length = 0;
  for (let i = 0; i < points.length; i++) {
    const p = points[i];
    if (!Array.isArray(p) || p.length !== 3 || !p.every(Number.isFinite)) return NaN;
    if (i) length += Math.hypot(p[0] - points[i - 1][0], p[1] - points[i - 1][1], p[2] - points[i - 1][2]);
  }
  return Number.isFinite(length) && length > 0 ? length : NaN;
}

function drawn(link: Link | undefined): link is Link {
  return !!link && link.length > 0;
}

// A binary min-heap of [distance, hops, vertex].
class Heap {
  items: [number, number, number][] = [];
  push(...item: [number, number, number]) {
    const items = this.items;
    items.push(item);
    for (let i = items.length - 1; i > 0;) {
      const p = (i - 1) >> 1;
      if (!less(items[i], items[p])) break;
      [items[i], items[p]] = [items[p], items[i]];
      i = p;
    }
  }
  pop() {
    const items = this.items, top = items[0], last = items.pop();
    if (items.length && last) {
      items[0] = last;
      for (let i = 0;;) {
        const l = 2 * i + 1, r = l + 1;
        let m = i;
        if (l < items.length && less(items[l], items[m])) m = l;
        if (r < items.length && less(items[r], items[m])) m = r;
        if (m === i) break;
        [items[i], items[m]] = [items[m], items[i]];
        i = m;
      }
    }
    return top;
  }
}

function less(x: [number, number, number], y: [number, number, number]) {
  return x[0] !== y[0] ? x[0] < y[0] : x[1] !== y[1] ? x[1] < y[1] : x[2] < y[2];
}
