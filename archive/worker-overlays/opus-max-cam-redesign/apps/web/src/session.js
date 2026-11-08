// The one project session. store.document is the only user intent; outcomes are derived.
//
// Two ways to open the canonical sample:
//   live      real detection of the served STEP bytes, then Generate with the engine in a worker.
//             With a simulation-capable build, Generate retains the native archive: the operation
//             timeline (loadOperationTimeline), exact tool assemblies and remaining-stock seeks.
//   recorded  real engine output recorded headlessly (tools/record-sample.mjs), labelled as such.
//
// A recorded result is displayed only while the document is exactly the recorded content. A live
// result is displayed only while the store still holds that exact accepted generation; its archive
// is used only while the same outcome is current. Edits, undo, reopen, cancel and new generations
// retire both, and the compute client releases the archive (invalidate/cancel/compute/dispose).
//
// Feature corrections: one immutable source-qualified catalog per extraction and one feature
// editor bound to the current store write intent. Their native preflight checks the edited
// operation's ordered setup PREFIX through the same client, outside the store's generation gate;
// it never becomes the accepted result or export authority. A committed correction is an ordinary
// edit: it retires the accepted result until a full Generate.
import { ProjectStore, resetOverride, setOverride } from "../project/index.js";
import { adoptDetectedPlan, createDetectedProject, libraryFromProject, resolveDetectedPlan } from "../project/detector-adapter.js";
import { createFeatureEdits } from "../project/feature-edits.js";
import { createFeatureCatalog } from "../features/index.js";
import { buildAcceptedToolpathGeometry } from "../compute/toolpath-geometry.js";
import { buildTimeline } from "./model/timeline.js";
import { opKind } from "./model/labels.js";

const STORAGE = "chipwise.redesign.project.";
export const SIMULATION_BYTES = 32 * 1024 * 1024;
const hex = (buffer) => [...new Uint8Array(buffer)].map((b) => b.toString(16).padStart(2, "0")).join("");
const bare = (hash) => String(hash ?? "").replace(/^sha256:/i, "").toLowerCase();
let correctionSequence = 0;
// A preflight that didn't produce bound evidence. The helper saves nothing for a thrown error.
const correctionError = (code, message) => Object.assign(new Error(message), { code });

function defaultStorage() {
  try { return globalThis.localStorage ?? null; } catch { return null; }
}
function fetcher(base, fetchImpl) {
  return async (path, required = true) => {
    const response = await fetchImpl(new URL(path, base));
    if (!response.ok) { if (required) throw new Error(`${path} is not served (HTTP ${response.status})`); return null; }
    return response.json();
  };
}

export async function openRecordedSession({ base, fetchImpl = globalThis.fetch, storage = defaultStorage(), scenarioId = null } = {}) {
  const get = fetcher(base, fetchImpl);
  const [recording, sample, library, buildInfo] = await Promise.all([
    get("fixtures/recorded-plate.json"), get("samples/vise-plate.json"), get("tools.json"), get("build-info.json", false).catch(() => null),
  ]);
  library.fixture_clearance_mm = sample.fixture_clearance_mm;
  return new Session({ mode: "recorded", recording, sample, library, buildInfo, storage, scenarioId });
}

