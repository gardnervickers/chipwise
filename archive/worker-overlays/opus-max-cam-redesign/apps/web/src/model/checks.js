// What the displayed engine outcome establishes, each with its own scope. There is no combined
// "verified" state: clear, not configured, not checked and not generated stay distinct.
import { fmtInt, opTitle, isRelationFeature, featureTitle } from "./labels.js";

const STATUS = {
  generated: { text: "Generated", tone: "ok" },
  uncertain: { text: "Uncertain", tone: "warn" },
  refused: { text: "Refused", tone: "bad" },
  blocked: { text: "Not generated", tone: "bad" },
  skipped: { text: "Skipped", tone: "warn" },
  unavailable: { text: "Unavailable", tone: "warn" },
  failed: { text: "Failed", tone: "bad" },
  queued: { text: "Not generated", tone: "unk" },
};
export const outcomeStatus = (outcome) => (outcome ? STATUS[outcome.status] ?? { text: String(outcome.status).replace(/_/g, " "), tone: "warn" } : null);
export const outcomeOf = (result, opId) => result?.operationOutcomes?.find((outcome) => outcome.id === opId) ?? null;

// What a displayed result produced, independent of its freshness: "complete" only when every
// operation generated and a program was posted. A refused or partial result is still the
// current accepted outcome; it just must never read as a success.
export function resultSummary(result) {
  if (!result) return null;
  const outcomes = result.operationOutcomes ?? [];
  const count = (...statuses) => outcomes.filter((o) => statuses.includes(o.status)).length;
  const refused = count("refused", "failed"), notGenerated = count("blocked", "queued"), uncertain = count("uncertain");
  const posted = (result.programs ?? []).length > 0;
  const complete = result.status === "complete" && posted && outcomes.every((o) => o.status === "generated");
  const kind = complete ? "complete" : refused ? "refused" : "partial";
  const parts = [refused && `${refused} refused`, notGenerated && `${notGenerated} not generated`, uncertain && `${uncertain} uncertain`, !posted && "nothing posted"].filter(Boolean);
  return { kind, refused, notGenerated, uncertain, posted, text: parts.join(", "), tone: complete ? "ok" : refused || !posted ? "bad" : "warn" };
}

// Engine free text for display: decimals with 3+ places are shown to 2 places with trailing zeros
// trimmed ("3.4034 mm" -> "3.4 mm", "(97.0000, 32.0000)" -> "(97, 32)"). The raw text is kept
// separately for tooltips and the Developer panel.
export function roundForDisplay(text) {
  return String(text ?? "").replace(/(-?\d+\.\d{3,})/g, (match) => {
    const value = Number(match);
    if (!Number.isFinite(value)) return match;
    const fixed = value.toFixed(2).replace(/\.?0+$/, "");
    return fixed === "-0" ? "0" : fixed;
  });
}
export const sentence = (text) => { const t = String(text ?? "").trim(); return t ? t[0].toUpperCase() + t.slice(1) : t; };

// Setup notes: the engine's per-operation advice a machinist acts on before running (support
// under drilled holes, holding by the web, ...). Advice, not check failures.
export function setupNotes(result) {
  const { byOp } = engineNotes(result);
  const out = [];
  for (const [opId, list] of byOp) for (const raw of list) out.push({ opId, raw, text: sentence(roundForDisplay(raw)) });
  return out;
}

// Native archive diagnostic events (metadata.events), as recorded: trial Violation/Uncertain checks
// before a motion was pushed. Not necessarily committed motion. `cursor` is seekable only when the
// engine marks the event reconstructible; witnesses are setup-mm tips transformed by the caller.
export function simulationEvents(events = []) {
  return events.map((event) => {
    // Fixture/holder findings live in check.report; stock-contact findings in their own
    // check.stock_contact scope. They stay separate; neither is a target-gouge result.
    const report = event?.check?.report ?? {};
    const findings = report.findings ?? [];
    const stockFindings = event?.check?.stock_contact?.findings ?? [];
    const status = String(event?.check?.status ?? report.status ?? findings.find((f) => f?.status)?.status ?? stockFindings[0]?.status ?? "uncertain").toLowerCase();
    const objects = [...new Set(findings.map((f) => f?.object_id).filter(Boolean))];
    const parts = [...new Set(findings.map((f) => f?.part).filter(Boolean))];
    const witnessOf = (f) => f?.witness?.tip_mm ?? f?.finding?.witness?.tip_mm;
    const witnesses = [...findings, ...stockFindings].map(witnessOf).filter((p) => Array.isArray(p) && p.length === 3 && p.every(Number.isFinite));
    const scope = objects.length ? `${parts.length ? `${parts.join("/")} ` : ""}contact with ${objects.join(", ")}` : stockFindings.length ? "stock contact" : "check";
    return { id: event.id, tone: status.includes("violation") ? "bad" : "warn", status, scope, objects, parts,
      curve: event.motion?.curve ?? null, motionId: event.motionId ?? null,
      opId: event.operationId ?? null, toolId: event.toolId ?? null, kind: event.motion?.kind ?? null,
      reconstructible: event.reconstructible === true, beforeCompleted: Number.isSafeInteger(event.beforeCompleted) ? event.beforeCompleted : null,
      witnesses, raw: event };
  });
}

