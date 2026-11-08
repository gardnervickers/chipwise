// Edits to the project document, as data. Issue suggestions and the UI's commands both go
// through applyAction on a draft inside ProjectStore.transact(), so each edit is atomic, undoable
// and labelled. applyAction returns the undo label, or false when there is nothing to do.
import { P, context, operationLabel, opKind, param, regionDef, regionName, resetParam, setParam, setupSide, val } from "./model.js";
import { KINDS, suggestTool } from "./tools.js";
import { featureInSetup } from "./fixture-part.js";
import { inscribedDiameter } from "./geom2d.js";

const round2 = (v) => Math.round(v * 100) / 100;

export function applyAction(doc, action, part) {
  const ctx = context(doc, part);
  const op = action.opId ? doc.operations.find((o) => o.id === action.opId) : null;
  const region = action.regionId ? doc.regions.find((r) => r.id === action.regionId) : null;
  if (action.opId && !op) throw new Error("That operation no longer exists.");
  if (action.regionId && !region) throw new Error("That region no longer exists.");

  switch (action.type) {
    case "setParam": {
      setParam(ctx, op, action.key, action.value);
      return `Set ${label(action.key)} on ${operationLabel(ctx, op)}`;
    }
    case "resetParam": {
      const keys = action.key ? [action.key] : ["tool", "strategy", ...Object.keys(op.values).filter((k) => !["kind", "name", "overrideBasis"].includes(k))];
      for (const key of keys) resetParam(op, key);
      return action.key ? `Reset ${label(action.key)} to auto` : `Reset ${operationLabel(ctx, op)} to auto`;
    }
    case "assignFeature": {
      if (op.featureIds.includes(action.featureId)) return false;
      op.featureIds.push(action.featureId);
      return `Add ${ctx.feature(action.featureId)?.label || "feature"} to ${operationLabel(ctx, op)}`;
    }
    case "unassignFeature": {
      if (!op.featureIds.includes(action.featureId)) return false;
      op.featureIds = op.featureIds.filter((id) => id !== action.featureId);
      return `Remove ${ctx.feature(action.featureId)?.label || "feature"} from ${operationLabel(ctx, op)}`;
    }
    case "associateRegion": {
      if (op.regionIds.includes(action.regionId)) return false;
      op.regionIds.push(action.regionId);
      return `Use ${regionName(region)} in ${operationLabel(ctx, op)}`;
    }
    case "dissociateRegion": {
      op.regionIds = op.regionIds.filter((id) => id !== action.regionId);
      return `Stop using ${regionName(region)} in ${operationLabel(ctx, op)}`;
    }
    case "addOperation": {
      const setup = doc.setups.find((s) => s.id === action.setupId);
      if (!setup) throw new Error("That setup no longer exists.");
      const kind = action.kind;
      let tool = action.tool ?? null;
      if (!tool) {
        const widths = (action.regionIds || []).map((id) => doc.regions.find((r) => r.id === id)).filter((r) => r && val(r, "mode") !== "avoid")
          .map((r) => inscribedDiameter(regionDef(r).points) - 0.5);
        tool = defaultTool(ctx, kind, action.featureIds || [], widths, setup)?.id ?? null;
      }
      const values = { kind: { user: kind }, tool: { auto: tool }, strategy: { auto: Object.keys(KINDS[kind].strategies)[0] } };
      if (action.name) values.name = { user: action.name };
      const created = P.createOperation({ origin: "manual", setupId: setup.id, featureIds: action.featureIds || [], regionIds: action.regionIds || [], values });
      insertOperation(doc, created, action.after);
      action.created = created.id;
      return `Add ${KINDS[kind].label.toLowerCase()} operation`;
    }
    case "duplicateOperation": {
      const copy = structuredClone(op);
      copy.id = P.newId("operation");
      copy.origin = "manual";
      copy.sourceKey = null;
      copy.values.name = { user: `${operationLabel(ctx, op)} (copy)` };
      insertOperation(doc, copy, op.id);
      action.created = copy.id;
      return `Duplicate ${operationLabel(ctx, op)}`;
    }
    case "deleteOperation": {
      doc.operations = doc.operations.filter((o) => o.id !== op.id);
      return `Delete ${operationLabel(ctx, op)}`;
    }
    case "moveOperation": {
      const siblings = doc.operations.filter((o) => o.setupId === op.setupId);
      const at = siblings.indexOf(op), to = at + action.by;
      if (to < 0 || to >= siblings.length) return false;
      const other = siblings[to];
      const i = doc.operations.indexOf(op), j = doc.operations.indexOf(other);
      doc.operations[i] = other;
      doc.operations[j] = op;
      return `Move ${operationLabel(ctx, op)} ${action.by < 0 ? "up" : "down"}`;
    }
    case "renameOperation": {
      const name = String(action.name ?? "").trim();
      if (name) P.setOverride(op, "name", name);
      else P.resetOverride(op, "name");
      return name ? `Rename operation to ${name}` : "Clear operation name";
    }
    case "setEnabled": {
      if (op.enabled === action.enabled) return false;
      op.enabled = action.enabled;
      return `${action.enabled ? "Include" : "Exclude"} ${operationLabel(ctx, op)}`;
    }
    case "addRegion": {
      const setup = doc.setups.find((s) => s.id === action.setupId);
      if (!setup) throw new Error("That setup no longer exists.");
      const n = doc.regions.length + 1;
      const name = action.name || `Region ${n}`;
      const definition = { kind: "polygon", setupId: setup.id, points: action.points.map(([x, y]) => [round2(x), round2(y)]), top: round2(action.top ?? 0), floor: round2(action.floor ?? -3) };
      const created = P.createRegion({
        origin: "manual", featureIds: action.featureIds || [],
        geometry: P.createGeometryReference(doc.source, { selection: "manual", definition }),
        values: { name: { user: name }, mode: { user: action.mode || "machine" } },
      });
      doc.regions.push(created);
      for (const opId of action.associate || []) {
        const target = doc.operations.find((o) => o.id === opId);
        if (target && !target.regionIds.includes(created.id)) target.regionIds.push(created.id);
      }
      action.created = created.id;
      return `Draw ${action.mode === "avoid" ? "avoid" : "machining"} region`;
    }
    case "regionFromFeature": {
      const setup = doc.setups.find((s) => s.id === action.setupId);
      const feature = ctx.feature(action.featureId);
      if (!setup || !feature || feature.missing) throw new Error("That feature's geometry is not available.");
      const g = featureInSetup(feature, setup.frame);
      const sub = { type: "addRegion", setupId: setup.id, mode: action.mode || "machine", points: simplify(g.loop), top: g.top, floor: g.bottom, featureIds: [feature.id], name: `${feature.label} region` };
      applyAction(doc, sub, part);
      action.created = sub.created;
      if (action.withOperation) {
        const opAction = { type: "addOperation", setupId: setup.id, kind: action.withOperation.kind || "pocket", regionIds: [sub.created], tool: action.withOperation.tool };
        applyAction(doc, opAction, part);
        action.createdOperation = opAction.created;
      }
      return `Region from ${feature.label}${action.withOperation ? ", with a pocket operation" : ""}`;
    }
    case "setRegion": {
      const def = { ...regionDef(region) };
      for (const key of ["top", "floor"]) if (action.patch[key] !== undefined) def[key] = round2(action.patch[key]);
      if (action.patch.points) def.points = action.patch.points.map(([x, y]) => [round2(x), round2(y)]);
      P.setManualGeometry(region, { ...region.geometry, definition: def });
      if (action.patch.name !== undefined) P.setOverride(region, "name", String(action.patch.name).trim() || regionName(region));
      if (action.patch.mode !== undefined) P.setOverride(region, "mode", action.patch.mode);
      return `Edit ${regionName(region)}`;
    }
    case "moveVertex":
    case "insertVertex":
    case "deleteVertex": {
      const def = { ...regionDef(region), points: regionDef(region).points.map((p) => [...p]) };
      const pts = def.points;
      if (action.type === "moveVertex") {
        if (!pts[action.index]) return false;
        pts[action.index] = [round2(action.point[0]), round2(action.point[1])];
      } else if (action.type === "insertVertex") {
        const a = pts[action.after], b = pts[(action.after + 1) % pts.length];
        const p = action.point || [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2];
        pts.splice(action.after + 1, 0, [round2(p[0]), round2(p[1])]);
      } else {
        if (pts.length <= 3) return false;
        pts.splice(action.index, 1);
      }
      P.setManualGeometry(region, { ...region.geometry, definition: def });
      const what = { moveVertex: "Move", insertVertex: "Add", deleteVertex: "Remove" }[action.type];
      return `${what} vertex of ${regionName(region)}`;
    }
    case "deleteRegion": {
      doc.regions = doc.regions.filter((r) => r.id !== region.id);
      for (const o of doc.operations) o.regionIds = o.regionIds.filter((id) => id !== region.id);
      return `Delete ${regionName(region)}`;
    }
    case "renameProject": {
      const name = String(action.name ?? "").trim();
      if (!name) return false;
      P.setOverride(doc, "name", name);
      return "Rename project";
    }
    default:
      throw new Error(`Unknown action ${action.type}`);
  }
}