// The one real flow: served STEP bytes -> engine detection -> canonical project (createDetectedProject).
export async function openLiveSession({ base, fetchImpl = globalThis.fetch, storage = defaultStorage(), createClient = null, onProgress = () => {} } = {}) {
  const get = fetcher(base, fetchImpl);
  onProgress("Loading the sample, tool library and engine build…");
  const [sample, library, buildInfo] = await Promise.all([get("samples/vise-plate.json"), get("tools.json"), get("build-info.json", false).catch(() => null)]);
  if (buildInfo?.compute_artifacts !== true && !createClient) throw new Error("This build has no engine, so it can only show the recorded sample.");
  library.fixture_clearance_mm = sample.fixture_clearance_mm;
  onProgress(`Reading ${sample.source.name}…`);
  const response = await fetchImpl(new URL(sample.source.url, new URL("samples/vise-plate.json", base)));
  if (!response.ok) throw new Error(`${sample.source.name} is not served (HTTP ${response.status})`);
  const bytes = await response.arrayBuffer();
  const sha = hex(await crypto.subtle.digest("SHA-256", bytes));
  if (sha !== bare(sample.source.sha256)) throw new Error(`${sample.source.name} has sha256 ${sha}, not the sample's ${sample.source.sha256}.`);
  let make = createClient;
  if (!make) ({ createComputeClient: make } = await import("../compute/client.js"));
  onProgress("Recognizing features with the engine…");
  const detector = make({ workerBudget: 1 });
  let detected;
  try {
    // A copy goes to the worker; the original bytes stay intact for source persistence.
    detected = (await detector.compute({ name: sample.source.name, bytes: bytes.slice(0), library, projectRevision: 0, projectFingerprint: sha, sourceHash: sha })).result;
  } finally { detector.dispose(); }
  if (bare(detected?.analysis?.binding?.source_sha256) !== sha) throw new Error("The engine's detection is bound to a different source than the bytes it was given.");
  const source = { filename: sample.source.name, contentHash: `sha256:${sha}`, selectedPart: String(detected.analysis.binding.part) };
  const { store, bindings } = createDetectedProject({ source, analysis: detected.analysis, plan: detected.plan, library, sample });
  return new Session({ mode: "live", store, bindings, detection: { analysis: detected.analysis, plan: detected.plan, mesh: detected.mesh },
    sample, library, buildInfo, storage, createClient: make, source: { bytes, sha256: sha } });
}

export class Session {
  constructor({ mode = "recorded", recording = null, scenarioId = null, store = null, bindings = null, detection = null, sample, library,
    buildInfo = null, storage = null, createClient = null, source = null }) {
    this.mode = mode;
    this.sample = sample;
    this.library = library;
    this.buildInfo = buildInfo;
    this.storage = storage;
    this.createClient = createClient;
    this.source = source;
    this.listeners = new Set();
    this.log = [];
    this.pending = null;          // { stamp, started } while a request for the current document runs
    this.progress = null;
    this.live = null;             // last captured live outcome; displayed only while the store holds its stamp
    this.recorded = null;         // the scenario's recorded outcome; displayed only for its exact document
    this.recordedDocument = null;
    this.everShown = false;
    this.lastRetirement = null;   // "edit" | "cancel": why nothing current is displayed
    this.correction = null;       // { id, checking, cancelled } while one correction is applied
    this.disposed = false;
    this._editor = null;
    this._editorStore = null;
    if (mode === "recorded") {
      if (recording?.format !== "chipwise-recorded-sample") throw new Error("Not a Chipwise recorded sample");
      this.recording = recording;
      this.detection = recording.detection;
      this.scenario = recording.scenarios.find((s) => s.id === scenarioId) ?? recording.scenarios[0];
      this.store = ProjectStore.open(this.scenario.project);
      this.bindings = this._bindings();
      this._showRecorded();
    } else {
      this.recording = null;
      this.scenario = null;
      this.detection = detection;
      this.store = store;
      this.bindings = bindings;
    }
    this._buildCatalog();
    this.initialProject = this.store.save();
    this.clean = this.store.document;
    this.savedAt = null;
    let prior = this.store.document;
    this.unsubscribe = this.store.subscribe(() => {
      if (prior !== this.store.document) {
        prior = this.store.document;
        // Invalidation also releases any retained archive of the old document, and aborts a
        // running correction check: its prefix no longer describes this document.
        if (this.correction?.checking) this.correction.cancelled = true;
        this.client?.invalidate({ projectRevision: this.store.revision, projectFingerprint: this.store.fingerprint });
        if (this.pending) { this._log("cancelled", "The project changed while generating; the request was cancelled."); this.pending = null; this.progress = null; }
        this.lastRetirement = "edit";
      }
      this.emit();
    });
  }

