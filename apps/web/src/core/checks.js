// DEMO RULES. Simple checks over the project document and the fixture part, run by the demo
// compute adapter. They stand in for step2cam/camlib's planning and toolpath checks, which they
// are not: they look at assignments, tool sizes and numbers, never at material removal.
//
// Every issue is structured: a stable key (so a recheck can say what was resolved), a severity,
// a target, the related ids, the field it is about, an anchor in model coordinates and
// suggested edits expressed as actions (see actions.js). Coverage records, per feature, the
// evidence that something is assigned to machine it.
import { P, context, operationLabel, opKind, param, regionDef, regionMode, regionName, setupName, setupSide, stockInSetupOf } from "./model.js";
import { featureInSetup, toModel } from "./fixture-part.js";
import { KINDS, PARAMS, suggestTool } from "./tools.js";
import { bounds, centroid, inscribedDiameter, pointInPolygon, polygonsOverlap, selfIntersections, signedArea, distanceToSegment } from "./geom2d.js";
import { defaultTool, toolProblems } from "./actions.js";

export const RULES_VERSION = "demo-rules/1";
const SEVERITY = { error: 0, warning: 1, info: 2 };

const FAMILY_KINDS = {
  face: ["facing"], profile: ["contour"], pocket: ["pocket"], unrecognized: ["pocket", "contour"],
  hole: ["drill", "bore"], counterbore: ["bore", "pocket"], "tapped-hole": ["drill", "thread"],
};

