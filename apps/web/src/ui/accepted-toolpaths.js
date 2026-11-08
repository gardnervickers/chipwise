// Accepted toolpath layer: draws the geometry decoded from an accepted result's posted LinuxCNC NC
// (packages/browser-compute/toolpath-geometry.js) into a THREE Group the viewport owns. It creates
// no renderer, scene or camera, imports nothing (the caller passes THREE), never reads the project
// or compute, and never recomputes paths. The decoder output is already in model millimetres, so
// coordinates are copied exactly and no transform is applied; the caller's group must have an
// identity world matrix.
//
// Posted G0 is a rapid. Posted G1/G2/G3 are feed moves, which do not say whether a move cut, linked
// or plunged. Segments are drawn independently, never joined, and gaps the decoder left (unencoded
// start poses) stay gaps. Unknown operation attribution stays unknown.

export const BASIS = "accepted-restricted-linuxcnc-nc";
export const UNKNOWN_INDEX = 0xffffffff;
export const MOVE_CODES = Object.freeze({ RAPID: 0, FEED_LINE: 1, FEED_ARC_CW: 2, FEED_ARC_CCW: 3 });
export const MOVE_LABELS = Object.freeze(["Posted G0 rapid", "Posted G1 feed line", "Posted G2 feed arc (CW, sampled)", "Posted G3 feed arc (CCW, sampled)"]);
const ATTRIBUTION = ["explicit-source-ranges-one-block-per-motion", "unavailable-post-lowering"];
const EXPLICIT = ATTRIBUTION[0];
const MAX_SEGMENTS = 250000;
const BOUNDS_EPS = 1e-6;
const STYLE = { feed: 0x1d4f91, rapid: 0xc77d14, highlight: 0x2f5bff, stale: 0x9aa1aa, staleHighlight: 0x5c6b7a };
const RAPID_OPACITY = 0.8, DIM = 0.35, STALE_OPACITY = 0.5;

const isObj = (v) => v !== null && typeof v === "object";
const nonNegative = (v) => typeof v === "number" && Number.isFinite(v) && v >= 0;
const index = (v, length) => Number.isSafeInteger(v) && v >= 0 && v < length;
const vec3 = (v) => Array.isArray(v) && v.length === 3 && v.every((x) => typeof x === "number" && Number.isFinite(x));

function deepFreeze(value) {
  if (isObj(value) && !Object.isFrozen(value)) {
    Object.freeze(value);
    for (const key of Object.keys(value)) deepFreeze(value[key]);
  }
  return value;
}

// ---- validation ------------------------------------------------------------------------------

/** Every check install() makes, without creating anything. Returns { ok, reasons }. */
export function validateAcceptedToolpathGeometry(g) {
  const reasons = checkShape(g);
  if (!reasons.length) checkSegments(g, reasons);
  return { ok: reasons.length === 0, reasons };
}