// After the last operation of the same setup, or after a given operation.
function insertOperation(doc, op, afterId) {
  let at = afterId ? doc.operations.findIndex((o) => o.id === afterId) : -1;
  if (at < 0) {
    doc.operations.forEach((o, i) => { if (o.setupId === op.setupId) at = i; });
  }
  doc.operations.splice(at + 1, 0, op);
}

// The tool the demo would choose: among the library's tools of the right type (largest that
// fits first), the first one with no toolProblems for any of the features. null when none
// qualifies; callers must then say so, never fall back to an unsuitable tool.
export function defaultTool(ctx, kind, featureIds, extraLimits = [], setup = null) {
  const features = featureIds.map((id) => ctx.feature(id)).filter((f) => f && !f.missing);
  const frameOf = (f) => (setup || ctx.doc.setups.find((s) => setupSide(s) === f.side))?.frame;
  const fits = (tool) => tool && features.every((f) => !frameOf(f) || !toolProblems(kind, tool, f, frameOf(f)).length);
  const pool = ctx.tools;
  if (kind === "drill" && features[0]?.dims?.diameter) {
    const tool = suggestTool("drill", { diameter: features[0].dims.diameter }, pool);
    return fits(tool) ? tool : null;
  }
  if (kind === "thread") {
    const tool = suggestTool("thread", { pitch: features[0]?.dims?.pitch ?? null }, pool);
    return fits(tool) ? tool : null;
  }
  const limits = [...features.map((f) => fitLimit(f)), ...extraLimits].filter((v) => v != null);
  const max = limits.length ? Math.min(...limits) : Infinity;
  const types = KINDS[kind]?.tools || [];
  const candidates = pool.filter((t) => types.includes(t.type) && (kind === "facing" || t.type !== "face_mill") && t.diameter <= max + 1e-9)
    .sort((a, b) => b.diameter - a.diameter);
  return candidates.find(fits) || null;
}