// Engine log lines are "operation-<id>: advice". Keep them per operation, verbatim.
export function engineNotes(result) {
  const byOp = new Map();
  const general = [];
  for (const line of result?.log ?? []) {
    const text = String(line);
    const match = /^(operation-[^:\s]+):\s*(.+)$/s.exec(text);
    if (match) { if (!byOp.has(match[1])) byOp.set(match[1], []); byOp.get(match[1]).push(match[2]); }
    else general.push(text);
  }
  return { byOp, general };
}

export const COVERAGE_SCOPE = {
  "fixture_constrained_remaining_material_unverified": "Paths are kept clear of the fixtures; material they leave is not verified",
  "requested-operation": "As requested; remaining material is not verified",
  "roughing-with-allowances-and-web": "Roughing with allowances and a web, not a finished surface",
};

function fixtureCheck(document, result, program) {
  const setup = document.setups.find((entity) => entity.id === program.setup);
  const expected = setup?.fixtures?.length ?? 0;
  const v = program.verification ?? {};
  const motions = program.motions ?? 0;
  if (!expected) return { tone: "unk", value: "No fixtures", text: "This setup has no modeled fixtures, so no fixture check was established." };
  const clear = motions > 0 && v.clearMotions === motions && v.uncertainMotions === 0 && v.fixtureBodies === expected;
  if (clear && result.status === "complete") {
    return { tone: "ok", value: "No contact", text: `${fmtInt(motions)} of ${fmtInt(motions)} posted motions clear of the ${expected} modeled fixture solids, full tool assembly.` };
  }
  if (clear) {
    return { tone: "warn", value: "Partial", text: `The posted part (${fmtInt(motions)} motions) is clear of the ${expected} fixture solids. Operations that were not generated were not checked.` };
  }
  return { tone: "warn", value: "Not established", text: `${fmtInt(v.clearMotions ?? 0)} of ${fmtInt(motions)} motions clear, ${fmtInt(v.uncertainMotions ?? 0)} uncertain, ${v.fixtureBodies ?? "?"} of ${expected} solids checked.` };
}

const CHECK_WORDS = { passed: "Passed", failed: "Failed", not_checked: "Not checked", not_configured: "Not configured", unavailable_python_decoder: "Not in browser build" };

