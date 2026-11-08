// Proof-only pass-through observation of the WebGPU calls made by Rust/wgpu.
// This never computes geometry or substitutes an adapter, device, or result.
export function observeActualWebGpu({ injectDeviceLoss = false } = {}) {
  const receipt = { adapters: [], devices: [], shaderSources: [], dispatches: [], queueSubmissions: 0,
    successfulMaps: 0, mappedBytes: [], bufferBytesRequested: 0, bufferCreations: 0, deviceLoss: [] };
  const restorers = [];
  let actualDevice, injected = false;
  const limits = value => Object.fromEntries(Object.getOwnPropertyNames(Object.getPrototypeOf(value))
    .filter(name => name !== 'constructor' && typeof value[name] === 'number').map(name => [name, value[name]]));
  function wrap(prototype, name, observe) {
    if (!prototype || typeof prototype[name] !== 'function') throw new Error(`Missing actual WebGPU API ${name}`);
    const original = prototype[name];
    const replacement = function (...args) { return observe.call(this, original, args); };
    prototype[name] = replacement;
    if (prototype[name] !== replacement) throw new Error(`Cannot observe actual WebGPU API ${name}`);
    restorers.push(() => { prototype[name] = original; });
  }
  try {
    if (!navigator.gpu) throw new Error('WebGPU unavailable in proof worker');
    wrap(Object.getPrototypeOf(navigator.gpu), 'requestAdapter', async function (original, args) {
      const adapter = await original.apply(this, args);
      if (adapter) {
        const info = adapter.info ?? await adapter.requestAdapterInfo?.();
        receipt.adapters.push({ request: args[0] ?? null, info: info ? { vendor: info.vendor, architecture: info.architecture,
          device: info.device, description: info.description, isFallbackAdapter: info.isFallbackAdapter ?? null } : null,
          features: [...adapter.features], limits: limits(adapter.limits) });
      } else receipt.adapters.push({ unavailable: true });
      return adapter;
    });
    wrap(GPUAdapter.prototype, 'requestDevice', async function (original, args) {
      const device = await original.apply(this, args);
      actualDevice = device;
      receipt.devices.push({ request: args[0] ?? null, limits: limits(device.limits), features: [...device.features] });
      device.lost.then(info => receipt.deviceLoss.push({ reason: info.reason, message: info.message }));
      return device;
    });
    wrap(GPUDevice.prototype, 'createShaderModule', function (original, args) {
      receipt.shaderSources.push(String(args[0].code)); return original.apply(this, args);
    });
    wrap(GPUDevice.prototype, 'createBuffer', function (original, args) {
      receipt.bufferCreations++; receipt.bufferBytesRequested += Number(args[0].size); return original.apply(this, args);
    });
    wrap(GPUComputePassEncoder.prototype, 'dispatchWorkgroups', function (original, args) {
      receipt.dispatches.push(args.map(Number)); return original.apply(this, args);
    });
    wrap(GPUQueue.prototype, 'submit', function (original, args) {
      if (injectDeviceLoss && !injected) {
        if (!actualDevice) throw new Error('No actual device available for controlled loss');
        injected = true; receipt.injectedDeviceLoss = 'explicit GPUDevice.destroy before first queue.submit'; actualDevice.destroy();
      }
      receipt.queueSubmissions++; return original.apply(this, args);
    });
    wrap(GPUBuffer.prototype, 'mapAsync', async function (original, args) {
      const result = await original.apply(this, args); receipt.successfulMaps++; return result;
    });
    wrap(GPUBuffer.prototype, 'getMappedRange', function (original, args) {
      const result = original.apply(this, args); receipt.mappedBytes.push(result.byteLength); return result;
    });
    return { receipt, restore() { for (const restore of restorers.reverse()) restore(); } };
  } catch (error) { for (const restore of restorers.reverse()) restore(); throw error; }
}
