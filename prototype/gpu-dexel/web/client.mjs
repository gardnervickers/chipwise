// Experimental proof transport, not an application integration or verified CAM API.
const abort = () => Object.assign(new Error('GPU request publication revoked'), { name: 'AbortError' });
export function createGpuProofClient({ workerFactory = () => new Worker(new URL('./worker.mjs', import.meta.url), { type: 'module' }), maxInFlight = 2 } = {}) {
  if (!Number.isSafeInteger(maxInFlight) || maxInFlight < 1 || maxInFlight > 2) throw new Error('GPU proof maxInFlight must be 1 or 2');
  let epoch = 0, current = null, disposed = false, state = { status: 'idle', result: null };
  const owned = new Set(), events = [];
  function revoke(reason) {
    ++epoch;
    const old = current; current = null;
    if (old && !old.settled) { old.settled = true; old.reject(abort()); }
    state = { status: reason, result: null };
  }
  function finish(run) {
    clearTimeout(run.timer); run.worker.terminate(); owned.delete(run);
  }
  return {
    get state() { return state; },
    get events() { return structuredClone(events); },
    get ownedWorkers() { return owned.size; },
    run(input) {
      if (disposed) return Promise.reject(new Error('GPU proof client disposed'));
      revoke('pending');
      const requestId = crypto.randomUUID();
      let captured;
      try { captured = JSON.stringify(input); }
      catch (error) { state = { status: 'error', result: null }; return Promise.reject(error); }
      if (owned.size >= maxInFlight) { state = { status: 'resource-refused', result: null }; return Promise.reject(new Error('GPU proof in-flight worker capacity exceeded')); }
      let worker;
      try { worker = workerFactory(); } catch (error) { state = { status: 'error', result: null }; return Promise.reject(error); }
      return new Promise((resolve, reject) => {
        const run = { worker, requestId, epoch, resolve, reject, settled: false };
        current = run; owned.add(run);
        run.timer = setTimeout(() => {
          finish(run);
          if (current !== run || epoch !== run.epoch || disposed) return;
          current = null; run.settled = true; state = { status: 'error', result: null }; reject(new Error('GPU proof worker timed out after30000ms'));
        }, 30000);
        const isCurrent = () => !disposed && current === run && epoch === run.epoch;
        worker.onmessage = ({ data }) => {
          if (data?.requestId !== run.requestId || data.epoch !== run.epoch) return;
          if (data.type === 'started') { events.push({ type: 'started', requestId, epoch: run.epoch, shaderSha256: data.shaderSha256 }); if (isCurrent()) state = { status: 'running', requestId, result: null }; return; }
          if (!['result', 'error'].includes(data.type)) return;
          events.push({ type: isCurrent() ? data.type : 'stale-completion', requestId, epoch: run.epoch });
          finish(run);
          if (!isCurrent()) return;
          current = null; run.settled = true;
          if (data.type === 'error') { state = { status: 'error', result: null }; reject(Object.assign(new Error(data.error.message), { name: data.error.name, gpu: data.gpu ?? null })); }
          else { state = { status: data.result.status, result: data.result.status === 'complete' ? data.result : null, requestId }; resolve(data); }
        };
        worker.onerror = event => {
          event.preventDefault?.(); finish(run);
          if (!isCurrent()) return;
          current = null; run.settled = true; state = { status: 'error', result: null }; reject(new Error(event.message ?? 'GPU worker failed'));
        };
        try { worker.postMessage({ type: 'run', requestId, epoch: run.epoch, inputJSON: captured }); }
        catch (error) { finish(run); current = null; run.settled = true; state = { status: 'error', result: null }; reject(error); }
      });
    },
    cancel() { if (!disposed) revoke('cancelled'); },
    dispose() { if (disposed) return; revoke('disposed'); disposed = true; for (const run of owned) finish(run); },
  };
}
