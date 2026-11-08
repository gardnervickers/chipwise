import { abortError, ComputeError, errorFromRecord, matchesIdentity } from './protocol.js';

const hardware = globalThis.navigator?.hardwareConcurrency ?? 2;
export const GLOBAL_WORKER_BUDGET = Math.max(1, Math.min(4, Math.floor(hardware) - 1));

// One permit queue is shared by every client in this JS realm. Idle workers do
// not hold permits; detection, planning and toolpaths all use the same budget.
class PermitQueue {
  constructor(limit) { this.limit = limit; this.active = 0; this.waiting = []; }
  acquire(signal, weight = 1) {
    if (!Number.isSafeInteger(weight) || weight < 1 || weight > this.limit) {
      return Promise.reject(new ComputeError('Worker group exceeds the global execution budget', 'INVALID_WORKER_BUDGET'));
    }
    return new Promise((resolve, reject) => {
      const entry = { signal, resolve, reject, weight };
      entry.cancel = () => {
        const index = this.waiting.indexOf(entry);
        if (index >= 0) this.waiting.splice(index, 1);
        reject(abortError());
        this.drain();
      };
      if (signal.aborted) return reject(abortError());
      signal.addEventListener('abort', entry.cancel, { once: true });
      this.waiting.push(entry);
      this.drain();
    });
  }
  drain() {
    // FIFO group admission prevents a large caller+Rayon reservation from
    // starving behind an endless stream of individual setup tasks.
    while (this.waiting.length && this.active + this.waiting[0].weight <= this.limit) {
      const entry = this.waiting.shift();
      entry.signal.removeEventListener('abort', entry.cancel);
      if (entry.signal.aborted) { entry.reject(abortError()); continue; }
      this.active += entry.weight;
      let released = false;
      entry.resolve(() => {
        if (released) return;
        released = true;
        this.active -= entry.weight;
        this.drain();
      });
    }
  }
}

const globalPermits = new PermitQueue(GLOBAL_WORKER_BUDGET);
let taskSequence = 0;

/** Atomically admit one dedicated caller plus every inner child. The caller
 * holds this lease through the main-owned broker's explicit retirement proof.
 * Do not also submit that caller through WorkerPool's ordinary unit admission. */
export async function reserveWorkerBudget({ weight, signal = new AbortController().signal } = {}) {
  if (!Number.isSafeInteger(weight) || weight < 1 || weight > GLOBAL_WORKER_BUDGET) {
    throw new ComputeError('An explicit worker group weight is required within the global budget', 'INVALID_WORKER_BUDGET');
  }
  const release = await globalPermits.acquire(signal, weight);
  return Object.freeze({ weight, release });
}
export const workerBudgetUsage = () => ({ activeWeight: globalPermits.active,
  waitingGroups: globalPermits.waiting.length, maxWeight: GLOBAL_WORKER_BUDGET });

export class WorkerPool {
  constructor({ workerFactory, concurrency = 1, timeoutMs = 0 }) {
    this.workerFactory = workerFactory;
    this.concurrency = Math.max(1, Math.min(GLOBAL_WORKER_BUDGET, Math.floor(concurrency) || 1));
    this.timeoutMs = timeoutMs;
    this.slots = [];
    this.pending = [];
    this.closed = false;
    this.lostIdleWorker = false;
    this.running = new Set();
    this.shutdown = new AbortController();
  }

  run(action, payload, identity, { signal, onProgress, onTiming, onPartial, onAuxiliary, transfer = [] } = {}) {
    if (this.closed) return Promise.reject(abortError('Worker pool is closed'));
    signal ??= new AbortController().signal;
    const combined = new AbortController();
    const forward = () => combined.abort();
    signal.addEventListener('abort', forward, { once: true });
    this.shutdown.signal.addEventListener('abort', forward, { once: true });
    const cleanup = () => {
      signal.removeEventListener('abort', forward);
      this.shutdown.signal.removeEventListener('abort', forward);
    };
    if (signal.aborted || this.shutdown.signal.aborted) combined.abort();
    return new Promise((resolve, reject) => {
      const item = { action, payload, identity, signal: combined.signal, onProgress, onTiming, onPartial, onAuxiliary, transfer,
        resolve: (value) => { cleanup(); resolve(value); },
        reject: (error) => { cleanup(); reject(error); } };
      item.cancelQueued = () => {
        const index = this.pending.indexOf(item);
        if (index < 0) return;
        this.pending.splice(index, 1);
        item.reject(abortError());
      };
      if (item.signal.aborted) return item.reject(abortError());
      item.signal.addEventListener('abort', item.cancelQueued, { once: true });
      this.pending.push(item);
      this.drain();
    });
  }

