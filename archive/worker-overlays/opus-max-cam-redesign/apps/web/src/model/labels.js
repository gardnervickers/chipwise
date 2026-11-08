// Human names for project entities. Values are read through the project's own precedence
// (user, tool, auto) via effectiveValue; nothing here stores intent.
import { effectiveValue } from "../../project/index.js";

export const val = (entity, field) => (entity ? effectiveValue(entity, field)?.value : undefined);
export const originOf = (entity, field) => (entity ? effectiveValue(entity, field)?.origin ?? null : null);

export function fmt(value, digits = 3) {
  if (!Number.isFinite(value)) return "–";
  const fixed = Number(value).toFixed(digits);
  return fixed.includes(".") ? fixed.replace(/\.?0+$/, "") : fixed;
}
export const fmtInt = (value) => (Number.isFinite(value) ? Math.round(value).toLocaleString("en-US") : "–");
export const signed = (value, digits = 3) => (Number.isFinite(value) ? (value < 0 ? `−${fmt(-value, digits)}` : fmt(value, digits)) : "–");

export function fmtDuration(seconds) {
  if (!Number.isFinite(seconds)) return "–";
  const s = Math.max(0, Math.round(seconds));
  const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), r = s % 60;
  return h ? `${h}:${String(m).padStart(2, "0")}:${String(r).padStart(2, "0")}` : `${m}:${String(r).padStart(2, "0")}`;
}

const TOOL_TYPE = { end_mill: "end mill", ball_mill: "ball mill", bull_mill: "bull-nose mill", drill: "drill", thread_mill: "thread mill", chamfer_mill: "chamfer mill", face_mill: "face mill", tap: "tap", reamer: "reamer" };
export const toolTypeName = (type) => TOOL_TYPE[type] ?? String(type ?? "tool").replace(/_/g, " ");
export const toolName = (tool) => (tool ? `⌀${fmt(tool.diameter)} ${toolTypeName(tool.type)}` : "No tool");
export const toolLabel = (tool) => (tool ? `T${tool.number} · ${toolName(tool)}` : "No tool");
export const toolShort = (tool) => (tool ? `T${tool.number} ⌀${fmt(tool.diameter)}` : "–");
export const toolById = (document, id) => document?.snapshots?.tools?.find((tool) => tool.id === id) ?? null;
// A captured tool ID (archive assembly, posted band, diagnostic) as the library names it: the
// accepted result's own tool table first (what the program was posted with), then the project's
// saved library. The ID is never altered; one neither library knows is shown as it is.
export const toolFor = (document, result, id) => (id ? result?.tools?.find((tool) => tool.id === id) ?? toolById(document, id) : null);
export const toolTag = (document, result, id) => { const tool = toolFor(document, result, id); return tool ? toolShort(tool) : id ? String(id) : "–"; };

// Tools the project offers for an operation kind (display filter only; the engine decides feasibility).
const KIND_TOOL_TYPES = { facing: ["end_mill", "face_mill", "bull_mill"], roughing: ["end_mill", "bull_mill"], pocket: ["end_mill", "bull_mill"],
  contour: ["end_mill", "bull_mill"], holes: ["drill", "end_mill"], chamfer: ["chamfer_mill"], thread: ["thread_mill"] };
export function toolsForKind(document, kind) {
  const types = KIND_TOOL_TYPES[kind];
  return (document?.snapshots?.tools ?? []).filter((tool) => !types || types.includes(tool.type));
}

const KIND = { facing: "Facing", roughing: "Roughing", holes: "Holes", pocket: "Pocket", contour: "Contour", chamfer: "Chamfer", thread: "Thread milling", slot: "Slot", bore: "Bore" };
export const kindName = (kind) => KIND[kind] ?? (kind ? String(kind).replace(/_/g, " ").replace(/^./, (c) => c.toUpperCase()) : "Operation");
export const opKind = (op) => val(op, "kind");

// The tool an operation uses: the project's own value (user/tool/auto), else what the displayed
// engine result reports it used (the engine's choice). Never invented.
export function opTool(document, op, result) {
  const own = val(op, "toolId");
  if (own) return { tool: toolById(document, own), id: own, origin: originOf(op, "toolId") };
  const used = result?.cuttingData?.find((entry) => entry.operationId === op.id)?.toolId;
  if (used) return { tool: toolFor(document, result, used), id: used, origin: "engine" };
  return { tool: null, id: null, origin: null };
}