function checkShape(g) {
  const r = [];
  if (!isObj(g)) return ["No geometry object"];
  if (g.basis !== BASIS) r.push(`Unsupported basis ${JSON.stringify(g.basis)}`);
  if (g.coordinateSpace !== "model-mm") r.push(`Unsupported coordinate space ${JSON.stringify(g.coordinateSpace)}`);
  if (!isObj(g.stamp)) r.push("No generation stamp");
  if (!isObj(g.source)) r.push("No source provenance");
  if (g.sourceMoveKindsAvailable !== false) r.push("Source move kinds are declared available; this layer only labels posted rapid/feed moves");
  if (!(g.generationStatus === null || typeof g.generationStatus === "string")) r.push("generationStatus is not a string or null");
  if (typeof g.exportEligible !== "boolean" || typeof g.diagnosticOnly !== "boolean") r.push("exportEligible/diagnosticOnly are not booleans");
  else if (g.diagnosticOnly !== (g.generationStatus !== "complete" || !g.exportEligible)) r.push("diagnosticOnly disagrees with generationStatus and exportEligible");
  for (const key of ["maxSampleChordErrorMm", "maxAnalyticEndpointGapMm", "maxEndpointRoundingMm"]) if (!nonNegative(g[key])) r.push(`${key} is not a finite non-negative number`);
  for (const key of ["operations", "tools", "motions", "programs", "frames", "omissions", "limitations"]) if (!Array.isArray(g[key])) r.push(`${key} is not an array`);
  if (r.length) return r;
  if (!g.programs.length) r.push("No posted program: a witness without a program is not a path");
  if (g.frames.length !== g.programs.length) r.push("frames do not match programs one to one");
  if (!g.frames.every((f) => isObj(f) && Array.isArray(f.rotation) && f.rotation.length === 3 && f.rotation.every(vec3) && vec3(f.originModel))) r.push("A captured model frame is malformed");
  if (!g.limitations.every((l) => typeof l === "string")) r.push("limitations are not strings");
  if (!(g.positions instanceof Float32Array)) r.push("positions is not a Float32Array");
  else if (g.positions.length % 6 !== 0) r.push("positions length is not 6 scalars per segment");
  else {
    const n = g.positions.length / 6;
    if (n > MAX_SEGMENTS) r.push(`More than ${MAX_SEGMENTS} segments`);
    for (const key of ["operationIndices", "toolIndices", "motionIndices"]) {
      if (!(g[key] instanceof Uint32Array)) r.push(`${key} is not a Uint32Array`);
      else if (g[key].length !== n) r.push(`${key} length differs from the segment count`);
    }
    if (!(g.moveCodes instanceof Uint8Array)) r.push("moveCodes is not a Uint8Array");
    else if (g.moveCodes.length !== n) r.push("moveCodes length differs from the segment count");
    if (n === 0 && g.bounds !== null) r.push("bounds given for a geometry without segments");
    if (n > 0 && !(isObj(g.bounds) && vec3(g.bounds.min) && vec3(g.bounds.max) && [0, 1, 2].every((a) => g.bounds.min[a] <= g.bounds.max[a]))) r.push("bounds are missing or malformed");
  }
  return r;
}

