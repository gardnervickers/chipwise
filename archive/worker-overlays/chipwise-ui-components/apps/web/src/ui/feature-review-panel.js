// Feature review panel for the Features workspace: source recognition evidence, unclaimed faces,
// project bindings and the owner-supplied feature-edit descriptor. Renders an HTML string from the
// owner's view model and reports clicks and typing as intents; it keeps no state of its own.
//
// It decides nothing about recognition, identity, freshness or edits. Source ids keep their type
// and travel with their full source-qualified catalog key; duplicate ids are ambiguous and never
// selected; missing reports read "not supplied". Edit payloads carry the descriptor's opaque token
// unchanged, and the owner forwards them to featureEdits.apply. Controls use data-cw-* attributes
// only, so main.js's own delegated handlers never see them.

const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
const list = (a) => (Array.isArray(a) ? a : []);
const isObj = (v) => v !== null && typeof v === "object" && !Array.isArray(v);
const validId = (v) => (typeof v === "string" && v.length > 0) || (Number.isSafeInteger(v) && v >= 0);
const idKey = (v) => `${typeof v}:${String(v)}`;
const vec = (v) => Array.isArray(v) && v.length > 0 && v.every((x) => typeof x === "number" && Number.isFinite(x));

const FILTERS = [["all", "All"], ["review", "Needs review"], ["unclaimed", "Unclaimed faces"], ["authored", "Authored"]];
const FILTER_IDS = FILTERS.map(([f]) => f);
const REPORTS = [["refused", "Refused"], ["unexplained", "Unexplained"], ["unproved", "Unproved"]];
const STRENGTH = {
  recorded_artifact_identity: "recorded artifact identity",
  recorded_build_identity: "recorded build identity, not artifact identity",
  declared_loader_version_only: "declared loader version only, not artifact identity",
  source_identity_only: "source identity only, no extractor identity",
};
const ORIGIN = { auto: "auto", tool: "tool", user: "yours", source: "source" };
const FIELD_TYPES = ["number", "point2", "ring", "rings", "select", "tool-id", "text"];
const NO_PROOF = "Recognition is the extractor's assertion: not independent proof, and not machining, coverage or check completion.";

// ---- formatting --------------------------------------------------------------------------------

const fmt = (v) => (Number.isInteger(v) ? String(v) : String(Number(v.toFixed(4))));
function show(v) {
  if (v === null || v === undefined) return "none";
  if (typeof v === "number") return Number.isFinite(v) ? fmt(v) : String(v);
  if (typeof v === "boolean") return v ? "yes" : "no";
  if (typeof v === "string") return v;
  if (vec(v)) return `(${v.map(fmt).join(", ")})`;
  if (Array.isArray(v)) return `${v.length} entr${v.length === 1 ? "y" : "ies"}`;
  const json = JSON.stringify(v);
  return json.length > 120 ? `${json.slice(0, 117)}…` : json;
}
const faceName = (id) => (typeof id === "number" ? `Face ${id}` : `Face "${id}"`);
const idType = (id) => (typeof id === "number" ? "number" : "string");

// ---- field parsing (shared by render, for errors, and bind, for the payload) -------------------