export function opTitle(document, op, result) {
  const kind = opKind(op);
  if (kind === "holes") {
    const diameter = val(op, "diameter");
    const count = (val(op, "centers") ?? []).length || op.featureIds.length;
    const { tool } = opTool(document, op, result);
    const verb = tool?.type === "drill" ? "Drill" : "Holes";
    return `${verb} ${count > 1 ? `${count} × ` : ""}⌀${fmt(diameter)}${val(op, "bottom") === "through" ? " through" : ""}`;
  }
  return kindName(kind);
}

export function opSubtitle(op) {
  const kind = opKind(op);
  if (kind === "facing") return `Stock top to Z ${signed(val(op, "floor_z"))}`;
  if (kind === "roughing") {
    const web = val(op, "web_mm");
    return `Around the part to Z ${signed(val(op, "floor_z"))}${Number.isFinite(web) ? ` · ${fmt(web)} mm web` : ""}`;
  }
  if (kind === "holes") return `Z ${signed(val(op, "top_z"))} to ${signed(val(op, "bottom_z"))}`;
  if (kind === "pocket" || kind === "contour") return `${Number.isFinite(val(op, "top_z")) ? `Z ${signed(val(op, "top_z"))}` : "Stock top"} to ${signed(val(op, "floor_z"))} · manual region`;
  return "";
}

// ---- features

export const featureKind = (feature) => val(feature, "kind");
export const isRelationFeature = (feature) => featureKind(feature) === "hole_patterns";

// A manual region's name from the operation that machines it (pocket or contour).
export function regionTitle(document, region) {
  const op = document.operations.find((o) => o.regionIds?.includes(region.id));
  const kind = op ? opKind(op) : null;
  return kind === "pocket" ? "Manual pocket region" : kind === "contour" ? "Manual contour region" : "Manual region";
}

export function featureTitle(feature) {
  const kind = featureKind(feature);
  const record = val(feature, "record") ?? feature.geometry?.definition ?? {};
  if (kind === "holes" || kind === "hole") {
    const diameter = val(feature, "diameter") ?? record.diameter;
    return `Hole ⌀${fmt(diameter)}${(val(feature, "bottom") ?? record.bottom) === "through" ? " through" : ""}`;
  }
  if (kind === "hole_patterns") return `Hole pattern · ${(record.holes ?? []).length} holes`;
  return kindName(kind);
}

// Setup coordinates of a model point: p_setup = R (p_model - origin), R rows = frame axes.
export function toSetup(frame, point) {
  const d = [0, 1, 2].map((k) => point[k] - frame.origin[k]);
  return [frame.xAxis, frame.yAxis, frame.zAxis].map((axis) => axis[0] * d[0] + axis[1] * d[1] + axis[2] * d[2]);
}
export function toModel(frame, point) {
  return [0, 1, 2].map((k) => frame.origin[k] + frame.xAxis[k] * point[0] + frame.yAxis[k] * point[1] + frame.zAxis[k] * point[2]);
}

// Detected location of a feature in the setup frame (manual definitions are already setup-local).
export function featureLocation(feature, setup) {
  const definition = feature.geometry?.definition;
  if (definition?.kind === "hole" && Array.isArray(definition.center)) return [definition.center[0], definition.center[1], definition.top_z];
  const record = val(feature, "record");
  if (Array.isArray(record?.location) && setup?.frame) return toSetup(setup.frame, record.location);
  return null;
}

export function featureStatus(feature) {
  if (feature.detectionStatus && feature.detectionStatus !== "current") return { tone: "warn", text: feature.detectionStatus === "missing" ? "Missing in source" : "Ambiguous match" };
  if (feature.geometry?.selection === "manual") return { tone: "accent", text: "Added by you" };
  const edited = Object.values(feature.values ?? {}).some((layers) => Object.hasOwn(layers, "user"));
  return edited ? { tone: "accent", text: "Edited" } : { tone: "", text: "Detected" };
}

export const stockOf = (setup) => val(setup, "stock");
export const setupName = (setup) => {
  const name = val(setup, "name");
  return name ? `Setup ${name}` : "Setup";
};