export function runDemoChecks(doc, part) {
  const ctx = context(doc, part);
  const machine = ctx.machine;
  const issues = [];
  const add = (issue) => issues.push({ suggestions: [], related: {}, detail: "", ...issue, provenance: `${RULES_VERSION}:${issue.code}` });
  const toolSuggestion = (op, tool) => ({ id: `tool-${tool.id}`, label: `Use ${tool.label} (T${tool.number})`, action: { type: "setParam", opId: op.id, key: "tool", value: tool.id } });

  // ---- what the project model itself refuses to generate ------------------------------
  for (const g of P.generationIssues(doc)) {
    const op = ctx.operations.get(g.operationId);
    add({ key: `unresolved|${g.operationId}|${g.entityId}`, code: "unresolved", severity: "error",
      target: { kind: "operation", id: g.operationId, setupId: op?.setupId }, related: { operationIds: [g.operationId] }, anchor: null, field: "geometry",
      title: `${op ? operationLabel(ctx, op) : "An operation"} has an unresolved target`, detail: `Project model: ${g.entityId ?? "?"} is ${g.reason}. Its intent is kept; it cannot be generated until resolved.` });
  }

  // ---- regions -------------------------------------------------------------------------
  for (const region of doc.regions) {
    const def = regionDef(region);
    const setup = ctx.regionSetup(region);
    const target = { kind: "region", id: region.id, setupId: setup?.id };
    const related = { regionIds: [region.id] };
    const name = regionName(region);
    if (!setup || def?.kind !== "polygon") {
      add({ key: `region-setup|${region.id}`, code: "region-setup", severity: "error", target, related, anchor: null, field: "boundary",
        title: `${name} belongs to no setup`, detail: "Its work coordinates are unknown." });
      continue;
    }
    const at = regionAnchor(setup, def);
    const b = def.points;
    if (b.length < 3) {
      add({ key: `region-incomplete|${region.id}`, code: "region-incomplete", severity: "error", target, related, anchor: at, field: "boundary",
        title: `${name} has only ${b.length} vertices`, detail: "A region needs at least three vertices." });
      continue;
    }
    const crossings = selfIntersections(b);
    if (crossings.length) {
      const [i, j] = crossings[0];
      add({ key: `region-self-intersects|${region.id}`, code: "region-self-intersects", severity: "error", target, related, anchor: at, field: "boundary",
        title: `${name} boundary crosses itself`, detail: `Edge ${i + 1}–${i + 2} crosses edge ${j + 1}–${((j + 1) % b.length) + 1}. Drag a vertex so the edges no longer cross.`,
        suggestions: [{ id: "edit", label: "Edit the boundary", ui: true, action: { type: "editBoundary", regionId: region.id } }] });
    } else if (Math.abs(signedArea(b)) < 1) {
      add({ key: `region-degenerate|${region.id}`, code: "region-degenerate", severity: "error", target, related, anchor: at, field: "boundary",
        title: `${name} encloses no area`, detail: "Its vertices are (nearly) in a line." });
    }
    if (!(def.floor < def.top)) {
      add({ key: `region-depth|${region.id}`, code: "region-depth", severity: "error", target, related, anchor: at, field: "floor",
        title: `${name} floor is not below its top`, detail: `Top Z ${fmt(def.top)} mm, floor Z ${fmt(def.floor)} mm.`,
        suggestions: [{ id: "floor", label: `Set floor to Z ${fmt(def.top - 1)} mm`, action: { type: "setRegion", regionId: region.id, patch: { floor: def.top - 1 } } }] });
    }
    const stock = stockInSetup(setup, ctx);
    const outside = b.findIndex(([x, y]) => x < stock.min[0] - 0.01 || y < stock.min[1] - 0.01 || x > stock.max[0] + 0.01 || y > stock.max[1] + 0.01);
    if (outside >= 0) {
      add({ key: `region-outside-stock|${region.id}`, code: "region-outside-stock", severity: "warning", target, related, anchor: at, field: "boundary",
        title: `${name} extends past the stock`, detail: `Vertex ${outside + 1} lies outside the stock (X ${fmt(stock.min[0])} to ${fmt(stock.max[0])}, Y ${fmt(stock.min[1])} to ${fmt(stock.max[1])} mm in ${setupName(setup)}).` });
    }
    if (def.floor < stock.min[2] - 0.01) {
      add({ key: `region-below-stock|${region.id}`, code: "region-below-stock", severity: "warning", target, related, anchor: at, field: "floor",
        title: `${name} floor is below the stock`, detail: `Floor Z ${fmt(def.floor)} mm; the stock ends at Z ${fmt(stock.min[2])} mm in ${setupName(setup)}.` });
    }
    const users = doc.operations.filter((op) => op.regionIds.includes(region.id));
    if (!users.length) {
      const suggestions = [];
      if (regionMode(region) === "machine") {
        suggestions.push({ id: "op", label: "Add a pocket operation for it", action: { type: "addOperation", setupId: setup.id, kind: "pocket", regionIds: [region.id] } });
      } else {
        for (const op of ctx.opsOf(setup.id).filter((o) => o.enabled && overlapsOp(ctx, setup, o, b))) {
          suggestions.push({ id: `use-${op.id}`, label: `Keep ${operationLabel(ctx, op)} out of it`, action: { type: "associateRegion", opId: op.id, regionId: region.id } });
        }
      }
      add({ key: `region-unused|${region.id}`, code: "region-unused", severity: "info", target, related, anchor: at, field: "operations",
        title: `${name} is not used by any operation`,
        detail: regionMode(region) === "machine" ? "A machining region does nothing until an operation uses it." : "An avoid region only keeps out the operations it is applied to.", suggestions });
    }
  }

  // ---- operations ----------------------------------------------------------------------
  for (const op of doc.operations) {
    if (!op.enabled) continue;
    const setup = ctx.setups.get(op.setupId);
    const kind = opKind(op);
    const name = operationLabel(ctx, op);
    const target = { kind: "operation", id: op.id, setupId: op.setupId };
    if (!setup || !KINDS[kind]) continue; // reported as unresolved above, or unknown to this UI
    const features = op.featureIds.map((id) => ctx.feature(id)).filter((f) => f && !f.missing);
    const opRegions = op.regionIds.map((id) => ctx.regions.get(id)).filter((r) => r && regionDef(r)?.points);
    const anchor = opAnchor(ctx, setup, features, opRegions);
    const related = { operationIds: [op.id], featureIds: [...op.featureIds], regionIds: [...op.regionIds] };
    const toolParam = param(ctx, op, "tool");
    const tool = ctx.tool(toolParam.value);
    // The tool the demo would pick for everything this operation machines, so that a suggested
    // tool change fixes one feature without breaking another the operation shares.
    const widths = opRegions.filter((r) => regionMode(r) === "machine" && regionDef(r).points.length >= 3).map((r) => inscribedDiameter(regionDef(r).points) - 0.5);
    const better = defaultTool(ctx, kind, op.featureIds, widths, setup);
    const betterThan = (current) => (better && better.id !== current?.id ? [toolSuggestion(op, better)] : []);
    const reset = (key, text) => (param(ctx, op, key).overridden ? [{ id: "reset", label: text || `Reset ${PARAMS[key]?.label?.toLowerCase() || key} to auto`, action: { type: "resetParam", opId: op.id, key } }] : []);

    if (!tool || !KINDS[kind].tools.includes(tool.type)) {
      add({ key: `tool-unsuitable|${op.id}`, code: "tool-unsuitable", severity: "error", target, related, anchor, field: "tool",
        title: tool ? `${tool.label} cannot do ${KINDS[kind].label.toLowerCase()}` : `${name} has no tool`,
        detail: `${KINDS[kind].label} needs a ${KINDS[kind].tools.join(" or ").replace(/_/g, " ")}.`,
        suggestions: betterThan(tool) });
      continue;
    }

    if (!features.length && !opRegions.some((r) => regionMode(r) === "machine")) {
      add({ key: `op-empty|${op.id}`, code: "op-empty", severity: "warning", target, related, anchor, field: "geometry",
        title: `${name} has no geometry`, detail: "Assign features or a machining region, or exclude the operation.",
        suggestions: [{ id: "pick", label: "Pick geometry in the viewport", ui: true, action: { type: "pickGeometry", opId: op.id } }] });
    }

    for (const f of features) {
      const fRelated = { ...related, featureIds: [f.id] };
      if (f.side !== setupSide(setup)) {
        add({ key: `wrong-setup|${op.id}|${f.id}`, code: "wrong-setup", severity: "error", target, related: fRelated, anchor: f.anchor, field: "geometry",
          title: `${f.label} cannot be reached from ${setupName(setup)}`, detail: `It is on the ${f.side} of the part.`,
          suggestions: [{ id: "remove", label: `Remove it from ${name}`, action: { type: "unassignFeature", opId: op.id, featureId: f.id } }] });
        continue;
      }
      if (!(FAMILY_KINDS[f.family] || []).includes(kind)) {
        add({ key: `kind-mismatch|${op.id}|${f.id}`, code: "kind-mismatch", severity: "warning", target, related: fRelated, anchor: f.anchor, field: "geometry",
          title: `${KINDS[kind].label} is unusual for ${f.label}`, detail: `Expected ${(FAMILY_KINDS[f.family] || []).map((k) => KINDS[k].label.toLowerCase()).join(" or ") || "another operation"}.`,
          suggestions: [{ id: "remove", label: `Remove it from ${name}`, action: { type: "unassignFeature", opId: op.id, featureId: f.id } }] });
      }
      const dims = f.dims || {};
      const g = featureInSetup(f, setup.frame);
      const depth = g.top - g.bottom;
      if (["pocket", "contour", "bore", "drill"].includes(kind) && depth > tool.flute + 1e-9) {
        add({ key: `tool-reach|${op.id}|${f.id}`, code: "tool-reach", severity: "error", target, related: fRelated, anchor: f.anchor, field: "tool",
          title: `${tool.label} is too short for ${f.label}`, detail: `Depth ${fmt(depth)} mm, flute length ${fmt(tool.flute)} mm.`,
          suggestions: betterThan(tool) });
      }
      if (kind === "pocket" && dims.minWidth && tool.diameter >= dims.minWidth) {
        add({ key: `tool-too-wide|${op.id}|${f.id}`, code: "tool-too-wide", severity: "error", target, related: fRelated, anchor: f.anchor, field: "tool",
          title: `${tool.label} does not fit ${f.label}`, detail: `Its narrowest width is ${fmt(dims.minWidth)} mm.`, suggestions: betterThan(tool) });
      } else if (kind === "pocket" && dims.cornerRadius && tool.diameter / 2 > dims.cornerRadius + 1e-9) {
        add({ key: `corner-radius|${op.id}|${f.id}`, code: "corner-radius", severity: "warning", target, related: fRelated, anchor: cornerAnchor(f), field: "tool",
          title: `${tool.label} leaves material in the corners of ${f.label}`,
          detail: `The corner radius (R${fmt(dims.cornerRadius)} mm) is smaller than the tool radius (${fmt(tool.diameter / 2)} mm). A ⌀${fmt(2 * dims.cornerRadius)} mm or smaller tool reaches into them.`,
          suggestions: betterThan(tool) });
      }
      if (kind === "bore" && dims.diameter && tool.diameter >= dims.diameter) {
        add({ key: `tool-too-wide|${op.id}|${f.id}`, code: "tool-too-wide", severity: "error", target, related: fRelated, anchor: f.anchor, field: "tool",
          title: `${tool.label} does not fit ${f.label}`, detail: `Bore ⌀${fmt(dims.diameter)} mm.`, suggestions: betterThan(tool) });
      }
      if (kind === "drill" && dims.diameter && Math.abs(tool.diameter - dims.diameter) > 0.05) {
        // One drill per operation: when its holes differ in size, take this one out (to drill it
        // in an operation of its own) rather than change the shared drill.
        add({ key: `drill-size|${op.id}|${f.id}`, code: "drill-size", severity: "warning", target, related: fRelated, anchor: f.anchor, field: "tool",
          title: `${tool.label} for a ⌀${fmt(dims.diameter)} mm hole`, detail: "The drill does not match the hole diameter.",
          suggestions: better ? betterThan(tool) : [{ id: "remove", label: `Remove it from ${name}`, action: { type: "unassignFeature", opId: op.id, featureId: f.id } }] });
      }
      if (kind === "thread" && dims.pitch && (dims.pitch < tool.minPitch || dims.pitch > tool.maxPitch)) {
        add({ key: `thread-pitch|${op.id}|${f.id}`, code: "thread-pitch", severity: "error", target, related: fRelated, anchor: f.anchor, field: "tool",
          title: `${tool.label} cannot cut a ${fmt(dims.pitch)} mm pitch`, detail: `Its range is ${tool.minPitch}–${tool.maxPitch} mm.` });
      }
    }

    for (const region of opRegions) {
      const def = regionDef(region);
      const rSetup = ctx.regionSetup(region);
      const rAnchor = rSetup ? regionAnchor(rSetup, def) : anchor;
      const rRelated = { ...related, regionIds: [region.id] };
      if (rSetup && rSetup.id !== setup.id) {
        add({ key: `region-other-setup|${op.id}|${region.id}`, code: "region-other-setup", severity: "error", target, related: rRelated, anchor: rAnchor, field: "geometry",
          title: `${regionName(region)} is drawn in ${setupName(rSetup)}, not ${setupName(setup)}`, detail: "A region is in one setup's work coordinates.",
          suggestions: [{ id: "stop", label: `Stop using it in ${name}`, action: { type: "dissociateRegion", opId: op.id, regionId: region.id } }] });
        continue;
      }
      const valid = def.points.length >= 3 && !selfIntersections(def.points).length;
      if (regionMode(region) === "machine" && valid) {
        const width = inscribedDiameter(def.points);
        if (tool.diameter >= width) {
          const fits = suggestTool(kind === "facing" ? "pocket" : kind, { maxDiameter: width - 0.5 }, ctx.tools);
          add({ key: `region-too-narrow|${op.id}|${region.id}`, code: "region-too-narrow", severity: "error", target, related: rRelated, anchor: rAnchor, field: "tool",
            title: `${tool.label} does not fit ${regionName(region)}`, detail: `The widest circle inside the region is about ⌀${fmt(width, 1)} mm.`,
            suggestions: fits ? [toolSuggestion(op, fits)] : [] });
        }
        if (def.top - def.floor > tool.flute) {
          add({ key: `tool-reach|${op.id}|${region.id}`, code: "tool-reach", severity: "error", target, related: rRelated, anchor: rAnchor, field: "tool",
            title: `${tool.label} is too short for ${regionName(region)}`, detail: `Depth ${fmt(def.top - def.floor)} mm, flute length ${fmt(tool.flute)} mm.` });
        }
      }
      if (regionMode(region) === "avoid" && valid) {
        for (const f of features) {
          if (f.side !== setupSide(setup)) continue;
          if (polygonsOverlap(featureInSetup(f, setup.frame).loop, def.points)) {
            add({ key: `avoid-masks|${op.id}|${region.id}|${f.id}`, code: "avoid-masks", severity: "info", target, related: { ...rRelated, featureIds: [f.id] }, anchor: rAnchor, field: "geometry",
              title: `${regionName(region)} keeps ${name} out of part of ${f.label}`, detail: "That area is left uncut by this operation: intended if it protects a clamp or a finished face.",
              suggestions: [{ id: "stop", label: `Stop applying ${regionName(region)} here`, action: { type: "dissociateRegion", opId: op.id, regionId: region.id } }] });
          }
        }
      }
    }

    // Cutting data against the machine profile and the tool.
    const rpm = param(ctx, op, "spindleRpm");
    if (rpm.value > machine.maxRpm) {
      add({ key: `rpm-limit|${op.id}`, code: "rpm-limit", severity: "error", target, related, anchor, field: "spindleRpm",
        title: `Spindle ${fmt(rpm.value, 0)} rpm is over the machine's ${machine.maxRpm} rpm`, detail: `Limit of the ${machine.label} (${machine.target}, fictional demo profile).`,
        suggestions: [...reset("spindleRpm", `Reset to auto (${fmt(rpm.auto, 0)} rpm)`), { id: "clamp", label: `Set ${machine.maxRpm} rpm`, action: { type: "setParam", opId: op.id, key: "spindleRpm", value: machine.maxRpm } }] });
    }
    for (const key of ["feed", "plunge"]) {
      const p = param(ctx, op, key);
      if (p.value != null && p.value > machine.maxFeed) {
        add({ key: `feed-limit|${op.id}|${key}`, code: "feed-limit", severity: "error", target, related, anchor, field: key,
          title: `${PARAMS[key].label} ${fmt(p.value, 0)} mm/min is over the machine's ${machine.maxFeed} mm/min`, detail: "Limit of the fictional demo profile.",
          suggestions: [...reset(key, `Reset to auto (${fmt(p.auto, 0)} mm/min)`), { id: "clamp", label: `Set ${machine.maxFeed} mm/min`, action: { type: "setParam", opId: op.id, key, value: machine.maxFeed } }] });
      }
    }
    const sd = param(ctx, op, "stepdown");
    if (sd.value != null && sd.value > tool.flute) {
      add({ key: `stepdown-flute|${op.id}`, code: "stepdown-flute", severity: "error", target, related, anchor, field: "stepdown",
        title: `Stepdown ${fmt(sd.value)} mm is deeper than the flutes (${fmt(tool.flute)} mm)`, suggestions: reset("stepdown") });
    } else if (sd.value != null && sd.overridden && kind !== "facing" && sd.value > Math.max(sd.auto ?? 0, tool.diameter)) {
      add({ key: `stepdown-aggressive|${op.id}`, code: "stepdown-aggressive", severity: "warning", target, related, anchor, field: "stepdown",
        title: `Stepdown ${fmt(sd.value)} mm is aggressive for the ${tool.label}`, detail: `More than one diameter, and above the auto value (${fmt(sd.auto)} mm).`, suggestions: reset("stepdown") });
    }
    const so = param(ctx, op, "stepover");
    if (so.value != null && so.value > tool.diameter) {
      add({ key: `stepover-tool|${op.id}`, code: "stepover-tool", severity: "error", target, related, anchor, field: "stepover",
        title: `Stepover ${fmt(so.value)} mm is wider than the tool (⌀${fmt(tool.diameter)} mm)`, detail: "It would leave ridges of uncut material.", suggestions: reset("stepover") });
    }
    for (const key of Object.keys(PARAMS)) {
      const p = param(ctx, op, key);
      if (!p.overridden || !p.basis || p.basis === tool.id) continue;
      const before = ctx.tool(p.basis);
      const { unit, digits } = PARAMS[key];
      add({ key: `override-basis|${op.id}|${key}`, code: "override-basis", severity: "info", target, related, anchor, field: key,
        title: `${PARAMS[key].label} override was entered for the ${before?.label || p.basis}`,
        detail: `${name} now uses the ${tool.label}. The override (${fmt(p.value, digits)} ${unit}) was kept; auto would be ${fmt(p.auto, digits)} ${unit}.`,
        suggestions: [
          { id: "reset", label: `Use auto (${fmt(p.auto, digits)} ${unit})`, action: { type: "resetParam", opId: op.id, key } },
          { id: "keep", label: `Keep ${fmt(p.value, digits)} ${unit} for the ${tool.label}`, action: { type: "setParam", opId: op.id, key, value: p.value } },
        ] });
    }
  }

  // ---- coverage ------------------------------------------------------------------------
  const coverage = coverageOf(ctx);
  for (const [fid, c] of Object.entries(coverage.features)) {
    const f = ctx.feature(fid);
    if (f.missing) continue;
    const setup = ctx.doc.setups.find((s) => setupSide(s) === f.side);
    if (!c.evidence.length) {
      const excluded = doc.operations.filter((op) => !op.enabled && op.featureIds.includes(fid));
      const suggestions = excluded.map((op) => ({ id: `enable-${op.id}`, label: `Include ${operationLabel(ctx, op)} again`, action: { type: "setEnabled", opId: op.id, enabled: true } }));
      let blocked = "";
      if (setup && f.family === "unrecognized") {
        const tool = defaultTool(ctx, "pocket", [fid], [], setup);
        if (tool) suggestions.push({ id: "region", label: `Make a machining region from its outline, with a pocket operation (${tool.label})`, action: { type: "regionFromFeature", setupId: setup.id, featureId: fid, mode: "machine", withOperation: { kind: "pocket", tool: tool.id } } });
        else blocked = " No end mill in the library fits inside it.";
      } else if (setup) {
        // An existing operation qualifies only when its current tool machines this feature as it
        // is (type, size, reach, corners); assigning never changes that operation's tool. Else a
        // new operation with a library tool that does; else say that none does.
        const kinds = FAMILY_KINDS[f.family] || [];
        const host = ctx.opsOf(setup.id).find((op) => {
          const t = ctx.tool(param(ctx, op, "tool").value);
          return op.enabled && kinds.includes(opKind(op)) && t && !toolProblems(opKind(op), t, f, setup.frame).length;
        });
        if (host) suggestions.push({ id: "assign", label: `Add it to ${operationLabel(ctx, host)}`, action: { type: "assignFeature", opId: host.id, featureId: fid } });
        const kind = kinds.find((k) => defaultTool(ctx, k, [fid], [], setup));
        const tool = kind ? defaultTool(ctx, kind, [fid], [], setup) : null;
        if (tool) suggestions.push({ id: "add", label: `Add a ${KINDS[kind].label.toLowerCase()} operation for it (${tool.label})`, action: { type: "addOperation", setupId: setup.id, kind, featureIds: [fid], tool: tool.id } });
        else if (!host) blocked = ` No tool in the library can ${kinds.map((k) => KINDS[k].label.toLowerCase()).join(" or ") || "machine"} it: add one to the library, or exclude the feature.`;
      }
      add({ key: `feature-uncovered|${fid}`, code: "feature-uncovered", severity: "error", target: { kind: "feature", id: fid, setupId: setup?.id }, related: { featureIds: [fid] }, anchor: f.anchor, field: "operations",
        title: f.family === "unrecognized" ? `${f.label} is not machined` : `${f.label} is not machined by any operation`,
        detail: (f.family === "unrecognized" ? `${f.note} No operation or machining region covers it.` : excluded.length ? "Its operation is excluded from the program." : "No included operation is assigned to it.") + blocked,
        suggestions });
    } else if (f.family === "tapped-hole" && setup && !c.evidence.some((e) => e.kind === "thread")) {
      const host = doc.operations.find((op) => {
        const t = ctx.tool(param(ctx, op, "tool").value);
        return op.enabled && opKind(op) === "thread" && op.setupId === setup.id && t && !toolProblems("thread", t, f, setup.frame).length;
      });
      const all = [...ctx.features.values()].filter((x) => x.family === "tapped-hole" && x.side === f.side && !coverage.features[x.id].evidence.some((e) => e.kind === "thread")).map((x) => x.id);
      const tool = defaultTool(ctx, "thread", all, [], setup);
      const suggestions = host
        ? [{ id: "assign", label: `Add it to ${operationLabel(ctx, host)}`, action: { type: "assignFeature", opId: host.id, featureId: fid } }]
        : tool ? [{ id: "thread", label: `Add a thread-mill operation (${tool.label}) for ${all.length > 1 ? `all ${all.length}` : "it"}`, action: { type: "addOperation", setupId: setup.id, kind: "thread", featureIds: all, tool: tool.id } }] : [];
      add({ key: `thread-missing|${fid}`, code: "thread-missing", severity: "info", target: { kind: "feature", id: fid, setupId: setup.id }, related: { featureIds: [fid] }, anchor: f.anchor, field: "operations",
        title: `${f.label} is drilled but not threaded`, detail: `${f.dims.thread}, ${fmt(f.dims.threadDepth)} mm thread depth. Tap it by hand, or add a thread-mill operation.`, suggestions });
    }
  }

  issues.sort((a, b) => SEVERITY[a.severity] - SEVERITY[b.severity] || a.key.localeCompare(b.key));
  const seen = new Set();
  const unique = issues.filter((i) => (seen.has(i.key) ? false : seen.add(i.key)));
  return { issues: unique, coverage: summarise(coverage, unique), rules: RULES_VERSION };
}

