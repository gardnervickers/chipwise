// Optional dedicated caller. MAIN owns this worker and every actual Rayon child.
// Only immutable compiled code crosses in; imported shared memory is created HERE
// afresh, never accepted from a prior caller or supplied by a fallback request.
import { createBrokeredWorkerFactory, OWNED_WORKER_PROTOCOL, OWNED_WORKER_VERSION } from './main-owned-worker-broker.js';
import { createOwnedRayonPool, createThreadedRuntime } from './threaded-runtime.js';
import { ComputeError, engineJSON, errorRecord } from './protocol.js';
import { createWorkerRuntime } from './runtime.js';

let connected = false;
self.addEventListener('message', async ({ data }) => {
  if (connected || data?.protocol !== OWNED_WORKER_PROTOCOL || data.version !== OWNED_WORKER_VERSION || data.type !== 'connect') return;
  connected = true;
  const { epoch, port, maxChildren, payload } = data;
  const post = (type, values) => port.postMessage({ protocol: OWNED_WORKER_PROTOCOL, version: OWNED_WORKER_VERSION, epoch, type, ...values });
  try {
    if (!port || !payload || !(payload.compiledModule instanceof WebAssembly.Module)
        || Object.keys(payload).some(key => !['compiledModule', 'bindingsURL', 'helperURL', 'identity', 'admissionToken'].includes(key))
        || !String(payload.bindingsURL).startsWith('blob:') || !String(payload.helperURL).startsWith('blob:')
        || payload.admissionToken?.epoch !== epoch || payload.admissionToken.weight !== maxChildren + 1) {
      throw new ComputeError('A fresh verified caller graph and MAIN admission token are required', 'THREAD_CALLER_INVALID');
    }
    const proxies = createBrokeredWorkerFactory({ port, epoch, maxChildren });
    const [module, helpers] = await Promise.all([import(payload.bindingsURL), import(payload.helperURL)]);
    // Omitting memory is deliberate: generated imports allocate a fresh shared
    // WebAssembly.Memory. Only this caller's helper passes it to its children.
    const wasmExports = await module.default({ module_or_path: payload.compiledModule });
    const compiledIdentity = JSON.parse(module.engine_identity());
    if (compiledIdentity.buildId !== payload.identity.buildId || compiledIdentity.variant !== payload.identity.variant
        || compiledIdentity.apiVersion !== payload.identity.apiVersion) throw new ComputeError('Instantiated threaded engine differs from verified artifact', 'ENGINE_ARTIFACT_MISMATCH');
    const poolOwner = createOwnedRayonPool({ helpers, ownedWorkerFactory: proxies.factory, externalTeardown: true });
    const runtime = createThreadedRuntime({ verifiedEngine: { module, wasmExports, memory: wasmExports.memory, identity: payload.identity },
      innerWorkers: maxChildren, admissionToken: payload.admissionToken, poolOwner });
    const initialized = await runtime.initialize();
    const queryRuntime = createWorkerRuntime({ loadCam: async () => module });
    let busy = false;
    const instanceId = crypto.randomUUID();
    port.addEventListener('message', async ({ data: message }) => {
      if (message?.protocol !== OWNED_WORKER_PROTOCOL || message.version !== OWNED_WORKER_VERSION
          || message.epoch !== epoch || message.type !== 'task-request') return;
      if (busy) { post('task-error', { requestId: message.requestId, error: errorRecord(new ComputeError('Threaded caller is busy', 'THREAD_RUNTIME_BUSY')) }); return; }
      busy = true;
      try {
        let result;
        const input = message.payload;
        if (message.action === 'prepare') {
          if (input.context?.project && !input.context.plan) throw new ComputeError('Editable projects require a resolved plan', 'UNRESOLVED_PROJECT');
          result = JSON.parse(module.create_job(engineJSON(input.analysis), engineJSON(input.mesh), engineJSON(input.library), engineJSON(input.context)));
        } else if (message.action === 'run') {
          post('task-progress', { requestId: message.requestId, payload: { event: 'wasm-start', instanceId,
            taskId: input.task.id, startedAt: performance.timeOrigin + performance.now() } });
          result = await runtime.run({ taskJSON: engineJSON(input.task), stream: input.stream,
            onPreview: payload => post('task-progress', { requestId:message.requestId, payload:{ event:'preview', ...payload } }) });
        } else if (message.action.startsWith('simulation-')) {
          result = await queryRuntime(message.action, input);
        } else if (message.action === 'finish') {
          result = JSON.parse(module.finish_job(engineJSON(input.job), engineJSON(input.results)));
        } else if (message.action === 'dispose') {
          // Local diagnostics only. The MAIN broker still retires this caller,
          // discards its graph and releases the real context admission lease.
          result = await runtime.dispose('normal completion');
        } else throw new ComputeError('Unsupported threaded caller action', 'INVALID_ACTION');
        post('task-result', { requestId: message.requestId, payload: result });
      } catch (error) { post('task-error', { requestId: message.requestId, error: errorRecord(error) }); }
      finally { busy = false; }
    });
    port.start();
    post('caller-ready', { payload: { ...initialized, instanceId, compiledIdentity,
      memoryCreatedInCaller: true, sharedMemory: wasmExports.memory.buffer instanceof SharedArrayBuffer,
      initialMemoryBytes: wasmExports.memory.buffer.byteLength, sourceGraphSha256: payload.identity.sourceGraphSha256 } });
  } catch (error) { post('caller-error', { error: errorRecord(error) }); }
});