  // One immutable catalog per extraction (this session's detection), qualified by its source
  // binding and the identity of the engine that extracted it. Built once; never per render.
  _buildCatalog() {
    const { analysis, mesh } = this.detection ?? {};
    try {
      this.catalog = createFeatureCatalog({ analysis, mesh: mesh?.binding ? mesh : null, extractionIdentity: this._extractionIdentity() });
      this.catalogError = null;
    } catch (error) {
      this.catalog = null;
      this.catalogError = error.message;
    }
  }
  _extractionIdentity() {
    if (this.mode === "recorded") {
      const engine = this.recording.engine ?? {};
      return { origin: "recorded", kernelSourceSha256: engine.kernel_source_sha256 ?? null, buildId: engine.engine_build_id ?? null, wasmSha256: engine.wasm_sha256 ?? null };
    }
    const b = this.buildInfo ?? {};
    return { origin: "live", kernelSourceSha256: b.kernel_source_sha256 ?? null, buildId: b.engine_build_id ?? null,
      wasmSha256: b.wasm_sha256 ?? null, bindingsSha256: b.bindings_sha256 ?? null, specifyWasmSha256: b.specify_wasm_sha256 ?? null };
  }

  // Detector bindings for live generation from the recorded detection of the same source.
  // Re-adopting the identical detection leaves intent unchanged (the transaction is a no-op).
  _bindings() {
    const stamp = this.store.beginGeneration();
    try {
      return adoptDetectedPlan(this.store, { analysis: this.detection.analysis, plan: this.detection.plan, sample: this.sample, inputStamp: stamp });
    } finally { this.store.invalidateGeneration(); }
  }

  _showRecorded() {
    const result = this.scenario.result;
    this.recordedDocument = this.store.document;
    this.recorded = result?.stamp?.projectFingerprint === this.store.fingerprint ? this._capture("recorded", result, result.stamp) : null;
    if (this.recorded) this.everShown = true;
  }

  // Posted paths decoded once from the result itself (its own frames), never from the document.
  _capture(origin, result, stamp) {
    try {
      const geometry = buildAcceptedToolpathGeometry(result);
      return { origin, stamp, result, geometry, timeline: buildTimeline({ geometry, result, rapidMmMin: result.machine?.rapid_mm_min }), simulation: null };
    } catch (error) {
      return { origin, stamp, result, geometry: null, timeline: null, simulation: null, error: { code: error.code ?? "TOOLPATH_DECODE_FAILED", message: error.message } };
    }
  }

  subscribe(fn) { this.listeners.add(fn); return () => this.listeners.delete(fn); }
  emit() { for (const fn of this.listeners) fn(this); }
  dispose() {
    this.disposed = true;
    if (this.correction) this.correction.cancelled = true;
    this._editor?.dispose();
    this._editor = null;
    this.unsubscribe();
    this.client?.dispose();
  }

  get document() { return this.store.document; }
  get liveAvailable() { return this.buildInfo?.compute_artifacts === true || typeof this.createClient === "function"; }
  // Retained stock simulation needs the optional single-worker streaming build.
  get simulationSupported() {
    const features = this.buildInfo?.features ?? this.buildInfo?.variants?.single?.features ?? [];
    return Array.isArray(features) && features.includes("provisional-streaming");
  }
  get dirty() { return this.store.document !== this.clean; }

  // The outcome that may be displayed as describing the current document, or null.
  get outcome() {
    const held = this.store.generated;
    if (this.live && held?.outcome.status === "success" && held.stamp.generationId === this.live.stamp.generationId) return this.live;
    if (this.recorded && this.store.document === this.recordedDocument) return this.recorded;
    return null;
  }
  get result() { return this.outcome?.result ?? null; }
  get failure() {
    const held = this.store.generated;
    return held?.outcome.status === "failure" ? held.outcome.error : null;
  }

  // What is displayed: recorded | current; otherwise why nothing is: pending | failed | stale | never.
  get freshness() {
    const shown = this.outcome;
    if (shown) return shown.origin === "live" ? "current" : "recorded";
    if (this.pending) return "pending";
    if (this.failure) return "failed";
    return this.everShown ? "stale" : "never";
  }