function coverageOf(ctx) {
  const features = {};
  for (const f of ctx.features.values()) features[f.id] = { status: "unassigned", evidence: [] };
  for (const op of ctx.doc.operations) {
    const setup = ctx.setups.get(op.setupId);
    if (!op.enabled || !setup) continue;
    for (const fid of op.featureIds) {
      const f = ctx.feature(fid);
      if (!f || f.missing || f.side !== setupSide(setup)) continue;
      features[fid].evidence.push({ kind: opKind(op) === "thread" ? "thread" : "assigned", operationId: op.id, note: `assigned to ${operationLabel(ctx, op)}` });
    }
    for (const rid of op.regionIds) {
      const region = ctx.regions.get(rid);
      const def = region && regionDef(region);
      if (!def || regionMode(region) !== "machine" || def.points.length < 3 || def.setupId !== setup.id) continue;
      for (const f of ctx.features.values()) {
        if (f.missing || f.side !== setupSide(setup) || f.family === "face" || f.family === "profile") continue;
        const g = featureInSetup(f, setup.frame);
        const inside = g.loop.every((p) => pointInPolygon(p, def.points) || nearBoundary(p, def.points));
        if (inside && def.floor <= g.bottom + 0.01) {
          features[f.id].evidence.push({ kind: "region", operationId: op.id, regionId: rid, note: `inside ${regionName(region)}, used by ${operationLabel(ctx, op)}` });
        }
      }
    }
  }
  return { features, basis: "assignment and region containment by demo rules; not material-removal simulation" };
}