function checkSegments(g, r) {
  const n = g.moveCodes.length;
  const { positions, operationIndices, toolIndices, motionIndices, moveCodes, motions, programs, operations, tools } = g;
  if (n) {
    const { min, max } = g.bounds;
    for (let i = 0; i < positions.length; i++) {
      const v = positions[i], a = i % 3;
      if (!Number.isFinite(v)) { r.push(`Coordinate ${i} is not finite`); return; }
      if (v < min[a] - BOUNDS_EPS || v > max[a] + BOUNDS_EPS) { r.push(`Coordinate ${i} lies outside the declared bounds`); return; }
    }
  }
  if (!operations.every((o) => isObj(o) && typeof o.id === "string")) { r.push("An operation has no id"); return; }
  if (!tools.every((t) => isObj(t) && typeof t.id === "string")) { r.push("A tool has no id"); return; }
  let next = 0;
  for (const [p, prog] of programs.entries()) {
    if (!isObj(prog) || typeof prog.setupId !== "string" || !ATTRIBUTION.includes(prog.operationAttribution)) { r.push(`Program ${p} has no setup or a not recognised operationAttribution`); return; }
    if (!Number.isSafeInteger(prog.segmentStart) || !Number.isSafeInteger(prog.segmentCount) || prog.segmentCount < 0 || prog.segmentStart !== next) { r.push(`Program ${p} segment range is not contiguous`); return; }
    next += prog.segmentCount;
  }
  if (next !== n) { r.push("Program segment ranges do not cover every segment"); return; }
  const ids = new Set();
  let total = 0;
  for (const [m, mo] of motions.entries()) {
    if (!isObj(mo) || typeof mo.id !== "string" || ids.has(mo.id)) { r.push(`Motion ${m} has no unique id`); return; }
    ids.add(mo.id);
    const prog = programs[mo.programIndex];
    if (!index(mo.programIndex, programs.length) || !/^G[0-3]$/.test(mo.code) || typeof mo.toolId !== "string"
        || !Number.isSafeInteger(mo.segmentStart) || !Number.isSafeInteger(mo.segmentCount) || mo.segmentCount < 0
        || mo.segmentStart < prog.segmentStart || mo.segmentStart + mo.segmentCount > prog.segmentStart + prog.segmentCount) { r.push(`Motion ${m} has a malformed program, code, tool or segment range`); return; }
    if (!(mo.operationId === null || typeof mo.operationId === "string")) { r.push(`Motion ${m} operationId is malformed`); return; }
    total += mo.segmentCount;
  }
  if (total !== n) { r.push("Motion segment ranges do not cover every segment exactly once"); return; }
  for (let i = 0; i < n; i++) {
    const code = moveCodes[i], m = motionIndices[i], t = toolIndices[i], op = operationIndices[i];
    if (code > 3) { r.push(`Segment ${i} has unsupported move code ${code}`); return; }
    const mo = motions[m];
    if (!mo || i < mo.segmentStart || i >= mo.segmentStart + mo.segmentCount) { r.push(`Segment ${i} lies outside its motion's range`); return; }
    if (Number(mo.code[1]) !== code) { r.push(`Segment ${i} move code differs from its motion ${mo.code}`); return; }
    if (!index(t, tools.length) || tools[t].id !== mo.toolId) { r.push(`Segment ${i} tool differs from its motion`); return; }
    if (op === UNKNOWN_INDEX) {
      if (mo.operationId !== null) { r.push(`Segment ${i} is unattributed but its motion names an operation`); return; }
    } else if (programs[mo.programIndex].operationAttribution !== EXPLICIT) { r.push(`Segment ${i} names an operation in a program without explicit attribution`); return; }
    else if (!index(op, operations.length) || operations[op].id !== mo.operationId) { r.push(`Segment ${i} operation differs from its motion`); return; }
  }
}

// ---- layer -----------------------------------------------------------------------------------

function identityWorld(group) {
  group.updateWorldMatrix?.(true, false);
  const e = group.matrixWorld?.elements;
  return !!e && e.length === 16 && Array.prototype.every.call(e, (v, i) => Math.abs(v - (i % 5 === 0 ? 1 : 0)) <= 1e-12);
}

