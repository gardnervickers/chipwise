import { errorRecord, PROTOCOL_VERSION, transferables } from './protocol.js';
import { createWorkerRuntime } from './runtime.js';
import { SPECIFY_ARTIFACT_IDENTITY } from '../specify/artifact-identity.js';

let specify;
let cam;
let tools;
const loadSpecify = () => specify ??= import('../specify/specify_core_wasm.js')
  .then(async (module) => { await module.default();
    return { ...module, extractionIdentity: SPECIFY_ARTIFACT_IDENTITY }; });
const loadCam = () => cam ??= import('../step2cam/step2cam.js')
  .then(async (module) => { await module.default(); return module; });
const loadTools = () => tools ??= fetch(new URL('../tools.json', import.meta.url))
  .then((response) => { if (!response.ok) throw new Error(`Tool library: HTTP ${response.status}`); return response.json(); });

const dispatch = createWorkerRuntime({ loadSpecify, loadCam, loadTools });
const workerInstanceId = crypto.randomUUID();

self.addEventListener('message', async ({ data }) => {
  if (data?.protocolVersion !== PROTOCOL_VERSION || data.type !== 'task') return;
  const { payload, action, ...envelope } = data;
  try {
    self.postMessage({ ...envelope, type: 'progress', progress: { completed: 0, total: 1 } });
    let execution;
    let auxiliary;
    const result = await dispatch(action, payload, (timing) => {
      if (timing.phase === 'wasm-start') {
        self.postMessage({ ...envelope, type: 'progress', event: 'wasm-start',
          execution: { ...timing, workerInstanceId } });
      } else execution = { ...timing, workerInstanceId };
    }, {
      attemptId: envelope.taskId,
      onPreview: (metadataJSON, sourcePositions, sourceFlags) => {
        // Native callback arrays may be backed by WASM/shared memory. Transfer
        // only owned copies, never the engine's memory or a borrowed view.
        const positions = new Float32Array(sourcePositions);
        const flags = new Uint8Array(sourceFlags);
        self.postMessage({ ...envelope, type: 'partial', payload: { metadataJSON, positions, flags } },
          [positions.buffer, flags.buffer]);
      },
      onAuxiliary: (value) => { auxiliary = value; },
    });
    self.postMessage({ ...envelope, type: 'result', payload: result, execution, auxiliary }, transferables(result));
  } catch (error) {
    self.postMessage({ ...envelope, type: 'error', error: errorRecord(error) });
  }
});