// Readiness rows for the Program workspace. `freshness` describes the displayed outcome.
export function readiness({ document, result, freshness }) {
  const rows = [];
  const fresh = {
    recorded: { tone: "unk", value: "Recorded", text: "Real engine output recorded for exactly this project content, not generated in this session." },
    current: { tone: "ok", value: "Current", text: "Generated in this session for the current project revision." },
    stale: { tone: "warn", value: "Out of date", text: "The project changed after the last result. Generate again." },
    pending: { tone: "unk", value: "Generating", text: "A generation is running for the current revision." },
    failed: { tone: "bad", value: "Failed", text: "The last generation for this revision failed." },
    never: { tone: "unk", value: "Not generated", text: "Generate toolpaths to produce a program." },
  }[freshness] ?? { tone: "unk", value: "–", text: "" };
  // Current is a revision fact, not a success: a refused or partial current result says so.
  const summary = freshness === "current" ? resultSummary(result) : null;
  if (summary && summary.kind !== "complete") {
    Object.assign(fresh, { tone: summary.tone, value: summary.kind === "refused" ? "Current · refused" : "Current · partial",
      text: `Generated in this session for the current project revision, but not complete: ${summary.text}.` });
  }
  rows.push({ id: "fresh", title: "Toolpaths", ...fresh });
  if (!result || !["recorded", "current"].includes(freshness)) return rows;

  const outcomes = result.operationOutcomes ?? [];
  const generated = outcomes.filter((o) => o.status === "generated").length;
  const refused = outcomes.filter((o) => o.status === "refused").length;
  const notGenerated = outcomes.filter((o) => ["blocked", "queued"].includes(o.status)).length;
  const uncertain = outcomes.filter((o) => o.status === "uncertain").length;
  rows.push({ id: "ops", title: "Operations", tone: generated === outcomes.length ? "ok" : refused ? "bad" : "warn",
    value: `${generated} of ${outcomes.length}`,
    text: generated === outcomes.length ? "Every enabled operation produced posted motion." : [refused && `${refused} refused`, notGenerated && `${notGenerated} not generated after it`, uncertain && `${uncertain} uncertain`].filter(Boolean).join(", ") + "." });

  for (const program of result.programs ?? []) {
    rows.push({ id: `fixture:${program.setup}`, title: "Fixture collision check", ...fixtureCheck(document, result, program) });
    const checks = program.checks ?? {};
    rows.push({ id: "readback", title: "Motion readback", tone: checks.motion_readback === "passed" ? "ok" : "warn", value: CHECK_WORDS[checks.motion_readback] ?? "Not reported",
      text: "Posted NC re-read against the planned motion within declared tolerances." });
    rows.push({ id: "modal", title: "LinuxCNC modal readback", tone: checks.restricted_linuxcnc_modal_readback === "passed" ? "ok" : "warn", value: CHECK_WORDS[checks.restricted_linuxcnc_modal_readback] ?? "Not reported",
      text: `${fmtInt(checks.lines_checked)} lines in the restricted LinuxCNC subset.` });
    const material = program.verification?.remainingMaterial;
    rows.push({ id: "material", title: "Part gouge and remaining material", tone: material === "configured_reports" ? "ok" : "unk",
      value: material === "configured_reports" ? "Reported" : "Not configured", text: "No target-part check is configured, so gouging and leftover material are unknown." });
    rows.push({ id: "intent", title: "Whole-program intent", tone: "unk", value: CHECK_WORDS[checks.general_whole_program_intent] ?? "Not checked",
      text: "The general intent checker does not run in the browser." });
    rows.push({ id: "controller", title: "Controller and machine", tone: "unk", value: CHECK_WORDS[checks.controller_execution] ?? "Not checked",
      text: "Not run on a controller or a machine. Acceleration, tool changes and physical setup are outside these checks." });
  }
  const exp = result.export ?? {};
  rows.push({ id: "export", title: "Export", tone: exp.eligible ? "ok" : "bad", value: exp.eligible ? "Eligible" : "Blocked",
    text: exp.eligible ? `LinuxCNC, ${exp.units ?? "mm"}.` : sentence((exp.blockedReasons ?? []).join("; ")) || "The engine did not allow export." });
  return rows;
}

// Actionable problems. Each has a target the UI can select. Advice (engine notes) is separate.
export function problems({ document, result, freshness, opsById }) {
  const list = [];
  if (freshness === "stale") list.push({ id: "stale", tone: "warn", workspace: "toolpaths", title: "No current toolpaths", text: "The project changed or the last run was cancelled. Generate to see toolpaths for the current project.", action: "generate" });
  if (freshness === "failed") list.push({ id: "failed", tone: "bad", workspace: "toolpaths", title: "Generation failed", text: "See the operation list for details.", action: "generate" });
  const showing = result && ["recorded", "current"].includes(freshness);
  if (showing) {
    for (const outcome of result.operationOutcomes ?? []) {
      const op = opsById.get(outcome.id);
      const name = op ? opTitle(document, op, result) : "An operation";
      if (outcome.status === "refused") list.push({ id: `refused:${outcome.id}`, tone: "bad", workspace: "toolpaths", title: `${name} was refused`, text: sentence(roundForDisplay(outcome.reason ?? "The engine refused this operation.")), raw: outcome.reason ?? null, target: { kind: "operation", id: outcome.id } });
      else if (outcome.status === "blocked") list.push({ id: `blocked:${outcome.id}`, tone: "bad", workspace: "toolpaths", title: `${name} was not generated`, text: sentence(roundForDisplay(outcome.reason ?? "A previous operation was refused.")), raw: outcome.reason ?? null, target: { kind: "operation", id: outcome.id } });
      else if (outcome.status === "uncertain") list.push({ id: `uncertain:${outcome.id}`, tone: "warn", workspace: "toolpaths", title: `${name} has uncertain motion`, text: `${fmtInt(outcome.uncertain)} motions could not be cleared by the continuous check.`, target: { kind: "operation", id: outcome.id } });
    }
    if (result.export && !result.export.eligible) list.push({ id: "export", tone: "bad", workspace: "program", title: "Program can't be exported", text: sentence((result.export.blockedReasons ?? []).join("; ")) || "The engine did not allow export." });
  }
  // Features with no operation targeting them (assignment is not coverage, but no assignment is a gap).
  const targeted = new Set(document.operations.filter((op) => op.enabled).flatMap((op) => op.featureIds));
  for (const feature of document.features) {
    if (isRelationFeature(feature) || targeted.has(feature.id)) continue;
    list.push({ id: `unassigned:${feature.id}`, tone: "warn", workspace: "features", title: `${featureTitle(feature)} is not machined`, text: "No enabled operation targets this feature.", target: { kind: "feature", id: feature.id } });
  }
  return list;
}