function summarise(coverage, issues) {
  // "assigned" means an enabled operation or machine region claims the feature. It is not
  // evidence that anything was generated, is fixture-clear or would leave the feature finished.
  const summary = { assigned: 0, atRisk: 0, partial: 0, unassigned: 0, total: 0 };
  for (const [fid, c] of Object.entries(coverage.features)) {
    const mine = issues.filter((i) => i.related.featureIds?.includes(fid));
    c.issueKeys = mine.map((i) => i.key);
    if (!c.evidence.length) c.status = "unassigned";
    else if (mine.some((i) => i.severity !== "info")) c.status = "at-risk";
    else if (mine.some((i) => i.code === "thread-missing" || i.code === "avoid-masks")) c.status = "partial";
    else c.status = "assigned";
    summary.total += 1;
    summary[{ assigned: "assigned", unassigned: "unassigned", "at-risk": "atRisk", partial: "partial" }[c.status]] += 1;
  }
  coverage.summary = summary;
  return coverage;
}

const nearBoundary = (p, loop) => loop.some((a, i) => distanceToSegment(p, a, loop[(i + 1) % loop.length]) < 0.6);

function overlapsOp(ctx, setup, op, points) {
  if (points.length < 3) return false;
  return op.featureIds.some((id) => {
    const f = ctx.feature(id);
    return f && !f.missing && f.side === setupSide(setup) && polygonsOverlap(featureInSetup(f, setup.frame).loop, points);
  });
}