export function createAcceptedToolpathLayer({ THREE, group, onChange = () => {}, style = {} } = {}) {
  if (!THREE || typeof THREE.BufferGeometry !== "function" || typeof THREE.LineSegments !== "function") throw new TypeError("createAcceptedToolpathLayer needs the THREE namespace");
  if (!group || typeof group.add !== "function" || typeof group.remove !== "function") throw new TypeError("createAcceptedToolpathLayer needs the caller's THREE Group");
  const colors = { ...STYLE, ...style };
  const display = { visible: true, rapids: true, feeds: true, opacity: 0.95 };
  let cur = null;
  let disposed = false;

  function line(positions, material, name, move) {
    const geometry = new THREE.BufferGeometry();
    const attr = positions instanceof Float32Array ? new THREE.BufferAttribute(positions, 3) : positions;
    geometry.setAttribute("position", attr);
    const obj = new THREE.LineSegments(geometry, material);
    obj.name = name;
    obj.matrixAutoUpdate = false;
    obj.userData = { acceptedToolpaths: true, move };
    return obj;
  }

  // One base and one highlight object per move class, so at most four children for any path.
  function build(g) {
    const n = g.moveCodes.length;
    let rapids = 0;
    for (let i = 0; i < n; i++) if (g.moveCodes[i] === 0) rapids++;
    const feeds = n - rapids;
    const rapidBefore = new Uint32Array(n + 1);
    const cls = { rapid: { count: rapids, pos: new Float32Array(rapids * 6), global: new Uint32Array(rapids) },
      feed: { count: feeds, pos: new Float32Array(feeds * 6), global: new Uint32Array(feeds) } };
    const dist = new Float32Array(rapids * 2);
    let r = 0, f = 0;
    for (let i = 0; i < n; i++) {
      rapidBefore[i] = r;
      const seg = g.positions.subarray(6 * i, 6 * i + 6);
      if (g.moveCodes[i] === 0) {
        cls.rapid.pos.set(seg, 6 * r);
        cls.rapid.global[r] = i;
        dist[2 * r + 1] = Math.hypot(seg[3] - seg[0], seg[4] - seg[1], seg[5] - seg[2]);
        r++;
      } else {
        cls.feed.pos.set(seg, 6 * f);
        cls.feed.global[f] = i;
        f++;
      }
    }
    rapidBefore[n] = r;
    const objects = [];
    try {
      for (const move of ["rapid", "feed"]) {
        const c = cls[move];
        if (!c.count) continue;
        const material = move === "rapid"
          ? new THREE.LineDashedMaterial({ color: colors.rapid, dashSize: 1.5, gapSize: 1.0, transparent: true, opacity: display.opacity })
          : new THREE.LineBasicMaterial({ color: colors.feed, transparent: true, opacity: display.opacity });
        c.base = line(c.pos, material, `accepted-toolpaths:${move}`, move);
        objects.push(c.base);
        if (move === "rapid") c.base.geometry.setAttribute("lineDistance", new THREE.BufferAttribute(dist, 1));
        // The highlight shares the base positions and draws a sub-range on top.
        c.hi = line(c.base.geometry.getAttribute("position"), new THREE.LineBasicMaterial({ color: colors.highlight, transparent: true, opacity: 1, depthTest: false }), `accepted-toolpaths:${move}-highlight`, move);
        c.hi.renderOrder = 3;
        c.hi.visible = false;
        objects.push(c.hi);
      }
    } catch (error) {
      for (const o of objects) { o.geometry.dispose(); o.material.dispose(); }
      throw error;
    }
    return { cls, rapidBefore, objects, n };
  }

  function capture(g, built) {
    const programs = structuredClone(g.programs);
    const motions = structuredClone(g.motions);
    const operations = structuredClone(g.operations);
    const counts = { segments: built.n, rapid: built.cls.rapid.count, feed: built.cls.feed.count, motions: motions.length,
      programs: programs.length, omissions: g.omissions.length, explicitPrograms: programs.filter((p) => p.operationAttribution === EXPLICIT).length };
    const info = deepFreeze({ basis: g.basis, coordinateSpace: g.coordinateSpace, stamp: structuredClone(g.stamp), source: structuredClone(g.source),
      generationStatus: g.generationStatus, exportEligible: g.exportEligible, diagnosticOnly: g.diagnosticOnly, stale: false,
      sourceMoveKindsAvailable: false, frames: structuredClone(g.frames), programs, omissions: structuredClone(g.omissions),
      limitations: [...g.limitations], bounds: g.bounds ? { min: [...g.bounds.min], max: [...g.bounds.max] } : null,
      maxSampleChordErrorMm: g.maxSampleChordErrorMm, maxAnalyticEndpointGapMm: g.maxAnalyticEndpointGapMm, maxEndpointRoundingMm: g.maxEndpointRoundingMm, counts });
    // Operation ranges in posted order; highlightable only where every segment is contiguous.
    const opRanges = new Map();
    const opIdx = g.operationIndices;
    for (let i = 0; i < built.n; i++) {
      if (opIdx[i] === UNKNOWN_INDEX) continue;
      const id = operations[opIdx[i]].id, e = opRanges.get(id);
      if (e) { e.end = i + 1; e.count++; } else opRanges.set(id, { start: i, end: i + 1, count: 1 });
    }
    return { info, motions: deepFreeze(motions), operations: deepFreeze(operations), opRanges,
      motionById: new Map(motions.map((m, i) => [m.id, i])), motionIndices: g.motionIndices.slice(), moveCodes: g.moveCodes.slice() };
  }

  // Segments shown for a class when the first `reveal` posted segments are revealed.
  const shownIn = (move, reveal) => {
    const before = cur.rapidBefore[reveal];
    return move === "rapid" ? before : reveal - before;
  };
  const classOn = (move) => display.visible && (move === "rapid" ? display.rapids : display.feeds);

  function apply() {
    if (!cur) return;
    const reveal = cur.reveal ?? cur.n;
    const stale = cur.info.stale;
    // The highlight is clipped to the revealed segments [0, reveal), like the base lines, so a
    // selection never shows segments the timeline has not reached yet.
    const h = cur.highlight;
    const hEnd = h ? Math.min(h.end, reveal) : 0, hStart = h ? Math.min(h.start, hEnd) : 0;
    const hi = {};
    for (const move of ["rapid", "feed"]) {
      const a = shownIn(move, hStart), b = shownIn(move, hEnd);
      hi[move] = { a, b, shown: !!cur.cls[move].base && classOn(move) && b > a };
    }
    const dim = hi.rapid.shown || hi.feed.shown;
    for (const move of ["rapid", "feed"]) {
      const c = cur.cls[move];
      if (!c.base) continue;
      c.base.visible = classOn(move);
      c.base.geometry.setDrawRange(0, shownIn(move, reveal) * 2);
      c.base.material.color.setHex(stale ? colors.stale : colors[move]);
      c.base.material.opacity = display.opacity * (move === "rapid" ? RAPID_OPACITY : 1) * (stale ? STALE_OPACITY : 1) * (dim ? DIM : 1);
      const { a, b, shown } = hi[move];
      c.hi.visible = shown;
      c.hi.geometry.setDrawRange(2 * a, 2 * (b - a));
      c.hi.material.color.setHex(stale ? colors.staleHighlight : colors.highlight);
      c.hi.material.opacity = display.opacity;
    }
    onChange();
  }

  // Removes and disposes only this layer's own objects; the caller's other children stay.
  function clear(quiet = false) {
    if (!cur) return;
    for (const o of cur.objects) {
      if (o.parent === group || group.children?.includes(o)) group.remove(o);
      o.geometry.dispose();
      o.material.dispose();
    }
    cur = null;
    if (!quiet) onChange();
  }

  const layer = {
    install(geometry) {
      if (disposed) return { ok: false, reasons: ["The layer was disposed"] };
      const { ok, reasons } = validateAcceptedToolpathGeometry(geometry);
      if (ok && !identityWorld(group)) reasons.push("The target group has a non-identity world transform; model-mm paths must not be transformed again");
      if (reasons.length) { clear(); return { ok: false, reasons }; }
      let built;
      try { built = build(geometry); } catch (error) { clear(); return { ok: false, reasons: [`Could not create display resources: ${error.message}`] }; }
      const next = { ...built, ...capture(geometry, built), reveal: null, highlight: null };
      clear(true);
      cur = next;
      if (cur.objects.length) group.add(...cur.objects);
      apply();
      return { ok: true, info: cur.info };
    },

    setDisplay(patch = {}) {
      for (const key of ["visible", "rapids", "feeds"]) if (typeof patch[key] === "boolean") display[key] = patch[key];
      if (typeof patch.opacity === "number" && Number.isFinite(patch.opacity)) display.opacity = Math.min(1, Math.max(0, patch.opacity));
      apply();
      return { ...display };
    },

    markStale() {
      if (!cur) return false;
      if (!cur.info.stale) {
        cur.info = Object.freeze({ ...cur.info, stale: true });
        apply();
      }
      return true;
    },

    setReveal(count) {
      if (!cur) return 0;
      cur.reveal = count === null || count === undefined ? null
        : Number.isFinite(count) ? Math.min(cur.n, Math.max(0, Math.floor(count))) : cur.reveal;
      apply();
      return cur.reveal ?? cur.n;
    },

    // Returns whether the target has a highlightable range, not whether any of it is drawn now:
    // only the part inside the current reveal is drawn, and the rest appears as reveal reaches it.
    setHighlight(target) {
      if (!cur) return false;
      let range = null;
      if (typeof target?.motionId === "string" && cur.motionById.has(target.motionId)) {
        const m = cur.motions[cur.motionById.get(target.motionId)];
        if (m.segmentCount) range = { start: m.segmentStart, end: m.segmentStart + m.segmentCount };
      } else if (typeof target?.operationId === "string") {
        const e = cur.opRanges.get(target.operationId);
        if (e && e.count === e.end - e.start) range = { start: e.start, end: e.end };
      }
      cur.highlight = range;
      apply();
      return !!range;
    },

    pickTargets() {
      if (!cur) return [];
      const reveal = cur.reveal ?? cur.n;
      return ["rapid", "feed"].filter((move) => cur.cls[move].base && classOn(move) && shownIn(move, reveal) > 0).map((move) => cur.cls[move].base);
    },

    resolveHit(hit) {
      if (!cur || !hit) return null;
      const move = hit.object === cur.cls.rapid.base ? "rapid" : hit.object === cur.cls.feed.base ? "feed" : null;
      if (!move || !classOn(move) || !Number.isSafeInteger(hit.index) || hit.index < 0) return null;
      const local = Math.floor(hit.index / 2);
      if (local >= shownIn(move, cur.reveal ?? cur.n)) return null;
      const segment = cur.cls[move].global[local];
      const m = cur.motions[cur.motionIndices[segment]];
      const program = cur.info.programs[m.programIndex];
      const code = cur.moveCodes[segment];
      const attributed = program.operationAttribution === EXPLICIT && m.operationId !== null;
      return Object.freeze({ kind: "posted-motion", stamp: cur.info.stamp, segmentIndex: segment, moveCode: code, move, label: MOVE_LABELS[code],
        motionId: m.id, ncLine: m.ncLine, setupId: program.setupId, programIndex: m.programIndex, postedMotionIndex: m.postedMotionIndex,
        toolId: m.toolId, operationId: attributed ? m.operationId : null, sourceMotionId: attributed ? m.sourceMotionId ?? null : null,
        attribution: program.operationAttribution, stale: cur.info.stale, diagnosticOnly: cur.info.diagnosticOnly });
    },

    get info() { return cur ? cur.info : null; },

    describe() {
      if (!cur) return null;
      const i = cur.info, c = i.counts;
      const rev = Number.isFinite(i.stamp.projectRevision) ? ` · r${i.stamp.projectRevision}` : "";
      const facts = `generation status: ${i.generationStatus ?? "unknown"} · export-eligible: ${i.exportEligible ? "yes" : "no"}`;
      const status = i.stale ? `Stale: the project changed after this result; greyed for reference · ${facts}`
        : i.diagnosticOnly ? `Diagnostic only · ${facts}` : `Accepted result · ${facts}`;
      return deepFreeze({ title: `Posted NC paths${rev}`, status, lines: [
        `${c.rapid} posted G0 rapid segments · ${c.feed} posted G1/G2/G3 feed segments`,
        "Feed moves do not show whether a move cut, linked or plunged.",
        `Operation attribution: explicit in ${c.explicitPrograms} of ${c.programs} program${c.programs === 1 ? "" : "s"}`,
        ...(c.omissions ? [`${c.omissions} start pose${c.omissions === 1 ? "" : "s"} not encoded in the NC: no connecting segment drawn`] : []),
        `Arc samples within ${i.maxSampleChordErrorMm.toFixed(3)} mm chord error`,
        ...i.limitations,
      ] });
    },

    clear() { clear(); },

    dispose() {
      clear();
      disposed = true;
    },
  };
  return layer;
}
