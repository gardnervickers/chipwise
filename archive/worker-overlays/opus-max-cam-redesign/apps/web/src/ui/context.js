// The render context: everything the views read, derived from the session and UI state.
// DOM-free so it can be exercised headlessly. Per-outcome data is memoized.
//
// The cursor source is the retained native archive when the displayed live outcome has one
// ready, otherwise the accepted posted paths. Both use the cursor {completed, fraction}.
import { basisOf } from "../model/timeline.js";
import { nativeSource, postedSource } from "../model/sources.js";
import { isRelationFeature, opTitle, featureLocation, toModel } from "../model/labels.js";
import { engineNotes, outcomeOf, problems as findProblems, roundForDisplay, setupNotes } from "../model/checks.js";

export const HUES = [0x3c6fd9, 0x13958a, 0x7d5bd6, 0x2f9b46, 0xb04fa9, 0x0c8db3, 0x8a6a3d, 0x5867c6];

export function createContextBuilder(session) {
  let derived = null;

  function derive() {
    const outcome = session.outcome;
    const simulation = outcome?.simulation ?? null;
    if (derived?.outcome === outcome && derived.document === session.document && derived.simulation === simulation) return derived;
    const doc = session.document;
    let source = null;
    if (simulation?.timeline) source = nativeSource({ timeline: simulation.timeline, result: outcome.result, geometry: outcome.geometry });
    else if (outcome?.timeline) source = postedSource({ timeline: outcome.timeline, geometry: outcome.geometry });
    const tl = source?.timeline ?? null;
    const opTiming = new Map();
    if (tl) {
      const native = source.kind === "native";
      const frames = native ? simulation.timeline.frames : null;
      const rapid = (m) => (native ? frames[m].kind === "rapid" : outcome.geometry.motions[m].code === "G0");
      for (const band of tl.bands) {
        if (!band.opId) continue;
        let feedLength = 0, rapidLength = 0;
        for (let m = band.start; m < band.end; m++) { if (rapid(m)) rapidLength += tl.length[m]; else feedLength += tl.length[m]; }
        opTiming.set(band.opId, { start: band.start, end: band.end, motions: band.end - band.start,
          seconds: tl.timeKnown ? tl.cum.time[band.end] - tl.cum.time[band.start] : null, feedLength, rapidLength });
      }
    }
    const hues = new Map(doc.operations.map((op, i) => [op.id, HUES[i % HUES.length]]));
    // Face -> durable feature through the detection's own feature/face records.
    const analysisFeatures = new Map((session.detection.analysis.features ?? []).map((f) => [f.id, f]));
    const faceFeature = new Map();
    for (const f of doc.features) {
      if (isRelationFeature(f)) continue;
      for (const key of f.geometry?.resolution?.entityKeys ?? []) for (const face of analysisFeatures.get(key)?.faces ?? []) faceFeature.set(face, f.id);
    }
    const opsForFeature = new Map();
    for (const op of doc.operations) if (op.enabled) for (const fid of op.featureIds) { if (!opsForFeature.has(fid)) opsForFeature.set(fid, []); opsForFeature.get(fid).push(op.id); }
    derived = { outcome, simulation, document: doc, source, tl, opTiming, hues, notes: engineNotes(outcome?.result), notesList: setupNotes(outcome?.result), faceFeature, opsForFeature };
    return derived;
  }

  // The refused operation's own target features, as model points. These are the engine's
  // targets for that operation, not a computed contact point.
  function witnessPoints(doc, result, opId) {
    const outcome = outcomeOf(result, opId);
    if (!outcome || outcome.status !== "refused") return null;
    const op = doc.operations.find((o) => o.id === opId);
    const setup = doc.setups.find((s) => s.id === op?.setupId) ?? doc.setups[0];
    const points = (op?.featureIds ?? []).map((id) => doc.features.find((f) => f.id === id)).filter(Boolean)
      .map((f) => ({ f, loc: featureLocation(f, setup) })).filter((x) => x.loc)
      .map(({ f, loc }) => ({ point: toModel(setup.frame, loc), radius: (Number(f.values.diameter?.auto) || 6) / 2 + 2.5, tone: "bad" }));
    return points.length ? points : null;
  }

  return function context(state) {
    const d = derive();
    const doc = session.document;
    // The current accepted result (its outcomes, checks, events) is shown even when it has no
    // replayable motion; the timeline/pose source is separate and may be null.
    const showingResult = Boolean(session.outcome) && ["recorded", "current"].includes(session.freshness);
    const result = showingResult ? session.outcome.result : null;
    const opsById = new Map(doc.operations.map((op) => [op.id, op]));
    const problems = findProblems({ document: doc, result, freshness: session.freshness, opsById });
    const problemCounts = { features: { n: 0 }, toolpaths: { n: 0 }, program: { n: 0 } };
    for (const p of problems) { const c = problemCounts[p.workspace]; if (c) { c.n++; if (p.tone === "bad") c.bad = true; } }
    const source = showingResult ? d.source : null;
    const tl = source?.timeline ?? null;
    const basis = tl ? basisOf(tl, state.basis) : state.basis;
    const cursor = source ? source.clamp(state.cursor) : state.cursor;
    const pose = source ? source.pose(cursor) : null;
    const curOpId = pose?.operationId ?? null;
    const timing = curOpId ? d.opTiming.get(curOpId) : null;
    const opProgress = timing ? Math.min(Math.max((cursor.completed - (source.first ?? 0) + cursor.fraction - timing.start) / Math.max(timing.motions, 1), 0), 1) : null;
    const s = state.selection;
    const relatedOps = new Set(s?.kind === "feature" ? d.opsForFeature.get(s.id) ?? [] : []);
    const relatedFeatures = new Set(s?.kind === "operation" ? opsById.get(s.id)?.featureIds ?? [] : []);
    const coverageBy = new Map();
    for (const c of result?.coverage ?? []) if (c.featureId) coverageBy.set(c.featureId, c);
    const featureProblem = (f) => {
      const cov = coverageBy.get(f.id);
      if (cov && ["refused", "blocked"].includes(cov.status)) {
        const op = opsById.get(cov.operationId);
        return { tone: "bad", short: cov.status === "refused" ? "Refused" : "Not generated",
          title: cov.status === "refused" ? "Its operation was refused" : "Its operation was not generated",
          text: op ? `${opTitle(doc, op, result)}: ${roundForDisplay(outcomeOf(result, op.id)?.reason ?? "")}` : "" };
      }
      if (!isRelationFeature(f) && !(d.opsForFeature.get(f.id)?.length)) return { tone: "warn", short: "Not machined", title: "Not machined", text: "No enabled operation targets this feature." };
      return null;
    };
    const simulation = showingResult ? d.simulation : null;
    return {
      s: session, st: state, doc, setup: doc.setups[0], outcome: session.outcome, result, showingResult, source, tl, basis, cursor,
      // Captured archive diagnostics, independent of timeline or stock availability.
      simulation, events: simulation?.metadata?.events ?? [], eventsTruncated: simulation?.metadata?.eventsTruncated === true,
      hues: d.hues, notes: showingResult ? d.notes : { byOp: new Map(), general: [] }, opTiming: showingResult ? d.opTiming : new Map(),
      setupNotes: showingResult ? d.notesList : [],
      opsForFeature: d.opsForFeature, faceFeature: d.faceFeature,
      opsById, problems, problemCounts, pose, curOpId, opProgress, relatedOps, relatedFeatures, featureProblem,
      outcomeOf: (id) => outcomeOf(result, id), opNumber: (id) => doc.operations.findIndex((op) => op.id === id) + 1,
      witnessFor: (opId) => witnessPoints(doc, result, opId), tip: state.tip, stock: state.stockView ?? null,
    };
  };
}
