// Actual production Rust/wgpu WASM execution, with independent f64 fixture checks.
// A passed receipt establishes only this experimental sampled-ray prototype.
import { createGpuProofClient } from './client.mjs';
import { compareResult } from '../oracle/oracle.mjs';
const check = (value, why) => { if (!value) throw new Error(why); };
const digest = async value => [...new Uint8Array(await crypto.subtle.digest('SHA-256', typeof value === 'string' ? new TextEncoder().encode(value) : value))].map(n => n.toString(16).padStart(2, '0')).join('');
const waitUntil = async predicate => { const limit = performance.now() + 30000; while (!predicate()) { check(performance.now() < limit, 'Timed out waiting for bounded GPU proof lifecycle'); await new Promise(resolve => setTimeout(resolve, 10)); } };
const expectAbort = async promise => { try { await promise; } catch (error) { check(error.name === 'AbortError', `Expected publication abort: ${error.message}`); return; } throw new Error('Cancelled GPU request published a result'); };
function actualGpuChecks(message) {
  const gpu = message.gpu;
  check(gpu?.adapters.length === 1 && gpu.devices.length === 1, 'No actual wgpu adapter/device request observed');
  check(gpu.deviceLoss.length === 0, 'Actual GPU device was lost before result publication');
  check(gpu.dispatches.length > 0 && gpu.queueSubmissions > 0 && gpu.successfulMaps > 0 && gpu.mappedBytes.some(n => n > 0), 'No actual compute dispatch and mapped readback observed');
  check(message.result.execution?.cpuMaterialRemovalFallback === false
    && message.result.execution.kernelDispatches === gpu.dispatches.length,
  'Rust report does not bind its GPU-only execution to actual observed dispatches');
  check(gpu.shaderSha256s.includes(message.shaderSha256) && message.result.shaderSha256 === message.shaderSha256, 'Native/browser actual submitted WGSL identity differs');
  return gpu;
}
export async function runGpuDexelBrowserProof() {
  check(isSecureContext && navigator.gpu, 'Actual browser WebGPU unavailable');
  const fixtureBytes = await fetch('../oracle/fixtures.json', { cache: 'no-store' }).then(r => { check(r.ok, 'Independent fixture manifest missing'); return r.arrayBuffer(); });
  const fixtures = JSON.parse(new TextDecoder().decode(fixtureBytes));
  const cases = fixtures.cases;
  check(Array.isArray(cases) && cases.length > 0 && cases.length <= 64, 'Bounded actual fixture cases required');
  const receipt = { passed: false, experimental: true, scope: 'Actual same-WGSL sampled orthogonal ray interval capsule-cut prototype; no finite-cell or machining verification',
    environment: { userAgent: navigator.userAgent, hardwareConcurrency: navigator.hardwareConcurrency, crossOriginIsolated, secureContext: isSecureContext },
    fixturesSha256: await digest(fixtureBytes), cases: [], lifecycle: {}, limitations: [
      'Sampled orthogonal rays with f32 engineering fixture tolerance; no whole-cell material enclosure or arbitrary cutter verification.',
      'Cancellation revokes publication immediately; submitted GPU work may finish. No physical GPU interruption or speedup claim.',
      'Delayed delivery, worker allocation failure and explicit GPUDevice.destroy are controlled test injections, not observed physical hardware faults or actual out-of-memory.'
    ] };
  const client = createGpuProofClient();
  try {
    for (const fixture of cases) {
      check(Number.isFinite(fixture.toleranceMm) && fixture.toleranceMm > 0 && fixture.toleranceMm <= 0.001, 'Unsupported experimental fixture tolerance');
      const message = await client.run(fixture.input);
      const gpu = actualGpuChecks(message);
      const compared = compareResult(fixture.input, message.result, { tolerance: fixture.toleranceMm, allowNumericalRefusal: fixture.allowNumericalRefusal === true });
      const numericalRefusal = fixture.allowNumericalRefusal === true && message.result.status === 'refused' && message.result.reason === 'numerical_conditioning';
      check(numericalRefusal || (message.result.status === fixture.expected.status && message.result.committedBatches === fixture.expected.committedBatches && message.result.failedBatch === fixture.expected.failedBatch), 'Frozen independent fixture outcome differs');
      check(message.result.status === 'complete' ? client.state.result === message.result : client.state.result === null, 'Refused GPU result became accepted stock');
      receipt.cases.push({ id: fixture.id, notes: fixture.notes ?? null, inputSha256: await digest(JSON.stringify(fixture.input)),
        frozenExpectedSha256: await digest(JSON.stringify(fixture.expected)), resultSha256: await digest(JSON.stringify(message.result)),
        shaderSha256: message.shaderSha256, toleranceMm: fixture.toleranceMm, maxEndpointErrorMm: compared.maxEndpointErrorMm,
        occupancyChecks: compared.occupancyChecks, result: message.result, gpu, elapsedMs: message.elapsedMs });
      check(client.ownedWorkers === 0, 'Completed one-shot GPU worker retained');
    }
    receipt.multiIntervalAxes = [...new Set(receipt.cases.flatMap(item => item.result.rays.filter(ray => ray.intervals.length > 1).map(ray => ray.axis)))].sort();
    check(JSON.stringify(receipt.multiIntervalAxes) === '[0,1,2]', 'Actual GPU did not demonstrate multiple occupied intervals on all three orthogonal axes');
    receipt.actualAdapterEvidence = receipt.cases[0].gpu.adapters[0];
    const good = cases.find(fixture => fixture.expected.status === 'complete'); check(good, 'Positive actual GPU fixture required');
    const malformed = structuredClone(good.input); malformed.rays[0].axis = 3;
    let refused = false; try { await client.run(malformed); } catch { refused = true; }
    check(refused && client.state.result === null && client.state.status === 'error', 'Malformed GPU input preserved accepted output');
    receipt.lifecycle.malformed = { rejected: true, published: false, ownedWorkers: client.ownedWorkers };
    for (const bad of [Object.assign({}, good.input, { intervalCapacity: 0 }), Object.assign({}, good.input, { version: 99 })]) {
      let rejected = false; try { await client.run(bad); } catch { rejected = true; }
      check(rejected && client.state.result === null, 'Invalid GPU input published an output');
    }
    const cyclic = {}; cyclic.self = cyclic; await client.run(cyclic).then(() => { throw new Error('Cyclic request accepted'); }, () => {});
    check(client.state.status === 'error' && client.state.result === null, 'Serialization failure preserved accepted output');
    // Delay only the first actual worker's result delivery, not computation or geometry.
    for (const oldInput of [good.input, malformed]) {
      let created = 0;
      const racing = createGpuProofClient({ workerFactory: () => {
        const url = new URL('./worker.mjs', import.meta.url); if (created++ === 0) url.searchParams.set('resultDeliveryDelayMs', '1200');
        return new Worker(url, { type: 'module' });
      } });
      try {
        const first = racing.run(oldInput), aborted = expectAbort(first);
        await waitUntil(() => racing.state.status === 'running');
        racing.cancel(); check(racing.state.result === null, 'Cancel left visible output'); await aborted;
        const newer = await racing.run(good.input); actualGpuChecks(newer); compareResult(good.input, newer.result, { tolerance: good.toleranceMm });
        const accepted = racing.state.result, requestId = racing.state.requestId;
        await waitUntil(() => racing.ownedWorkers === 0);
        check(racing.state.result === accepted && racing.state.requestId === requestId && racing.events.some(event => event.type === 'stale-completion'), 'Stale GPU completion replaced the new current result');
        receipt.lifecycle[oldInput === malformed ? 'staleError' : 'cancelAndStaleResult'] = { passed: true, injection: 'first actual worker delivery delayed1200ms', cancellationPhase: 'after WASM initialized/before asynchronous executor returned; exact GPU phase not observed', events: racing.events, ownedWorkers: racing.ownedWorkers };
      } finally { racing.dispose(); check(racing.ownedWorkers === 0, 'Disposed GPU race client retained worker'); }
    }
    const failing = createGpuProofClient({ workerFactory() { throw new Error('Injected proof worker allocation failure'); } });
    try { let rejected = false; try { await failing.run(good.input); } catch { rejected = true; }
      check(rejected && failing.state.result === null && failing.ownedWorkers === 0, 'Allocation failure published result');
      receipt.lifecycle.allocationFailure = { rejected: true, published: false, injection: 'worker factory throws; not real GPU OOM' };
    } finally { failing.dispose(); }
    const lost = createGpuProofClient({ workerFactory: () => {
      const url = new URL('./worker.mjs', import.meta.url); url.searchParams.set('injectDeviceLoss', '1'); return new Worker(url, { type: 'module' });
    } });
    try {
      let failure; const began = performance.now(); try { await lost.run(good.input); } catch (error) { failure = error; }
      check(failure && lost.state.status === 'error' && lost.state.result === null && lost.ownedWorkers === 0, 'Controlled actual device loss did not reject without publication');
      check(failure.gpu?.injectedDeviceLoss && failure.gpu.deviceLoss.some(info => info.reason === 'destroyed'), 'Controlled actual device destruction was not observed');
      receipt.lifecycle.deviceLoss = { rejected: true, published: false, elapsedMs: performance.now() - began, gpu: failure.gpu, error: failure.message };
    } finally { lost.dispose(); check(lost.ownedWorkers === 0, 'Device-loss proof retained worker'); }
    receipt.finalOwnedWorkers = client.ownedWorkers; check(receipt.finalOwnedWorkers === 0, 'Final proof retained workers'); receipt.passed = true;
  } finally { client.dispose(); check(client.ownedWorkers === 0, 'Disposed proof client retained worker'); }
  return receipt;
}