  drain() {
    while (!this.closed && this.pending.length) {
      let slot = this.slots.find((s) => !s.busy);
      if (!slot && this.slots.length < this.concurrency) {
        slot = { worker: null, busy: false };
        this.slots.push(slot);
      }
      if (!slot) break;
      const item = this.pending.shift();
      item.signal.removeEventListener('abort', item.cancelQueued);
      slot.busy = true;
      this.execute(item, slot);
    }
  }

  async execute(item, slot) {
    let release;
    try {
      release = await globalPermits.acquire(item.signal);
      if (item.signal.aborted || this.closed) throw abortError();
      try {
        if (!slot.worker) {
          const worker = this.workerFactory();
          slot.worker = worker;
          const lost = (event) => {
            if (slot.worker !== worker || slot.roundtripActive) return;
            event.preventDefault?.();
            this.lostIdleWorker = true;
            slot.removeHealth?.();
            slot.worker = null;
            worker.terminate();
            this.onIdleWorkerLoss?.(new ComputeError(event.message || 'Idle compute worker stopped', 'WORKER_DIED'));
          };
          worker.addEventListener('error', lost);
          worker.addEventListener('messageerror', lost);
          slot.removeHealth = () => {
            worker.removeEventListener('error', lost);
            worker.removeEventListener('messageerror', lost);
            slot.removeHealth = null;
          };
        }
      }
      catch (error) { throw new ComputeError(`Could not start compute worker: ${error.message}`, 'WORKER_START'); }
      const result = await this.roundtrip(item, slot);
      item.resolve(result);
    } catch (error) {
      item.reject(error);
    } finally {
      release?.();
      slot.busy = false;
      this.drain();
    }
  }

  roundtrip(item, slot) {
    const worker = slot.worker;
    slot.roundtripActive = true;
    const taskId = `${item.identity.requestId}:task-${++taskSequence}`;
    return new Promise((resolve, reject) => {
      let settled = false;
      let timer;
      const stop = () => {
        slot.removeHealth?.();
        worker.terminate();
        if (slot.worker === worker) slot.worker = null;
      };
      const finish = (error, value, retire = false) => {
        if (settled) return;
        settled = true;
        slot.roundtripActive = false;
        clearTimeout(timer);
        item.signal.removeEventListener('abort', cancel);
        worker.removeEventListener('message', receive);
        worker.removeEventListener('error', died);
        worker.removeEventListener('messageerror', malformed);
        this.running.delete(cancel);
        if (retire) stop();
        error ? reject(error) : resolve(value);
      };
      const cancel = () => finish(abortError(), null, true);
      const died = (event) => {
        event.preventDefault?.();
        finish(new ComputeError(event.message || 'Compute worker stopped', 'WORKER_DIED'), null, true);
      };
      const malformed = () => finish(new ComputeError('Compute worker response could not be decoded', 'MESSAGE_ERROR'), null, true);
      const receive = ({ data }) => {
        // Wrong request/task/worker messages cannot settle this slot or release
        // its permit. A late message from a retired worker has no listener.
        if (data?.taskId !== taskId || !matchesIdentity(data, item.identity)) return;
        if (data.type === 'progress') { item.onProgress?.(data); return; }
        if (data.type === 'partial') { item.onPartial?.(data); return; }
        if (data.type === 'error') finish(errorFromRecord(data.error));
        else if (data.type === 'result') {
          if (data.execution) item.onTiming?.({ ...data.execution, taskId });
          if (data.auxiliary) item.onAuxiliary?.({ ...data.auxiliary, transportTaskId: taskId });
          finish(null, data.payload);
        }
      };
      this.running.add(cancel);
      item.signal.addEventListener('abort', cancel, { once: true });
      worker.addEventListener('message', receive);
      worker.addEventListener('error', died);
      worker.addEventListener('messageerror', malformed);
      if (this.timeoutMs > 0) timer = setTimeout(() => finish(new ComputeError('Compute worker timed out', 'WORKER_TIMEOUT'), null, true), this.timeoutMs);
      if (item.signal.aborted) return cancel();
      try {
        worker.postMessage({ ...item.identity, type: 'task', taskId, action: item.action, payload: item.payload }, item.transfer);
      } catch (error) {
        finish(new ComputeError(`Could not send compute task: ${error.message}`, 'WORKER_SEND'), null, true);
      }
    });
  }

  dispose() {
    if (this.closed) return;
    this.closed = true;
    // Also aborts tasks dequeued into the global permit wait, before a worker
    // exists or a roundtrip cancellation listener has been installed.
    this.shutdown.abort();
    for (const item of this.pending.splice(0)) {
      item.signal.removeEventListener('abort', item.cancelQueued);
      item.reject(abortError());
    }
    for (const cancel of [...this.running]) cancel();
    for (const slot of this.slots) {
      slot.removeHealth?.();
      slot.worker?.terminate();
      slot.worker = null;
    }
  }
}