  // ---- generation (real compute client) -------------------------------------------------------

  // The one Session-owned client: final generations and correction preflights share it, serialized.
  // Synchronous when the factory is known, so a request starts in the same turn it was asked for.
  _ensureClient() {
    const make = (factory) => (this.client ??= factory({ workerBudget: 1,
      onState: (state) => { if (this.pending && state.requestId === this.pending.stamp.requestId) { this.progress = state; this.emit(); } },
      onSimulation: (event) => this._onSimulation(event) }));
    if (this.client) return this.client;
    if (this.createClient) return make(this.createClient);
    return import("../compute/client.js").then(({ createComputeClient }) => make(createComputeClient));
  }

  async generate() {
    if (!this.liveAvailable || this.pending) return { status: "unavailable" };
    if (this.correction) return { status: "busy", reason: "A correction is being applied." };
    const store = this.store;
    const simulate = this.simulationSupported;
    const client = this._ensureClient();
    if (typeof client.then === "function") {
      await client;
      if (this.pending || this.correction || this.disposed) return { status: "busy", reason: "Another request started meanwhile." };
    }
    const wasLive = this.outcome?.origin === "live";
    const stamp = store.beginGeneration();
    const project = store.document;
    this.pending = { stamp, started: Date.now() };
    this.progress = null;
    if (wasLive) this.lastRetirement = "cancel";
    this._log("running", simulate ? "Started with stock simulation retained" : "Started");
    this.emit();
    let response;
    try {
      const plan = resolveDetectedPlan(project, this.bindings, stamp);
      response = await this.client.compute({ stamp, project, plan, library: libraryFromProject(project), analysis: this.detection.analysis, mesh: this.detection.mesh,
        ...(simulate ? { options: { preview: false, simulation: { maxBytes: SIMULATION_BYTES } } } : {}) });
    } catch (error) {
      if (this.pending?.stamp === stamp) { this.pending = null; this.progress = null; }
      if (error?.name === "AbortError") { this._log("cancelled", "Cancelled or superseded."); this.emit(); return { status: "cancelled" }; }
      const accepted = store.acceptGeneration(stamp, { status: "failure", error: { message: error.message, code: error.code ?? "COMPUTE_FAILED" } });
      this._log(accepted ? "failed" : "rejected", error.message);
      this.emit();
      return { status: accepted ? "failed" : "rejected", error };
    }
    const accepted = store.acceptGeneration(response, { status: "success", result: response.result });
    if (this.pending?.stamp === stamp) { this.pending = null; this.progress = null; }
    // acceptGeneration notifies subscribers synchronously and they may edit or reopen. Install the
    // result only if the store still holds exactly this accepted generation for this document.
    const held = store.generated;
    if (!accepted || store.document !== project || held?.stamp.generationId !== stamp.generationId || held.outcome.status !== "success") {
      this._log("rejected", "Stale result rejected: the project changed while it ran.");
      this.emit();
      return { status: "rejected" };
    }
    const live = this._capture("live", held.outcome.result, held.stamp);
    live.simulation = this._simulationFrom(response.simulation, simulate);
    this.live = live;
    this.everShown = true;
    this.lastRetirement = null;
    this._log("accepted", `${held.outcome.result.status}; export ${held.outcome.result.export?.eligible ? "eligible" : "not eligible"}; stock ${live.simulation.status}`);
    this.emit();
    if (live.simulation.status === "loading") await this._loadTimeline(live);
    return { status: "accepted", response };
  }

  _simulationFrom(simulation, requested) {
    if (!requested) return { status: "unsupported", reason: "This engine build doesn't retain a stock simulation." };
    const task = simulation?.tasks?.find((t) => t.available);
    if (!simulation?.available || !task) {
      const reason = simulation?.reason ?? simulation?.tasks?.find((t) => t.reason)?.reason ?? "The engine didn't retain a simulation archive for this result.";
      return { status: "unavailable", reason };
    }
    // The captured archive identity, metadata (events, eventsTruncated), transform and assemblies
    // belong to this accepted result for its whole life; only `status` (timeline) and `stock`
    // (native seeking) can become unavailable.
    return { status: "loading", stock: "available", taskId: task.taskId, metadata: task.metadata, artifact: task.artifact,
      setupTransform: task.setupTransform, toolAssemblies: task.toolAssemblies };
  }