// Why a tool cannot machine feature f as this kind of operation from a setup with this frame:
// one short reason per violated constraint (type, reach, width, corners, bore, drill size,
// pitch), empty when it can. The thresholds are the demo checks' own, so a suggestion never
// proposes an assignment that the next check would flag.
export function toolProblems(kind, tool, f, frame) {
  if (!tool) return ["no tool"];
  const out = [];
  const d = f.dims || {};
  const g = featureInSetup(f, frame);
  const depth = g.top - g.bottom;
  if (!KINDS[kind]?.tools.includes(tool.type)) out.push(`a ${tool.type.replace(/_/g, " ")} cannot ${kind}`);
  if (["pocket", "contour", "bore", "drill"].includes(kind) && depth > tool.flute + 1e-9) out.push(`its ${tool.flute} mm flutes are shorter than the ${round2(depth)} mm depth`);
  if (kind === "pocket" && d.minWidth && tool.diameter >= d.minWidth) out.push(`it is wider than the ${d.minWidth} mm pocket`);
  if (kind === "pocket" && d.cornerRadius && tool.diameter / 2 > d.cornerRadius + 1e-9) out.push(`it is larger than the R${d.cornerRadius} corners`);
  if (kind === "bore" && d.diameter && tool.diameter >= d.diameter) out.push(`it is not smaller than the ⌀${d.diameter} bore`);
  if (kind === "drill" && d.diameter && Math.abs(tool.diameter - d.diameter) > 0.05) out.push(`it drills ⌀${tool.diameter}, the hole is ⌀${d.diameter}`);
  if (kind === "thread" && d.pitch && (d.pitch < tool.minPitch || d.pitch > tool.maxPitch)) out.push(`its pitch range ${tool.minPitch}–${tool.maxPitch} mm excludes ${d.pitch} mm`);
  if (f.family === "counterbore" && ["bore", "pocket"].includes(kind) && d.diameter && tool.diameter > 0.7 * d.diameter + 1e-9) out.push(`it is too large for the ⌀${d.diameter} counterbore`);
  return out;
}

// The largest tool diameter that suits a feature: under its width, and within its corners.
export function fitLimit(feature) {
  const d = feature.dims || {};
  const limits = [];
  if (d.minWidth) limits.push(d.minWidth - 0.5);
  if (d.cornerRadius && feature.family === "pocket") limits.push(2 * d.cornerRadius);
  if (feature.family === "counterbore") limits.push(d.diameter * 0.7);
  return limits.length ? Math.min(...limits) : null;
}

// Fewer vertices for an outline sampled from arcs: about 16, enough to see and few enough to edit.
function simplify(loop) {
  if (loop.length <= 16) return loop;
  const step = Math.ceil(loop.length / 16);
  return loop.filter((_, i) => i % step === 0);
}

const LABELS = { tool: "tool", strategy: "strategy", spindleRpm: "spindle speed", feed: "feed", plunge: "plunge feed", stepdown: "stepdown", stepover: "stepover", peck: "peck", pitch: "helix pitch", stockToLeave: "stock to leave" };
const label = (key) => LABELS[key] || key;

export { opKind, param, setupSide };