const NUM = /^[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?$/;
function number(text) {
  const t = String(text ?? "").trim();
  if (!NUM.test(t)) return null;
  const v = Number(t);
  return Number.isFinite(v) ? v : null;
}
// A ring vertex is [x, y] or [x, y, bulge]; only shape is checked here, geometry by the backend.
function vertexOf(line) {
  const parts = line.trim().split(/[\s,]+/);
  if (parts.length !== 2 && parts.length !== 3) return null;
  const p = parts.map(number);
  return p.every((x) => x !== null) ? p : null;
}
function ringOf(text) {
  const lines = text.split("\n").filter((l) => l.trim());
  const points = [];
  for (const [n, line] of lines.entries()) {
    const p = vertexOf(line);
    if (!p) return { error: `Line ${n + 1} is not "x, y" or "x, y, bulge"` };
    points.push(p);
  }
  return points.length ? { value: points } : { error: 'Enter at least one vertex, one "x, y" per line' };
}
const optionValue = (o) => (isObj(o) && "value" in o ? o.value : o);
const optionLabel = (o) => (isObj(o) && "label" in o && o.label != null ? String(o.label) : show(optionValue(o)));
// Choice lists: always for select; for tool-id only when the descriptor supplies an options array
// (an empty array means the snapshot offers no saved tool, not "type anything").
const choices = (f) => (f.type === "select" ? (Array.isArray(f.options) ? f.options : []) : f.type === "tool-id" && Array.isArray(f.options) ? f.options : null);
const knownField = (f) => isObj(f) && typeof f.key === "string" && f.key.length > 0 && FIELD_TYPES.includes(f.type);
const noChoices = (f) => knownField(f) && choices(f)?.length === 0;
const editable = (f) => knownField(f) && !noChoices(f);
// A field that stops the action from being submitted: unknown type, or a required list with no choices.
const blocking = (f) => !knownField(f) || (noChoices(f) && f.required === true);
const bound = (v) => (typeof v === "number" && Number.isFinite(v) ? v : null);

// spec = { type, required, options?: [raw JSON strings], min?, max? }. Returns { value } | { empty } | { error }.
function parseField(spec, raw) {
  const t = spec.type;
  if (t === "point2") {
    const [x, y] = Array.isArray(raw) ? raw.map((s) => String(s ?? "")) : ["", ""];
    if (!x.trim() && !y.trim()) return { empty: true };
    const p = [number(x), number(y)];
    return p.every((v) => v !== null) ? { value: p } : { error: "Enter X and Y as finite numbers" };
  }
  const text = typeof raw === "string" ? raw : "";
  if (t === "rings") {
    const blocks = text.split(/\n\s*\n/).filter((b) => b.trim());
    const rings = [];
    for (const [n, block] of blocks.entries()) {
      const r = ringOf(block);
      if (r.error) return { error: `Ring ${n + 1}: ${r.error}` };
      rings.push(r.value);
    }
    return { value: rings };
  }
  if (!text.trim()) return { empty: true };
  if (t === "number") {
    const v = number(text);
    if (v === null) return { error: "Enter a finite number" };
    if (spec.min != null && v < spec.min) return { error: `Must be at least ${fmt(spec.min)}` };
    if (spec.max != null && v > spec.max) return { error: `Must be at most ${fmt(spec.max)}` };
    return { value: v };
  }
  if (t === "ring") return ringOf(text);
  if (spec.options) {
    if (!spec.options.includes(text)) return { error: "Choose one of the listed options" };
    try { return { value: JSON.parse(text) }; } catch { return { error: "Choose one of the listed options" }; }
  }
  return { value: text.trim() };
}
function parseAll(specs, raw) {
  const values = {}, errors = {};
  for (const spec of specs) {
    const r = parseField(spec, raw?.[spec.key]);
    if (r.error) errors[spec.key] = r.error;
    else if (r.empty) { if (spec.required) errors[spec.key] = "Required"; }
    else values[spec.key] = r.value;
  }
  return { ok: !Object.keys(errors).length, values, errors };
}
const specOf = (f) => ({ key: f.key, type: f.type, required: f.required === true,
  options: choices(f)?.map((o) => JSON.stringify(optionValue(o))) ?? null, min: bound(f.min), max: bound(f.max) });

const isVertex = (p) => vec(p) && (p.length === 2 || p.length === 3);
const ringText = (r) => r.map((p) => p.join(", ")).join("\n");
function initialRaw(f) {
  const v = f.value;
  if (f.type === "point2") return vec(v) && v.length === 2 ? v.map(String) : ["", ""];
  if (f.type === "number") return typeof v === "number" && Number.isFinite(v) ? String(v) : "";
  if (f.type === "ring") return Array.isArray(v) && v.every(isVertex) ? ringText(v) : "";
  if (f.type === "rings") return Array.isArray(v) && v.every((r) => Array.isArray(r) && r.every(isVertex)) ? v.map(ringText).join("\n\n") : "";
  if (choices(f)) return v === undefined || v === null ? "" : JSON.stringify(v);
  return v === undefined || v === null ? "" : String(v);
}

// ---- catalog index -----------------------------------------------------------------------------

function indexCatalog(vm) {
  const catalog = isObj(vm?.catalog) ? vm.catalog : {};
  const features = list(catalog.features).filter(isObj);
  const faces = list(catalog.faces).filter(isObj);
  const group = (items) => {
    const m = new Map();
    for (const item of items) { const k = idKey(item.id); if (!m.has(k)) m.set(k, []); m.get(k).push(item); }
    return m;
  };
  const featuresById = group(features), facesById = group(faces);
  const labels = isObj(vm?.labels) ? vm.labels : {};
  const labelOf = (f) => String(labels[f.key]?.label || f.family || "feature");
  const detailOf = (f) => (labels[f.key]?.detail != null ? String(labels[f.key].detail) : vec(f.record?.location) ? `at ${show(f.record.location)}` : "");
  const sameLabel = new Map();
  for (const f of features) { const l = labelOf(f); sameLabel.set(l, [...(sameLabel.get(l) || []), f]); }
  const issues = list(catalog.issues).filter(isObj);
  // Project overlays attach to a source row only when the binding resolves to exactly one row.
  const evidence = list(vm?.projectEvidence).filter(isObj);
  const projectByKey = new Map(), authored = [], unbound = [];
  for (const e of evidence) {
    if (e.origin === "manual") { authored.push(e); continue; }
    const targets = list(e.sourceFeatures).filter((s) => s?.status === "resolved" && featuresById.get(idKey(s.id))?.length === 1);
    if (targets.length) for (const s of targets) { const f = featuresById.get(idKey(s.id))[0]; projectByKey.set(f.key, [...(projectByKey.get(f.key) || []), e]); }
    else unbound.push(e);
  }
  return { catalog, features, faces, featuresById, facesById, labelOf, detailOf, sameLabel, issues, projectByKey, authored, unbound, evidenceAvailable: Array.isArray(vm?.projectEvidence) };
}

const ambiguousFeature = (ix, f) => !validId(f.id) || typeof f.id !== "string" || ix.featuresById.get(idKey(f.id)).length > 1;
const ambiguousFace = (ix, face) => !validId(face.id) || ix.facesById.get(idKey(face.id)).length > 1;
const projectNeedsReview = (e) => e.bindingStatus !== "resolved" || e.detectionStatus !== "current";
function featureNeedsReview(ix, f) {
  return ambiguousFeature(ix, f) || list(f.unresolvedFaceIds).length > 0
    || list(f.members).some((m) => ix.featuresById.get(idKey(m))?.length !== 1)
    || ix.issues.some((i) => i.featureId === f.id)
    || (ix.projectByKey.get(f.key) || []).some(projectNeedsReview);
}
const unclaimed = (face) => !list(face.featureIds).length;

// ---- render ------------------------------------------------------------------------------------

/** vm: see apps/web/feature-review-demo/API.md. */
export function renderFeatureReviewPanel(vm) {
  const ix = indexCatalog(vm);
  const view = isObj(vm?.view) ? vm.view : {};
  const filter = FILTER_IDS.includes(view.filter) ? view.filter : "all";
  const query = typeof view.query === "string" ? view.query : "";
  const q = query.trim().toLowerCase();
  const hit = (...parts) => !q || parts.join(" ").toLowerCase().includes(q);
  const sel = selectionOf(vm?.selection, ix);
  const fk = occurrence();

  const featureRows = ix.features.filter((f) => (filter === "all" || (filter === "review" && featureNeedsReview(ix, f)))
    && hit(ix.labelOf(f), ix.detailOf(f), f.id, f.family));
  const faceRows = ix.faces.filter((face) => (filter === "unclaimed" ? unclaimed(face) : filter === "all" ? unclaimed(face) : filter === "review" ? ambiguousFace(ix, face) : false)
    && hit(faceName(face.id), face.descriptor?.kind));
  const authoredRows = [...ix.authored, ...ix.unbound].filter((e) => (filter === "all" || filter === "authored" || (filter === "review" && projectNeedsReview(e)))
    && hit(e.id, entityLabel(e)));
  const families = [...new Set(featureRows.map((f) => String(f.family)))];
  const shownKeys = new Set([...featureRows.map((f) => f.key), ...faceRows.map((f) => f.key), ...authoredRows.map((e) => `project:${e.id}`)]);

  const lists = [
    faceRows.length ? section(`${filter === "review" ? "Faces with duplicate source IDs" : "Unclaimed faces"} (${faceRows.length})`,
      filter === "review" ? "" : "No supplied feature relation. This says nothing about whether the face can be machined.",
      faceRows.map((face) => faceRow(ix, face, sel, fk)).join("")) : "",
    ...families.map((fam) => section(`Source recognition · ${fam}`, "", featureRows.filter((f) => String(f.family) === fam).map((f) => featureRow(ix, f, sel, fk)).join(""))),
    filter === "all" ? annotationsSection(ix) : "",
    authoredRows.length || filter === "authored" ? section("Authored in this project", ix.evidenceAvailable ? "" : "Project evidence was not supplied.",
      authoredRows.map((e) => authoredRow(ix, e, sel, fk)).join("") || `<p class="cw-feature-empty">No authored features.</p>`) : "",
  ].join("");

  return `<div class="cw-feature" role="region" aria-label="Feature review">
    ${header(vm, ix)}
    <div class="cw-feature-tools">
      <input type="search" class="cw-feature-search" data-cw-feature-query data-fk="cwf:query" value="${esc(query)}" placeholder="Search label, ID, family" aria-label="Search features and faces">
      <div class="cw-feature-filters" role="group" aria-label="Filter">${FILTERS.map(([id, label]) => `<button type="button" class="cw-feature-filter${filter === id ? " cw-feature-on" : ""}" data-cw-feature-filter="${id}" data-fk="cwf:filter:${id}" aria-pressed="${filter === id}">${label}</button>`).join("")}</div>
    </div>
    ${selectionBar(ix, sel, shownKeys)}
    <div class="cw-feature-lists">${lists || `<p class="cw-feature-empty">Nothing matches this filter${q ? " and search" : ""}.</p>`}</div>
    ${detail(ix, sel, fk)}
    ${edits(vm, view, fk)}
    ${rerun(vm?.rerun)}
  </div>`;
}

// data-fk values must be unique even where source keys repeat; the ordinal is focus-only.
function occurrence() {
  const seen = new Map();
  return (base) => { const n = (seen.get(base) || 0) + 1; seen.set(base, n); return esc(n === 1 ? base : `${base}#${n}`); };
}

function header(vm, ix) {
  const b = isObj(ix.catalog.binding) ? ix.catalog.binding : {};
  const a = isObj(ix.catalog.accounting) ? ix.catalog.accounting : {};
  const hash = String(b.sourceHash || "").replace(/^sha256:/i, "");
  const strength = String(ix.catalog.bindingStrength || "not stated");
  const reports = isObj(ix.catalog.reports) ? ix.catalog.reports : {};
  const avail = (x) => (x?.availability === "supplied" ? "supplied" : "not supplied");
  const loops = avail(ix.catalog.loops), regions = avail(ix.catalog.regions);
  const mesh = isObj(ix.catalog.meshEvidence) ? ix.catalog.meshEvidence : {};
  const unresolved = list(a.unresolvedFaceReferences).length;
  return `<header class="cw-feature-head">
    <div class="cw-feature-source" title="${esc(b.sourceHash)}"><b>Source</b> <code>${esc(hash.slice(0, 12) || "unknown")}…</code> · part ${esc(b.partId ?? "?")}${b.loaderVersion != null ? ` · loader ${esc(b.loaderVersion)}` : ""}</div>
    <div class="cw-feature-strength">Binding: ${esc(STRENGTH[strength] || strength)}</div>
    ${vm?.provenance ? `<div class="cw-feature-prov">${esc(vm.provenance)}</div>` : ""}
    <dl class="cw-feature-counts">
      <dt>Faces supplied</dt><dd>${esc(a.suppliedFaces ?? ix.faces.length)}</dd>
      <dt>Features recognized</dt><dd>${esc(a.recognizedFeatures ?? ix.features.length)}</dd>
      <dt>No feature relation</dt><dd>${esc(list(a.unclaimedFaceIds).length)} faces</dd>
      <dt>Unresolved face refs</dt><dd class="${unresolved ? "cw-feature-warn" : ""}">${unresolved}</dd>
      <dt>Issues</dt><dd class="${ix.issues.length ? "cw-feature-warn" : ""}">${ix.issues.length}</dd>
      ${REPORTS.map(([k, label]) => `<dt>${label} report</dt><dd class="${reports[k]?.availability === "supplied" ? "" : "cw-feature-ns"}">${reports[k]?.availability === "supplied" ? esc(show(reports[k].value)) : "not supplied"}</dd>`).join("")}
      <dt>Loops · regions</dt><dd class="cw-feature-ns">${loops} · ${regions}</dd>
      <dt>Mesh</dt><dd>${esc(mesh.representation === "tessellated_approximation" ? "approximation" : mesh.representation || "not supplied")}${mesh.faceMapping ? ` · face mapping ${esc(String(mesh.faceMapping).replace(/_/g, " "))}` : ""}</dd>
    </dl>
    <p class="cw-feature-note">${NO_PROOF}</p>
  </header>`;
}

function section(title, note, body) {
  return `<section class="cw-feature-group"><h4 class="cw-feature-group-head">${esc(title)}</h4>${note ? `<p class="cw-feature-note">${esc(note)}</p>` : ""}${body}</section>`;
}

function selectButton({ kind, key, id, entity, label, sub, selected, available, reason, fk }) {
  const idAttrs = kind === "projectFeature" ? `data-cw-entity="${esc(entity)}"` : `data-cw-key="${esc(key)}" data-cw-id="${esc(String(id))}" data-cw-id-type="${idType(id)}"`;
  return `<button type="button" class="cw-feature-pick${selected ? " cw-feature-sel" : ""}" data-cw-feature-select="${kind}" ${idAttrs} data-cw-available="${available}" data-fk="${fk}" aria-pressed="${selected}"${available ? "" : " disabled"} title="${esc(available ? `Select ${label}` : reason)}">
    <span class="cw-feature-label">${esc(label)}</span>${sub ? `<span class="cw-feature-sub">${sub}</span>` : ""}</button>`;
}

const tag = (text, tone = "", title = "") => `<span class="cw-feature-tag${tone ? ` cw-feature-tag-${tone}` : ""}"${title ? ` title="${esc(title)}"` : ""}>${esc(text)}</span>`;

function featureRow(ix, f, sel, fk) {
  const amb = ambiguousFeature(ix, f);
  const label = ix.labelOf(f), detail = ix.detailOf(f);
  const same = ix.sameLabel.get(label);
  const ordinal = same.length > 1 ? `#${same.indexOf(f) + 1} of ${same.length} · ` : "";
  const unresolved = list(f.unresolvedFaceIds);
  const projects = ix.projectByKey.get(f.key) || [];
  const tags = [
    amb ? tag("duplicate source ID · ambiguous", "warn") : "",
    unresolved.length ? tag(`identity resolved · source evidence incomplete (${unresolved.length} face${unresolved.length === 1 ? "" : "s"})`, "warn") : "",
    ...projects.map((e) => tag(`project ${e.bindingStatus === "resolved" ? "bound" : String(e.bindingStatus)}${e.detectionStatus !== "current" ? ` · ${e.detectionStatus}` : ""}`, projectNeedsReview(e) ? "warn" : "", `Project feature ${e.id}`)),
    projects.some((e) => Object.values(e.fields || {}).some((v) => v?.origin === "user")) ? tag("yours", "user", "A value set by you in the project") : "",
  ].join("");
  const selected = sel.kind === "sourceFeature" && sel.count === 1 && sel.key === f.key;
  return `<div class="cw-feature-row${selected ? " cw-feature-row-sel" : ""}">
    ${selectButton({ kind: "sourceFeature", key: f.key, id: f.id, label, selected, available: !amb, reason: "Duplicate source ID: ambiguous, so it cannot be selected", fk: fk(`cwf:sf:${idKey(f.id)}`),
      sub: `${esc(ordinal)}<code>${esc(f.id)}</code>${detail ? ` · ${esc(detail)}` : ""}` })}
    ${tags ? `<div class="cw-feature-tags">${tags}</div>` : ""}
  </div>`;
}

function faceRow(ix, face, sel, fk) {
  const amb = ambiguousFace(ix, face);
  const d = isObj(face.descriptor) ? face.descriptor : {};
  const selected = sel.kind === "sourceFace" && sel.count === 1 && sel.key === face.key;
  return `<div class="cw-feature-row${selected ? " cw-feature-row-sel" : ""}">
    ${selectButton({ kind: "sourceFace", key: face.key, id: face.id, label: validId(face.id) ? faceName(face.id) : "Face without a valid ID", selected, available: !amb, reason: "Duplicate source face ID: ambiguous, so it cannot be selected", fk: fk(`cwf:face:${idKey(face.id)}`),
      sub: esc([d.kind, typeof d.area === "number" ? `${fmt(d.area)} mm²` : ""].filter(Boolean).join(" · ")) })}
    ${amb ? `<div class="cw-feature-tags">${tag("duplicate source ID · ambiguous", "warn")}</div>` : ""}
  </div>`;
}

const entityLabel = (e) => { const f = isObj(e.fields) ? e.fields : {}; return String(f.label?.value ?? f.name?.value ?? f.family?.value ?? "Project feature"); };

function authoredRow(ix, e, sel, fk) {
  const selected = sel.kind === "projectFeature" && sel.featureId === e.id;
  const manual = e.origin === "manual";
  return `<div class="cw-feature-row${selected ? " cw-feature-row-sel" : ""}">
    ${selectButton({ kind: "projectFeature", entity: e.id, label: entityLabel(e), selected, available: typeof e.id === "string" && e.id.length > 0, reason: "No project feature ID", fk: fk(`cwf:pf:${e.id}`),
      sub: `<code>${esc(e.id)}</code> · ${manual ? "authored by you" : "detected, no unique source match"}` })}
    <div class="cw-feature-tags">${tag(`binding ${e.bindingStatus}`, e.bindingStatus === "resolved" ? "" : "warn")}${e.detectionStatus !== "current" ? tag(String(e.detectionStatus), "warn") : ""}${e.authoredGeometry ? tag("manual geometry", "user") : ""}</div>
  </div>`;
}

function annotationsSection(ix) {
  const notes = list(ix.catalog.sourceExistingAnnotations);
  return section("In the source file", "Annotations already present in the source, kept separate from recognition and from your project.",
    notes.length ? notes.map((n) => `<div class="cw-feature-ann">${esc(show(n))}</div>`).join("") : `<p class="cw-feature-empty">None listed in this analysis.</p>`);
}

function selectionOf(s, ix) {
  if (!isObj(s)) return { kind: null };
  if (s.kind === "sourceFeature" || s.kind === "sourceFace") {
    const items = (s.kind === "sourceFeature" ? ix.features : ix.faces).filter((x) => x.key === s.key);
    return { kind: s.kind, key: s.key, count: items.length, item: items[0] };
  }
  if (s.kind === "projectFeature") {
    const item = [...ix.authored, ...ix.unbound, ...[...ix.projectByKey.values()].flat()].find((e) => e.id === s.featureId);
    return { kind: s.kind, featureId: s.featureId, count: item ? 1 : 0, item };
  }
  return { kind: null };
}

function selectionBar(ix, sel, shownKeys) {
  if (!sel.kind) return "";
  const clear = `<button type="button" class="cw-feature-x" data-cw-feature-clear data-fk="cwf:clear" title="Clear the selection" aria-label="Clear the selection">×</button>`;
  if (sel.count > 1) return `<div class="cw-feature-selbar cw-feature-warnbox">Selection is ambiguous: ${sel.count} source rows share this ID, so nothing is selected.${clear}</div>`;
  if (!sel.count) return `<div class="cw-feature-selbar cw-feature-warnbox">The selected ${sel.kind === "projectFeature" ? "project feature" : "source item"} is not in this catalog or project. The source, extractor or project may have changed.${clear}</div>`;
  const shownKey = sel.kind === "projectFeature" ? `project:${sel.featureId}` : sel.key;
  if (shownKeys.has(shownKey)) return "";
  const name = sel.kind === "sourceFeature" ? `${ix.labelOf(sel.item)} (${sel.item.id})` : sel.kind === "sourceFace" ? faceName(sel.item.id) : entityLabel(sel.item);
  return `<div class="cw-feature-selbar">Selected: ${esc(name)} <small>(hidden by the filter)</small>${clear}</div>`;
}

// ---- detail ------------------------------------------------------------------------------------

function faceChip(ix, ref, fk) {
  const matches = ix.facesById.get(idKey(ref.faceId)) || [];
  const role = ref.role && ref.role !== "faces" ? ` · ${ref.role}` : "";
  if (matches.length !== 1) return `<span class="cw-feature-chip cw-feature-chip-off" title="${esc(matches.length ? "Ambiguous face reference" : "Referenced face is not in the supplied faces")}">${esc(faceName(ref.faceId))}${esc(role)} · ${matches.length ? "ambiguous" : "unresolved"}</span>`;
  return `<button type="button" class="cw-feature-chip" data-cw-feature-select="sourceFace" data-cw-key="${esc(matches[0].key)}" data-cw-id="${esc(String(ref.faceId))}" data-cw-id-type="${idType(ref.faceId)}" data-cw-available="true" data-fk="${fk(`cwf:chip:${idKey(ref.faceId)}`)}">${esc(faceName(ref.faceId))}${esc(role)}</button>`;
}
function featureChip(ix, id, fk, suffix = "") {
  const matches = ix.featuresById.get(idKey(id)) || [];
  if (matches.length !== 1) return `<span class="cw-feature-chip cw-feature-chip-off">${esc(id)} · ${matches.length ? "ambiguous" : "unresolved"}</span>`;
  return `<button type="button" class="cw-feature-chip" data-cw-feature-select="sourceFeature" data-cw-key="${esc(matches[0].key)}" data-cw-id="${esc(id)}" data-cw-id-type="string" data-cw-available="true" data-fk="${fk(`cwf:chip:${idKey(id)}`)}">${esc(ix.labelOf(matches[0]))} <code>${esc(id)}</code>${esc(suffix)}</button>`;
}
const dl = (rows) => (rows.length ? `<dl class="cw-feature-dl">${rows.map(([k, v]) => `<dt>${esc(k)}</dt><dd>${v}</dd>`).join("")}</dl>` : "");

function projectBlock(e) {
  const fields = Object.entries(isObj(e.fields) ? e.fields : {});
  return `<div class="cw-feature-block"><h5>Project feature <code>${esc(e.id)}</code></h5>
    ${dl([["Origin", esc(e.origin === "manual" ? "authored by you" : "detected")], ["Binding", esc(e.bindingStatus)], ["Detection", esc(e.detectionStatus)],
      ...fields.map(([k, v]) => [k, v ? `${esc(show(v.value))} ${tag(ORIGIN[v.origin] || String(v.origin), v.origin === "user" ? "user" : v.origin === "auto" ? "auto" : "")}` : "none"])])}
  </div>`;
}

function detail(ix, sel, fk) {
  if (!sel.kind || sel.count !== 1) return "";
  const x = sel.item;
  if (sel.kind === "sourceFeature") {
    const unresolved = list(x.unresolvedFaceIds);
    const record = isObj(x.record) ? Object.entries(x.record) : [];
    return `<section class="cw-feature-detail"><h4>${esc(ix.labelOf(x))} <code>${esc(x.id)}</code></h4>
      <div class="cw-feature-block"><h5>Source recognition record · read-only</h5>${dl(record.map(([k, v]) => [k, esc(show(v))]))}</div>
      <div class="cw-feature-block"><h5>Referenced faces</h5><div class="cw-feature-chips">${list(x.references).map((r) => faceChip(ix, r, fk)).join("") || `<span class="cw-feature-ns">none supplied</span>`}</div>
        <p class="cw-feature-note">${unresolved.length ? `Source evidence incomplete: ${unresolved.length} referenced face${unresolved.length === 1 ? " is" : "s are"} unresolved, even though the feature ID resolves.` : list(x.references).length ? "Declared face references resolve. That is identity correspondence only." : "No face references supplied."} Independent proof: not established.</p></div>
      ${list(x.members).length ? `<div class="cw-feature-block"><h5>Members</h5><div class="cw-feature-chips">${list(x.members).map((m) => featureChip(ix, m, fk)).join("")}</div></div>` : ""}
      ${(ix.projectByKey.get(x.key) || []).map(projectBlock).join("")}
    </section>`;
  }
  if (sel.kind === "sourceFace") {
    const d = Object.entries(isObj(x.descriptor) ? x.descriptor : {}).filter(([k]) => k !== "id");
    const refs = list(x.featureReferences);
    return `<section class="cw-feature-detail"><h4>${esc(faceName(x.id))}</h4>
      <div class="cw-feature-block"><h5>Source surface descriptor · read-only</h5>${dl(d.map(([k, v]) => [k, esc(show(v))]))}</div>
      <div class="cw-feature-block"><h5>Features referencing it</h5><div class="cw-feature-chips">${refs.map((r) => featureChip(ix, r.featureId, fk, r.role && r.role !== "faces" ? ` · ${r.role}` : "")).join("") || `<span class="cw-feature-ns">No supplied feature relation</span>`}</div></div>
    </section>`;
  }
  return `<section class="cw-feature-detail"><h4>${esc(entityLabel(x))}</h4>${projectBlock(x)}
    ${list(x.sourceFeatures).length ? `<div class="cw-feature-block"><h5>Source features</h5><div class="cw-feature-chips">${list(x.sourceFeatures).map((s) => featureChip(ix, s.id, fk)).join("")}</div></div>` : ""}
  </section>`;
}

// ---- edits -------------------------------------------------------------------------------------

function edits(vm, view, fk) {
  const e = vm?.edits;
  const body = (() => {
    if (!isObj(e)) return `<p class="cw-feature-note">Edits are not connected in this view.</p>`;
    if (e.state === "loading") return `<p class="cw-feature-note">Loading what can be edited…</p>`;
    if (e.state === "unavailable") return `<p class="cw-feature-warnbox">Edits unavailable: ${esc(e.reason || "no reason given")}</p>`;
    if (!["ready", "applying"].includes(e.state)) return `<p class="cw-feature-warnbox">Edits unavailable: unknown edit state.</p>`;
    const d = e.descriptor;
    if (!isObj(d) || d.version !== 1) return `<p class="cw-feature-warnbox">Edits unavailable: the edit descriptor is missing or not version 1.</p>`;
    const token = typeof d.token === "string" && d.token ? d.token : null;
    const busy = e.state === "applying";
    const facts = list(d.facts).filter(isObj), corrections = list(d.corrections).filter(isObj), actions = list(d.actions).filter(isObj);
    const blocked = isObj(d.unavailable) ? `<p class="cw-feature-warnbox">Edits unavailable${d.unavailable.code ? ` (${esc(d.unavailable.code)})` : ""}: ${esc(d.unavailable.reason || "no reason given")}</p>` : "";
    return `${blocked}${facts.length ? `<div class="cw-feature-block"><h5>Facts · read-only</h5>${dl(facts.map((f) => [String(f.label ?? f.key), `${esc(show(f.value))} ${tag(ORIGIN[f.origin] || String(f.origin), f.origin === "user" ? "user" : "")}`]))}</div>` : ""}
      ${corrections.length ? `<div class="cw-feature-block"><h5>Corrections</h5>${dl(corrections.map((c) => [String(c.label ?? c.key),
        `${esc(show(c.value))} ${c.origin ? tag(ORIGIN[c.origin] || String(c.origin), c.origin === "user" ? "user" : c.origin === "auto" ? "auto" : "") : tag("not set")}${c.scope ? ` ${tag(`on ${c.scope}`)}` : ""}${"automaticValue" in c && c.origin !== "auto" ? ` <small>auto ${esc(show(c.automaticValue))}</small>` : ""}${c.canReset ? ` <small>resettable</small>` : ""}`]))}</div>` : ""}
      <div class="cw-feature-block"><h5>Actions</h5>
        ${token ? "" : `<p class="cw-feature-warnbox">No edit token was issued for this selection, so no edit can be submitted.</p>`}
        ${actions.map((a) => actionRow(a, token, view, busy, fk)).join("") || `<p class="cw-feature-empty">No actions offered.</p>`}
      </div>
      <div class="cw-feature-block"><h5>Latest edit validation</h5>${validation(d.validation)}</div>
      ${list(d.limitations).length ? `<div class="cw-feature-block"><h5>Limitations</h5><ul class="cw-feature-ul">${list(d.limitations).map((l) => `<li>${esc(show(l))}</li>`).join("")}</ul></div>` : ""}`;
  })();
  return `<section class="cw-feature-edits"><h4>Edits</h4>${body}${result(e?.result)}</section>`;
}

// Validation is shown exactly as supplied. Absence is unknown, never "checked"; native_checked is
// limited to the stated scope and is not export, program, proof or physical approval.
const VALIDATION = {
  native_checked: ["Native-checked", "Native checks ran on the edited operations within the stated scope. This is not export permission, whole-program approval, independent proof or physical acceptance; a fresh full generation and the export gate still apply."],
  unresolved: ["Unresolved", "Saved as intent without native machining evidence."],
  intent_only: ["Intent only", "Saved as intent; no native check applies to this edit."],
  not_validated: ["Not validated", "No edit has been validated for the current document."],
};
const SCOPE = { selected_setup_ordered_prefix: "the selected setup's operations in order, up to the edited ones" };
function validation(v) {
  if (!isObj(v) || typeof v.status !== "string") return `<p class="cw-feature-note cw-feature-ns">Validation not reported: unknown.</p>`;
  const [label, meaning] = VALIDATION[v.status] || [`Unrecognised status "${v.status}"`, "Treat as unknown."];
  const ops = list(v.operationIds).filter((id) => typeof id === "string");
  return `<div class="cw-feature-validation cw-feature-validation-${VALIDATION[v.status] ? esc(v.status) : "unknown"}">
    <b>${esc(label)}</b>${v.scope ? ` · scope: ${esc(SCOPE[v.scope] || v.scope)}` : ""}${ops.length ? ` · operations ${ops.map((id) => `<code>${esc(id)}</code>`).join(", ")}` : ""}
    ${v.reason ? `<div>${esc(v.reason)}</div>` : ""}<div class="cw-feature-note">${esc(meaning)}</div></div>`;
}

function result(r) {
  if (!isObj(r)) return "";
  if (r.status === "applied") {
    const ids = ["featureId", "regionId", "operationId"].filter((k) => r[k]).map((k) => `${k} <code>${esc(r[k])}</code>`).join(" · ");
    return `<div class="cw-feature-result"><div>Saved to the project as intent${ids ? ` · ${ids}` : ""}${r.revision != null ? ` · revision ${esc(r.revision)}` : ""}.</div>${validation(r.validation)}</div>`;
  }
  return `<p class="cw-feature-warnbox">Not applied${r.code ? ` (${esc(r.code)})` : ""}: ${esc(r.reason || r.status || "no reason given")}</p>`;
}

const ids = (label, xs) => { const l = list(xs).filter((x) => typeof x === "string"); return l.length ? `${label} ${l.map((x) => `<code>${esc(x)}</code>`).join(", ")}` : ""; };
function affected(a) {
  if (!("affectedFeatureIds" in a) && !("affectedRegionIds" in a)) return "";
  const parts = [ids("features", a.affectedFeatureIds), ids("regions", a.affectedRegionIds)].filter(Boolean);
  return `<span class="cw-feature-affected">Applies to the whole operation and every target it covers: ${parts.length ? parts.join(" · ") : "no targets listed"}.</span>`;
}

function actionRow(a, token, view, busy, fk) {
  const id = typeof a.id === "string" ? a.id : "";
  const available = a.available === true && !!id && !!token;
  const open = available && view.action === id;
  const reason = a.available !== true ? String(a.reason || "Not available") : !token ? "No edit token" : "";
  return `<div class="cw-feature-action${available ? "" : " cw-feature-action-off"}">
    <button type="button" class="cw-feature-btn${open ? " cw-feature-on" : ""}" data-cw-feature-open="${esc(id)}" data-cw-available="${available}" data-fk="${fk(`cwf:open:${id}`)}" aria-pressed="${open}" aria-expanded="${open}"${available ? "" : " disabled"}>${esc(a.label ?? id)}</button>
    ${reason ? `<span class="cw-feature-reason">${esc(reason)}</span>` : ""}
    ${affected(a)}
    ${open ? form(a, token, view.draft, busy, fk) : ""}
  </div>`;
}

function form(a, token, draft, busy, fk) {
  const fields = list(a.fields);
  const bad = fields.filter(blocking);
  const useDraft = isObj(draft) && draft.token === token && draft.action === a.id && isObj(draft.raw);
  const specs = fields.filter(editable).map(specOf);
  const raw = Object.fromEntries(fields.filter(editable).map((f) => [f.key, useDraft && f.key in draft.raw ? draft.raw[f.key] : initialRaw(f)]));
  const parsed = parseAll(specs, raw);
  const showError = (key) => useDraft && (draft.submitted || filled(raw[key])) ? parsed.errors[key] : "";
  const ok = !busy && !bad.length;
  return `<form class="cw-feature-form" data-cw-feature-form data-cw-token="${esc(token)}" data-cw-action="${esc(a.id)}" data-cw-available="${ok}" novalidate>
    ${fields.map((f) => fieldHtml(f, raw, showError, fk)).join("")}
    <div class="cw-feature-formbar">
      <button type="submit" class="cw-feature-btn cw-feature-primary" data-fk="${fk(`cwf:submit:${a.id}`)}"${ok ? "" : " disabled"}>${esc(a.label ?? a.id)}</button>
      <button type="button" class="cw-feature-btn" data-cw-feature-cancel data-fk="${fk(`cwf:cancel:${a.id}`)}">Cancel</button>
      ${busy ? `<span class="cw-feature-reason">An edit is being applied.</span>` : bad.length ? `<span class="cw-feature-reason">This action has fields this panel cannot edit, so it cannot be submitted here.</span>` : `<span class="cw-feature-reason">Checked by the project when applied.</span>`}
    </div>
  </form>`;
}
const filled = (raw) => (Array.isArray(raw) ? raw.some((s) => String(s ?? "").trim()) : String(raw ?? "").trim() !== "");

function fieldHtml(f, raw, showError, fk) {
  const name = esc(f?.label ?? f?.key ?? "Field");
  if (!knownField(f)) return `<div class="cw-feature-field"><span class="cw-feature-flabel">${name}</span><span class="cw-feature-warnbox">Unsupported field type "${esc(f?.type)}"</span></div>`;
  if (noChoices(f)) return `<div class="cw-feature-field"><span class="cw-feature-flabel">${name}</span><span class="${f.required ? "cw-feature-warnbox" : "cw-feature-ns"}">${f.type === "tool-id" ? "No saved tool IDs in the project snapshot" : "No choices offered"}${f.required ? ": this action cannot be submitted here" : ""}</span></div>`;
  const key = f.key, id = fk(`cwf:field:${key}`);
  const spec = specOf(f);
  const common = `data-cw-field="${esc(key)}" data-cw-type="${esc(f.type)}" data-cw-required="${f.required === true}"${spec.min != null ? ` data-cw-min="${spec.min}"` : ""}${spec.max != null ? ` data-cw-max="${spec.max}"` : ""}`;
  const label = `${esc(f.label ?? key)}${f.required ? ` <span class="cw-feature-req" title="Required">*</span>` : ""}${f.unit ? ` <small>${esc(f.unit)}</small>` : ""}`;
  const value = raw[key];
  let control;
  if (f.type === "point2") {
    const [x, y] = Array.isArray(value) ? value : ["", ""];
    control = `<span class="cw-feature-pair">${["X", "Y"].map((axis, i) => `<input type="text" inputmode="decimal" class="cw-feature-input" ${common} data-cw-part="${i}" data-fk="${fk(`cwf:field:${key}:${i}`)}" value="${esc([x, y][i])}" aria-label="${esc(f.label ?? key)} ${axis}" placeholder="${axis}">`).join("")}</span>`;
  } else if (f.type === "ring" || f.type === "rings") {
    control = `<textarea class="cw-feature-input cw-feature-area" ${common} data-fk="${id}" rows="${f.type === "rings" ? 4 : 3}" placeholder="${f.type === "rings" ? "x, y[, bulge] per line; blank line between rings" : "x, y[, bulge] per line"}" aria-label="${esc(f.label ?? key)}">${esc(value)}</textarea>`;
  } else if (spec.options) {
    const opts = choices(f).map((o) => [JSON.stringify(optionValue(o)), optionLabel(o)]);
    control = `<select class="cw-feature-input" ${common} data-fk="${id}" aria-label="${esc(f.label ?? key)}">
      ${opts.some(([v]) => v === value) ? "" : `<option value="" selected>Choose…</option>`}${opts.map(([v, l]) => `<option value="${esc(v)}"${v === value ? " selected" : ""}>${esc(l)}</option>`).join("")}</select>`;
  } else {
    control = `<input type="text" class="cw-feature-input"${f.type === "number" ? ` inputmode="decimal"` : ""} ${common} data-fk="${id}" value="${esc(value)}" aria-label="${esc(f.label ?? key)}">`;
  }
  const error = showError(key);
  // Tool choices are saved snapshot IDs; whether one suits the cut is the native engine's decision.
  const hint = f.type === "tool-id" ? `<span class="cw-feature-note">Saved tool IDs from the project snapshot. Suitability is decided by the native engine.</span>` : "";
  return `<label class="cw-feature-field${error ? " cw-feature-invalid" : ""}"><span class="cw-feature-flabel">${label}</span>${control}${hint}${error ? `<span class="cw-feature-err">${esc(error)}</span>` : ""}</label>`;
}

function rerun(r) {
  const available = isObj(r) && r.available === true;
  const reason = !isObj(r) ? "Not offered in this view" : available ? "" : String(r.reason || "Not available");
  return `<section class="cw-feature-rerun">
    <button type="button" class="cw-feature-btn" data-cw-feature-rerun data-cw-available="${available}" data-fk="cwf:rerun"${available ? "" : " disabled"}>Re-detect whole part</button>
    <p class="cw-feature-note">Runs recognition again on the full selected part through the project's detector adapter. Your authored features and values are kept by its reconcile step. A selection is not a scoped rerun.${reason ? ` <b>${esc(reason)}.</b>` : ""}</p>
  </section>`;
}

// ---- bind --------------------------------------------------------------------------------------

function readId(el) {
  const raw = el.getAttribute("data-cw-id"), type = el.getAttribute("data-cw-id-type");
  if (raw === null) return undefined;
  if (type === "number") { const n = Number(raw); return Number.isSafeInteger(n) && n >= 0 && String(n) === raw ? n : undefined; }
  return type === "string" && raw.length ? raw : undefined;
}

// Raw strings of every field in a form, plus the specs bind parses them with.
function collect(formEl) {
  const raw = {}, specs = new Map();
  for (const el of formEl.querySelectorAll("[data-cw-field]")) {
    const key = el.getAttribute("data-cw-field"), type = el.getAttribute("data-cw-type");
    if (!key || !FIELD_TYPES.includes(type)) continue;
    if (!specs.has(key)) {
      const options = el.tagName === "SELECT" ? [...el.querySelectorAll("option")].map((o) => o.getAttribute("value")).filter((v) => v) : null;
      const limit = (name) => { const v = el.getAttribute(name); return v === null ? null : bound(Number(v)); };
      specs.set(key, { key, type, required: el.getAttribute("data-cw-required") === "true", options, min: limit("data-cw-min"), max: limit("data-cw-max") });
    }
    if (type === "point2") {
      const part = el.getAttribute("data-cw-part");
      if (!Array.isArray(raw[key])) raw[key] = ["", ""];
      if (part === "0" || part === "1") raw[key][Number(part)] = String(el.value ?? "");
    } else raw[key] = String(el.value ?? "");
  }
  return { raw, specs: [...specs.values()] };
}

/** Delegated handlers on host only. Returns unbind. */
export function bindFeatureReviewPanel(host, onIntent) {
  const find = (e, selector) => {
    const el = typeof e.target?.closest === "function" ? e.target.closest(selector) : null;
    return el && host.contains(el) ? el : null;
  };
  const live = (el) => !el.disabled && el.getAttribute("data-cw-available") === "true";

  const click = (e) => {
    let el;
    if ((el = find(e, "[data-cw-feature-select]"))) {
      if (!live(el) || el.getAttribute("aria-pressed") === "true") return;
      const kind = el.getAttribute("data-cw-feature-select");
      if (kind === "projectFeature") {
        const featureId = el.getAttribute("data-cw-entity");
        if (featureId) onIntent({ type: "select", target: { kind, featureId } });
        return;
      }
      const key = el.getAttribute("data-cw-key"), id = readId(el);
      if (!key || id === undefined || (kind === "sourceFeature" && typeof id !== "string") || !["sourceFeature", "sourceFace"].includes(kind)) return;
      onIntent({ type: "select", target: { kind, key, id } });
      return;
    }
    if ((el = find(e, "[data-cw-feature-clear]"))) { onIntent({ type: "clearSelection" }); return; }
    if ((el = find(e, "[data-cw-feature-filter]"))) {
      const filter = el.getAttribute("data-cw-feature-filter");
      if (FILTER_IDS.includes(filter) && el.getAttribute("aria-pressed") !== "true") onIntent({ type: "view", patch: { filter } });
      return;
    }
    if ((el = find(e, "[data-cw-feature-open]"))) {
      const action = el.getAttribute("data-cw-feature-open");
      if (live(el) && action && el.getAttribute("aria-pressed") !== "true") onIntent({ type: "view", patch: { action } });
      return;
    }
    if ((el = find(e, "[data-cw-feature-cancel]"))) { onIntent({ type: "view", patch: { action: null } }); return; }
    if ((el = find(e, "[data-cw-feature-rerun]"))) { if (live(el)) onIntent({ type: "rerun", scope: "full_selected_part" }); }
  };

  const input = (e) => {
    let el;
    if ((el = find(e, "[data-cw-feature-query]"))) { onIntent({ type: "view", patch: { query: String(el.value ?? "") } }); return; }
    if ((el = find(e, "[data-cw-field]"))) {
      const formEl = el.closest("[data-cw-feature-form]");
      if (!formEl || !host.contains(formEl)) return;
      const token = formEl.getAttribute("data-cw-token"), action = formEl.getAttribute("data-cw-action");
      if (token && action) onIntent({ type: "draft", token, action, raw: collect(formEl).raw });
    }
  };

  const submit = (e) => {
    const formEl = find(e, "[data-cw-feature-form]");
    if (!formEl) return;
    e.preventDefault?.();
    const token = formEl.getAttribute("data-cw-token"), action = formEl.getAttribute("data-cw-action");
    if (!token || !action || formEl.getAttribute("data-cw-available") !== "true") return;
    const { raw, specs } = collect(formEl);
    const parsed = parseAll(specs, raw);
    if (parsed.ok) onIntent({ type: "edit", payload: { token, action, values: parsed.values } });
    else onIntent({ type: "draft", token, action, raw, submitted: true });
  };

  host.addEventListener("click", click);
  host.addEventListener("input", input);
  host.addEventListener("submit", submit);
  return () => {
    host.removeEventListener("click", click);
    host.removeEventListener("input", input);
    host.removeEventListener("submit", submit);
  };
}