export function regionAnchor(setup, def) {
  if (!def.points.length) return toModel(setup.frame, [0, 0, def.top]);
  const c = def.points.length >= 3 ? centroid(def.points) : def.points[0];
  return toModel(setup.frame, [c[0], c[1], def.top]);
}

function opAnchor(ctx, setup, features, regions) {
  const pts = features.map((f) => f.anchor).filter(Boolean);
  for (const r of regions) {
    const s = ctx.regionSetup(r);
    if (s) pts.push(regionAnchor(s, regionDef(r)));
  }
  if (!pts.length) return toModel(setup.frame, [0, 0, 0]);
  return [0, 1, 2].map((k) => pts.reduce((s, p) => s + p[k], 0) / pts.length);
}

function cornerAnchor(f) {
  const b = bounds(f.outline);
  return [b.max[0] - f.dims.cornerRadius * 0.3, b.max[1] - f.dims.cornerRadius * 0.3, f.zTop];
}

// The checked document's own stock, so checks and drawing agree with what would be generated.
export function stockInSetup(setup, ctx) {
  const stock = stockInSetupOf(ctx.doc, setup);
  if (!stock) throw new Error("The project has no stock");
  return stock;
}

export function fmt(v, digits = 2) {
  if (v == null || Number.isNaN(v)) return "—";
  const s = Number(v).toFixed(digits);
  return digits > 0 ? s.replace(/\.?0+$/, "") : s;
}