  // Bounded native timeline pages, fetched once; then poses are synchronous.
  async _loadTimeline(live) {
    const sim = live.simulation;
    let timeline;
    try {
      const { loadOperationTimeline } = await import("../compute/operation-timeline.js");
      timeline = await loadOperationTimeline(this.client, sim.taskId);
    } catch (error) {
      if (this.live === live && live.simulation === sim) {
        const released = error?.name === "AbortError";
        live.simulation = { ...sim, status: "unavailable",
          reason: released ? "The archive was released before its timeline loaded."
            : sim.metadata?.availableInterval?.lastCompleted === 0 ? "The archive retained no committed motion to scrub."
              : `The archive's timeline couldn't be read: ${error.message}`,
          ...(released ? { stock: "unavailable", stockReason: "The archive was released." } : {}) };
        this.emit();
      }
      return;
    }
    if (this.live !== live || live.simulation !== sim || this.outcome !== live) return; // retired meanwhile; its archive is already released
    live.simulation = { ...sim, status: "ready", timeline };
    this.emit();
  }

  _onSimulation(event) {
    const live = this.live;
    if (event?.type !== "retire" || !live || event.requestId !== live.stamp?.requestId) return;
    // Playback stops; captured metadata, events, transform and any loaded timeline stay with the result.
    if (live.simulation?.taskId && live.simulation.stock !== "unavailable") {
      live.simulation = { ...live.simulation, stock: "unavailable", stockReason: event.reason ? `The archive was released: ${event.reason}` : "The archive was released." };
      this.emit();
    }
  }

  // Native remaining stock for a cursor of the current live outcome. Works with or without a
  // replayable timeline (a zero-frame archive still answers its pre-event stock). Resolves null when
  // the outcome or archive changed meanwhile; superseded seeks reject with AbortError.
  async seekStock(cursor) {
    const outcome = this.outcome;
    const sim = outcome?.simulation;
    if (!sim?.taskId || sim.stock === "unavailable") return null;
    try {
      const snapshot = await this.client.seekSimulation(sim.taskId, cursor);
      if (this.outcome !== outcome || outcome.simulation !== sim) return null;
      return snapshot;
    } catch (error) {
      if (error?.name !== "AbortError" && this.outcome === outcome && outcome.simulation === sim) {
        outcome.simulation = { ...sim, stock: "unavailable", stockReason: `Stock query failed: ${error.message}` };
        this.emit();
      }
      throw error;
    }
  }

  cancel() {
    if (!this.pending) return false;
    this.pending = null;
    this.progress = null;
    this.client?.cancel();
    this.store.invalidateGeneration();
    this._log("cancelled", "Cancelled by you.");
    this.emit();
    return true;
  }

  // ---- feature corrections (createFeatureEdits; the component pulls through these) -----------

  // The selected setup: this project's one existing setup, named by its explicit ID.
  get setupId() { return this.store.document.setups[0]?.id ?? null; }
  get correctionChecking() { return Boolean(this.correction?.checking); }

  // The editor writes THIS store. A replaced store gets a new editor; the old one is disposed, so
  // its tokens and any attempt in flight can no longer commit.
  get editor() {
    if (this._editor && this._editorStore === this.store) return this._editor;
    this._editor?.dispose();
    if (this.correction) this.correction.cancelled = true;
    this._editorStore = this.store;
    this._editor = createFeatureEdits({ store: this.store, getCatalog: () => this.catalog, getSetupId: () => this.setupId,
      validateNative: (request) => this._validateCorrection(request) });
    return this._editor;
  }
  describeCorrection(target) { return this.editor.describe(target); }

