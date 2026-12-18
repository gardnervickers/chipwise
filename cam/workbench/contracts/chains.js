// Topological previews for the chain editor. The server resolves the saved
// B-rep edge IDs again when it plans. Screen coordinates never join edges.
export function chainPath(edges, ids) {
  if (!ids.length) throw Error('Pick an edge to start the chain.');
  if (new Set(ids).size !== ids.length) throw Error('An edge can appear only once in a chain.');
  const lookup = new Map(edges.map(edge => [edge.id, edge]));
  const ends = new Map();
  for (const id of ids) {
    const vertices = lookup.get(id)?.vertices;
    if (!/^edge-(0|[1-9][0-9]*)$/.test(id) || vertices?.length !== 2 || vertices.some(v => !Number.isSafeInteger(v) || v < 0)) throw Error('An edge has no endpoints on this part.');
    for (const v of vertices) {
      if (!ends.has(v)) ends.set(v, []);
      ends.get(v).push(id);
    }
  }
  if ([...ends.values()].some(touching => touching.length > 2)) {
    throw Error('The pick branches. Start a separate chain for the other branch.');
  }
  const tips = [...ends].filter(([, touching]) => touching.length === 1).map(([v]) => v);
  const closed = !tips.length;
  if (!closed && tips.length !== 2) throw Error('Pick an edge connected to an end of this chain.');
  const startVertices = closed ? [...ends.keys()] : tips;
  let v = startVertices.reduce((first, next) => Math.min(first, next));
  const result = [], seen = new Set();
  while (seen.size < ids.length) {
    const id = ends.get(v)?.filter(id => !seen.has(id)).sort((a,b) => Number(a.slice(5))-Number(b.slice(5)))[0];
    if (!id) throw Error('Pick an edge connected to an end of this chain.');
    result.push(id);
    seen.add(id);
    const [a,b] = lookup.get(id).vertices;
    v = a === v ? b : a;
  }
  return {edges:result, closed, reversed:false};
}

// The connected rim through the clicked edge on the particular face under
// the cursor. A face may have several rims, including island outlines.
export function rimAt(edges, face, seed, wires) {
  if (face == null || !seed) throw Error('Pick a rim edge on the side of the face whose loop you want.');
  if (wires) {
    const matches = wires.filter(wire => wire.includes(seed.id));
    if (matches.length !== 1) throw Error('This edge does not identify one rim. Pick another edge on the loop.');
    const path = chainPath(edges, matches[0]);
    if (!path.closed) throw Error('This face rim does not form a closed loop.');
    return path;
  }
  const onFace = edges.filter(e => e.faces?.includes(face) && e.vertices?.length === 2);
  if (!onFace.some(e => e.id === seed.id)) throw Error('The edge does not belong to this face.');
  const at = new Map();
  for (const e of onFace) for (const v of e.vertices) {
    if (!at.has(v)) at.set(v, []);
    at.get(v).push(e);
  }
  const seen = new Set([seed.id]), queue = [seed];
  for (let i=0; i<queue.length; i++) {
    for (const v of queue[i].vertices) for (const e of at.get(v)) {
      if (!seen.has(e.id)) { seen.add(e.id); queue.push(e); }
    }
  }
  const path = chainPath(queue, [...seen]);
  if (!path.closed) throw Error('This rim is open. Pick connected edges individually.');
  return path;
}

// Both directed, inclusive routes from the seed edge to the end edge.
export function rimRanges(edges, first, end) {
  const start = edges.indexOf(first);
  if (start < 0) throw Error('The starting edge is missing from this rim.');
  const rim = [...edges.slice(start), ...edges.slice(0,start)];
  const i = rim.indexOf(end);
  if (i < 0) throw Error('Pick the last edge on the same rim as the first.');
  if (!i) return [[rim[0]]];
  return [rim.slice(0,i+1), [rim[0], ...rim.slice(i).reverse()]];
}

// The two end points of an open chain, where a line joining them closes it.
export function chainEnds(edges, chain) {
  const lookup = new Map(edges.map(edge => [edge.id,edge]));
  const count = new Map();
  for (const id of chain.edges) for (const v of lookup.get(id)?.vertices ?? []) count.set(v,(count.get(v) ?? 0)+1);
  const ends = [];
  for (const id of chain.edges) {
    const edge = lookup.get(id);
    edge?.vertices?.forEach((v,i) => { if (count.get(v) === 1) ends.push(i ? edge.points.at(-1) : edge.points[0]); });
  }
  return ends.length === 2 ? ends : null;
}

export function chainsFor(op) {
  return op.targets?.chains?.length ? op.targets.chains : op.resolvedTargets?.chains ?? [];
}

// How many of a saved chain's edges the current model lacks. Without the
// model's edge list nothing is known to be missing.
export function missingEdges(chain, known) {
  return known ? chain.edges.filter((id) => !known.has(id)).length : 0;
}

export function hasChainSource(targets) {
  return !!(targets?.features?.length || targets?.faces?.length || targets?.edges?.length || targets?.filter);
}

