// Each worker owns one immutable GPU request. Cancellation revokes publication;
// submitted GPU work may finish and release its scoped resources normally.
import { observeActualWebGpu } from './gpu-observer.mjs';
import init, { execute_json, shader_source, shader_sha256 } from '../wasm/gpu_dexel_web.js';
const ready = init();
const digest = async text => [...new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(text)))].map(n => n.toString(16).padStart(2, '0')).join('');
const delay = Number(new URL(import.meta.url).searchParams.get('resultDeliveryDelayMs') ?? 0);
if (!Number.isSafeInteger(delay) || delay < 0 || delay > 2000) throw new Error('Invalid proof delivery delay');
const deliver = async data => { if (delay) await new Promise(resolve => setTimeout(resolve, delay)); self.postMessage(data); };
let started = false;
self.onmessage = async ({ data }) => {
  if (started || data?.type !== 'run') return;
  started = true;
  const identity = { requestId: data.requestId, epoch: data.epoch };
  let observer;
  try {
    await ready;
    observer = observeActualWebGpu({ injectDeviceLoss: new URL(import.meta.url).searchParams.get('injectDeviceLoss') === '1' });
    const source = shader_source();
    const hash = await digest(source);
    if (hash !== shader_sha256()) throw new Error('Compiled WGSL source differs from its exported hash');
    self.postMessage({ ...identity, type: 'started', shaderSha256: hash });
    const began = performance.now();
    const result = JSON.parse(await execute_json(data.inputJSON));
    const gpu = { ...observer.receipt, shaderSha256s: await Promise.all(observer.receipt.shaderSources.map(digest)) };
    delete gpu.shaderSources;
    await deliver({ ...identity, type: 'result', result, elapsedMs: performance.now() - began, shaderSha256: hash, gpu });
  } catch (error) {
    await deliver({ ...identity, type: 'error', error: { name: error?.name ?? 'Error', message: String(error?.message ?? error) }, gpu: observer?.receipt ?? null });
  } finally { observer?.restore(); }
};