  // One correction at a time, never beside a final generation. The result is the helper's own.
  async applyCorrection(intent) {
    if (this.disposed) return { status: "unavailable", code: "SESSION_CLOSED", reason: "This project session is closed." };
    if (this.pending) return { status: "unavailable", code: "GENERATION_PENDING", reason: "Toolpaths are generating. Wait for them, or cancel, then apply the correction." };
    if (this.correction) return { status: "unavailable", code: "EDIT_PENDING", reason: "Another correction is still being applied." };
    const editor = this.editor;
    const attempt = { id: ++correctionSequence, started: Date.now(), checking: false, cancelled: false };
    this.correction = attempt;
    this.emit();
    try {
      const result = await editor.apply(intent);
      if (result?.status === "applied") this._log("correction", `${intent?.action}: applied at revision ${result.revision}; validation ${result.validation?.status}`);
      else this._log("correction", `${intent?.action}: not applied (${result?.code ?? "unknown"})`);
      return result;
    } finally {
      if (this.correction === attempt) { this.correction = null; this.emit(); }
    }
  }

  // Cancels only the running correction check: its worker stops and the helper saves nothing.
  // The accepted result and the store's generation are untouched (unlike cancel()).
  cancelCorrection() {
    const attempt = this.correction;
    if (!attempt?.checking) return false;
    attempt.cancelled = true;
    this.client?.cancel();
    this._log("cancelled", "Correction check cancelled by you; nothing was saved.");
    this.emit();
    return true;
  }

  _correctionCurrent(attempt) { return Boolean(attempt) && this.correction === attempt && !attempt.cancelled && !this.disposed; }

  // The native preflight the helper requests: its ordered setup prefix, with request.project and
  // request.stamp forwarded unchanged through plan resolution, the project's library and the
  // existing client (preview off, no simulation archive). The helper binds the returned evidence
  // to the FULL candidate (candidateFingerprint) and decides native_checked, refusal or
  // unresolved; nothing here judges it. No beginGeneration/acceptGeneration: a prefix result is
  // never the accepted outcome. A project that can't be requested is a bound unavailableReason;
  // a cancelled, superseded or failed run throws, so no intent is saved.
  async _validateCorrection(request) {
    const attempt = this.correction;
    const unavailable = (reason) => ({ stamp: request.stamp, candidateFingerprint: request.candidateFingerprint, unavailableReason: reason });
    if (!this._correctionCurrent(attempt)) throw correctionError("VALIDATION_CANCELLED", "The correction was superseded before its check started; nothing was saved.");
    if (!this.liveAvailable) return unavailable("This preview has no engine build, so no native check was run for this correction.");
    let plan, library;
    try {
      plan = resolveDetectedPlan(request.project, this.bindings, request.stamp);
      library = libraryFromProject(request.project);
    } catch (error) {
      return unavailable(`Native checks can't be requested for this project: ${error.message}`);
    }
    const client = await this._ensureClient();
    if (!this._correctionCurrent(attempt) || this.pending) throw correctionError("VALIDATION_CANCELLED", "The correction was superseded before its check started; nothing was saved.");
    attempt.checking = true;
    this._releaseArchive("The archive was released for a correction check.");
    this.emit();
    let response;
    try {
      response = await client.compute({ stamp: request.stamp, project: request.project, plan, library,
        analysis: this.detection.analysis, mesh: this.detection.mesh, options: { preview: false } });
    } catch (error) {
      if (error?.name === "AbortError" || !this._correctionCurrent(attempt)) throw correctionError("VALIDATION_CANCELLED", "The correction check was cancelled or superseded; nothing was saved.");
      throw correctionError(typeof error?.code === "string" ? error.code : "VALIDATION_FAILED", `The engine couldn't run the correction check: ${error?.message ?? error}`);
    } finally {
      attempt.checking = false;
    }
    if (!this._correctionCurrent(attempt)) throw correctionError("VALIDATION_CANCELLED", "The correction check was cancelled or superseded; nothing was saved.");
    return { stamp: request.stamp, candidateFingerprint: request.candidateFingerprint, result: response.result };
  }

