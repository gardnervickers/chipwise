import { ComputeError, engineJSON, geometryOf, typedMesh } from './protocol.js';

function versioned(text) {
  const value = JSON.parse(text);
  if (value?.version !== 1) throw new ComputeError('Unsupported planner task API version', 'ENGINE_VERSION_UNSUPPORTED');
  return value;
}

// Dependency injection keeps the real worker adapter testable without replacing
// the engine with a fixture in the application.
export function createWorkerRuntime({ loadSpecify, loadCam, loadTools }) {
  return async function dispatch(action, payload, onTiming = () => {}, events = {}) {
    if (action === 'parts') {
      const { IntentEngine } = await loadSpecify();
      return JSON.parse(IntentEngine.parts(payload.name, new Uint8Array(payload.bytes)));
    }
    if (action === 'detect') {
      const { IntentEngine, extractionIdentity } = await loadSpecify();
      const bytes = new Uint8Array(payload.bytes);
      const parts = JSON.parse(IntentEngine.parts(payload.name, bytes));
      if (!parts.length) throw new Error('STEP file contains no parts');
      const selected = payload.selectedPart == null
        ? parts.reduce((a, b) => b.faces > a.faces ? b : a)
        : parts.find((part) => String(part.part) === String(payload.selectedPart));
      if (!selected) throw new Error('The selected STEP part is unavailable; select an existing part');
      const engine = IntentEngine.openPart(payload.name, bytes, selected.part);
      let snapshot;
      try { snapshot = JSON.parse(engine.snapshot()); }
      finally { engine.free(); }
      // Viewer f32 coordinates never replace the engine's f64 extraction mesh.
      const geometry = geometryOf(typedMesh(snapshot.mesh));
      return { name: payload.name, selectedPart: selected.part, parts,
        notice: parts.length > 1 && payload.selectedPart == null
          ? `This file has ${parts.length} parts: showing its largest, ${selected.name}.` : null,
        analysis: snapshot.analysis, mesh: snapshot.mesh, provenance: snapshot.provenance,
        extractionIdentity: extractionIdentity == null ? null : structuredClone(extractionIdentity), geometry };
    }
    const module = await loadCam();
    if (action === 'prepare') {
      // An older one-shot bundle cannot honor durable operation overrides. Fail
      // explicitly; workerBudget:1 is the supported reproducible fallback.
      if (typeof module.create_job !== 'function' || typeof module.run_task !== 'function' || typeof module.finish_job !== 'function') {
        throw new ComputeError('The planner bundle lacks the versioned project/task API; rebuild the browser engine', 'ENGINE_BRIDGE_UNAVAILABLE');
      }
      if (payload.context?.project != null && payload.context.plan == null) {
        throw new ComputeError('An editable project requires an explicitly resolved project plan', 'UNRESOLVED_PROJECT');
      }
      const library = payload.library ?? await loadTools();
      const job = versioned(module.create_job(engineJSON(payload.analysis), engineJSON(payload.mesh),
        engineJSON(library), engineJSON(payload.context)));
      return { job, tools: library.tools, machine: library.machine };
    }
    if (action === 'run') {
      if (payload.task.dependsOn?.length) {
        throw new ComputeError('This engine API does not accept predecessor stock across tasks; keep dependent operations in one manifest', 'UNSUPPORTED_TASK_DEPENDENCY');
      }
      // Signed immutable descriptors must reach Rust unchanged; adding even an
      // empty predecessor field would invalidate taskFingerprint.
      const serialized = engineJSON(payload.task);
      const startedAt = performance.timeOrigin + performance.now();
      onTiming({ action, phase: 'wasm-start', startedAt });
      let text;
      let finishedAt;
      if (payload.stream && typeof module.run_task_stream === 'function') {
        const raw = module.run_task_stream(serialized,
          engineJSON({ jobFingerprint: payload.stream.jobFingerprint, attemptId: events.attemptId }),
          engineJSON(payload.stream.options),
          (metadata, positions, flags) => events.onPreview?.(metadata, positions, flags));
        // Capture the export return before JSON parsing/auxiliary delivery can
        // consume main-thread preview arrival time in the overlap proof.
        finishedAt = performance.timeOrigin + performance.now();
        const wrapper = JSON.parse(raw);
        if (wrapper.result?.version !== 1) throw new ComputeError('Unsupported streamed planner task version', 'ENGINE_VERSION_UNSUPPORTED');
        events.onAuxiliary?.({ preview: wrapper.preview, simulation: wrapper.simulation ?? null });
        text = engineJSON(wrapper.result);
      } else {
        if (payload.stream) events.onAuxiliary?.({ preview: { available: false, reason: 'The loaded engine has no provisional path API' } });
        text = module.run_task(serialized);
        finishedAt = performance.timeOrigin + performance.now();
      }
      onTiming({ action, phase: 'wasm', startedAt, finishedAt, durationMs: finishedAt - startedAt });
      return versioned(text);
    }
    if (action === 'finish') return versioned(module.finish_job(engineJSON(payload.job), engineJSON(payload.results)));
    if (action === 'verify-motion') {
      if (typeof module.verify_motion !== 'function') throw new ComputeError('Fixture motion verification is unavailable in this engine bundle', 'ENGINE_BRIDGE_UNAVAILABLE');
      return versioned(module.verify_motion(engineJSON(payload.task), engineJSON(payload.motion)));
    }
    if (action.startsWith('simulation-')) {
      const functions = { 'simulation-snapshot': 'simulation_snapshot', 'simulation-snapshot-time': 'simulation_snapshot_time',
        'simulation-timeline': 'simulation_timeline', 'simulation-probe': 'simulation_probe', 'simulation-release': 'simulation_release' };
      const name = functions[action];
      if (!name || typeof module[name] !== 'function' || typeof payload.handle !== 'string') throw new ComputeError('Native simulation is unavailable', 'SIMULATION_UNAVAILABLE');
      if (action === 'simulation-release') return module[name](payload.handle);
      if (action === 'simulation-timeline') {
        if (!Number.isSafeInteger(payload.start) || payload.start < 0 || payload.start > 0xffffffff
            || !Number.isSafeInteger(payload.limit) || payload.limit < 1 || payload.limit > 256) throw new ComputeError('Invalid bounded timeline cursor', 'INVALID_SIMULATION_CURSOR');
        return JSON.parse(module[name](payload.handle, payload.start, payload.limit));
      }
      if (action === 'simulation-snapshot-time') {
        if (!Number.isFinite(payload.seconds) || payload.seconds < 0) throw new ComputeError('Invalid nominal simulation time', 'INVALID_SIMULATION_CURSOR');
        const value = JSON.parse(module[name](payload.handle, payload.seconds));
        value.lowerMm = new Float64Array(value.lowerMm); value.upperMm = new Float64Array(value.upperMm);
        return value;
      }
      if (!Number.isSafeInteger(payload.completed) || payload.completed < 0 || payload.completed > 0xffffffff
          || !Number.isFinite(payload.fraction) || payload.fraction < 0 || payload.fraction > 1) throw new ComputeError('Invalid bounded simulation cursor', 'INVALID_SIMULATION_CURSOR');
      const args = [payload.handle, payload.completed, payload.fraction];
      if (action === 'simulation-probe') args.push(engineJSON(payload.motion));
      const value = JSON.parse(module[name](...args));
      if (action === 'simulation-snapshot') {
        value.lowerMm = new Float64Array(value.lowerMm); value.upperMm = new Float64Array(value.upperMm);
      }
      return value;
    }
    throw new ComputeError(`Unknown compute action: ${action}`, 'INVALID_ACTION');
  };
}