// A direction arrow on the first directed edge also distinguishes the two
// stock sides of an open area chain. Use the same numeric start vertex and
// edge ordering as the resolver, independent of pick order. An area loop has
// no travel direction or seam, so it draws as plain edges.
export function chainPreview(edges, chain, showLeft = false, directed = true, showCutterSide = false, toolAxis = [0,0,1]) {
  const labels = [];
  const lookup = new Map(edges.map(edge => [edge.id,edge]));
  const lines = chain.edges.map(id => lookup.get(id)?.points).filter(Boolean);
  let path;
  try { path = chainPath(edges,chain.edges); } catch { return {lines, labels}; }
  if (path.closed && !directed) return {lines, labels};
  for (const id of chain.waypoints ?? []) {
    const points = lookup.get(id)?.points;
    if (points?.length > 1) {
      const middle = Math.floor((points.length - 1) / 2);
      labels.push({at:points[middle].map((value, i) => (value + points[middle + 1][i]) / 2), text:'Waypoint'});
    }
  }
  const ends = new Map();
  for (const id of path.edges) for (const v of lookup.get(id).vertices) ends.set(v,(ends.get(v) ?? 0)+1);
  const tips = [...ends].filter(([,count]) => path.closed || count === 1).map(([v]) => v);
  let start = tips.reduce((a,b) => Math.min(a,b));
  if (chain.reversed && !path.closed) start = tips.find(v => v !== start);
  const first = lookup.get(chain.reversed ? path.edges.at(-1) : path.edges[0]);
  let points = first.points ?? [];
  if (first.vertices[0] !== start || (first.vertices[0] === first.vertices[1] && chain.reversed)) points = points.slice().reverse();
  if (points.length < 2) return {lines, labels};
  if (path.closed) labels.push({at:points[0],text:'Seam'});
  if (!path.closed) {
    const last = lookup.get(chain.reversed ? path.edges[0] : path.edges.at(-1));
    const finish = tips.find(v => v !== start);
    const tail = last.vertices[0] === finish ? last.points : last.points?.slice().reverse();
    for (const [extent,directed,text] of [[chain.startExtension,points,'Start'],[chain.endExtension,tail,'End']]) {
      if (!directed?.length) continue;
      const anchor = directed[0];
      if (!(extent > 0)) { labels.push({at:anchor,text}); continue; }
      const neighbour = directed.find(p => p.some((v,i) => v !== anchor[i]));
      if (!neighbour) continue;
      const delta = anchor.map((v,i) => v-neighbour[i]);
      const length = Math.hypot(...delta);
      const at = anchor.map((v,i) => v + extent*delta[i]/length);
      lines.push([anchor, at]);
      labels.push({at,text});
    }
  }
  const middle = Math.floor((points.length-1)/2);
  const a = points[middle], b = points[middle+1];
  const delta = b.map((value,i) => value-a[i]), len = Math.hypot(...delta);
  if (!len) return {lines, labels};
  const tangent = delta.map(d => d/len);
  const up = Math.abs(tangent[2]) < .9 ? [0,0,1] : [0,1,0];
  const side = [tangent[1]*up[2]-tangent[2]*up[1], tangent[2]*up[0]-tangent[0]*up[2], tangent[0]*up[1]-tangent[1]*up[0]];
  const tip = a.map((value,i) => value+delta[i]*.65);
  const size = Math.min(2, Math.max(.45,len*.3));
  const wing = sign => tip.map((value,i) => value-size*tangent[i]+sign*size*.45*side[i]);
  lines.push([wing(-1),tip,wing(1)]);
  const planarLength = Math.hypot(delta[0],delta[1]);
  if (showLeft && !path.closed && planarLength > 1e-9) {
    const distance = Math.max(2,2*size);
    const at = [tip[0]-distance*delta[1]/planarLength,tip[1]+distance*delta[0]/planarLength,tip[2]];
    lines.push([tip,at]);
    labels.push({at,text:'Stock side'});
  }
  if (showCutterSide && !path.closed && chain.side && chain.side !== 'on' && toolAxis) {
    // Left in the operation chart is Z × travel, expressed in the viewport's setup frame.
    const [x,y,z] = toolAxis;
    const left = [y*delta[2]-z*delta[1], z*delta[0]-x*delta[2], x*delta[1]-y*delta[0]];
    const across = Math.hypot(...left);
    if (across > 1e-9) {
      const distance = (chain.side === 'inside' !== Boolean(chain.flipSide) ? 1 : -1) * Math.max(2, 2 * size);
      const at = tip.map((value,i) => value + distance*left[i]/across);
      lines.push([tip, at]);
      labels.push({at,text:'Cutter side'});
    }
  } else if (showCutterSide && chain.flipSide && (path.closed || !chain.side)) {
    labels.push({at:tip,text:'Cutter side flipped'});
  }
  return {lines, labels};
}

// List compatible sets the current operation could reference. Missing and
// cyclic references are also checked by the backend on every resolution.
export function chainSources(job, receiver, kinds) {
  const operations = new Map(job.setups.flatMap(s => s.ops).map(op => [op.id,op]));
  return job.setups.flatMap((setup,index) => setup.ops.flatMap(op => {
    if (!op.targets?.chains?.length && !op.targets?.faceContours && !op.targets?.chainSource) return [];
    const set = chainsFor(op);
    if (!set.length || !set.every(c => kinds?.includes(c.closed ? 'closed' : 'open'))) return [];
    const visited = new Set([receiver.id]);
    for (let p = op; p; p = operations.get(p.targets?.chainSource)) {
      if (visited.has(p.id)) return [];
      visited.add(p.id);
    }
    return [{id:op.id, label:`Setup ${index+1} · ${op.name}`}];
  }));
}

export function overrideChains(targets, chains) {
  const next = {...targets, chains};
  delete next.chainSource;
  delete next.chainUses;
  if (!chains.length) delete next.chains;
  if (!chains.some(c => !c.closed)) delete next.openClosure;
  return next;
}