  // A same-client preflight releases the retained archive, and compute() can do so without any
  // onSimulation retirement. Mark native stock unavailable first. The accepted result keeps its
  // copied metadata, events, transform, assemblies and any loaded timeline (zero-frame included).
  _releaseArchive(reason) {
    const live = this.live;
    const sim = live?.simulation;
    if (sim?.taskId && sim.stock !== "unavailable") {
      live.simulation = { ...sim, stock: "unavailable", stockReason: reason,
        ...(sim.status === "loading" ? { status: "unavailable", reason: "The archive was released before its timeline loaded." } : {}) };
    }
    this.client?.releaseSimulation();
  }

  async exportBundle() {
    const { getCurrentLinuxCNCExportBundle } = await import("../compute/export.js");
    return getCurrentLinuxCNCExportBundle(this.store);
  }

  // ---- edits (single user-origin transactions) -------------------------------------------------

  _op(id) {
    const op = this.store.document.operations.find((entity) => entity.id === id);
    if (!op) throw new Error(`No operation ${id}`);
    return op;
  }
  setTool(opId, toolId) {
    const op = this._op(opId);
    if (!this.store.document.snapshots.tools.some((tool) => tool.id === toolId)) throw new Error(`${toolId} is not in the project's tools`);
    return this.store.transact(`Use ${toolId} for ${opKind(op)}`, (draft) => setOverride(draft.operations.find((o) => o.id === opId), "toolId", toolId));
  }
  resetTool(opId) {
    const op = this._op(opId);
    return this.store.transact(`Reset the tool of ${opKind(op)}`, (draft) => resetOverride(draft.operations.find((o) => o.id === opId), "toolId"));
  }
  setEnabled(opId, enabled) {
    const op = this._op(opId);
    return this.store.transact(`${enabled ? "Include" : "Exclude"} ${opKind(op)}`, (draft) => { draft.operations.find((o) => o.id === opId).enabled = Boolean(enabled); });
  }
  undo() { return this.store.undo(); }
  redo() { return this.store.redo(); }

  // ---- persistence: project JSON only, never generated output -------------------------------

  get storageKey() { return `${STORAGE}${this.scenario?.id ?? "live"}`; }
  get hasSaved() { try { return Boolean(this.storage?.getItem(this.storageKey)); } catch { return false; } }
  // Marks the project saved only after the browser storage holds exactly this JSON.
  save() {
    const json = this.store.save();
    if (!this.storage) return { ok: false, reason: "Not saved: this browser offers no project storage here." };
    try {
      this.storage.setItem(this.storageKey, json);
      if (this.storage.getItem(this.storageKey) !== json) throw new Error("the browser did not keep the project");
    } catch (error) {
      return { ok: false, reason: `Not saved: ${error.message}` };
    }
    this.clean = this.store.document;
    this.savedAt = Date.now();
    this.emit();
    return { ok: true };
  }
  reopenSaved() {
    let json = null;
    try { json = this.storage?.getItem(this.storageKey) ?? null; } catch { json = null; }
    if (!json) return false;
    this.store.reopen(json);
    this.clean = this.store.document;
    this.emit();
    return true;
  }
  // Back to the opened content: the recorded sample (whose recorded result applies again) or the
  // project as first detected in this session.
  revert() {
    if (this.mode === "recorded") return this.useScenario(this.scenario.id);
    this.cancel();
    this.store.reopen(this.initialProject);
    this.lastRetirement = null;
    this.clean = this.store.document;
    this.savedAt = null;
    this.emit();
    return true;
  }
  useScenario(id) {
    if (this.mode !== "recorded") return false;
    const scenario = this.recording.scenarios.find((s) => s.id === id);
    if (!scenario) return false;
    this.cancel();
    this.scenario = scenario;
    this.store.reopen(scenario.project);
    this._showRecorded();
    this.lastRetirement = null;
    this.clean = this.store.document;
    this.savedAt = null;
    this.emit();
    return true;
  }

  _log(status, note) {
    this.log.unshift({ at: Date.now(), status, note, revision: this.store.revision });
    if (this.log.length > 30) this.log.length = 30;
  }
}
