import { abortError, ComputeError } from './protocol.js';

const HEX = /^[a-f0-9]{64}$/;
const MAX_FILES = 64, MAX_FILE_BYTES = 64 * 1024 * 1024, MAX_GRAPH_BYTES = 128 * 1024 * 1024;
const encoder = new TextEncoder();
const hash = async (bytes) => [...new Uint8Array(await crypto.subtle.digest('SHA-256', bytes))].map((n) => n.toString(16).padStart(2, '0')).join('');
const fail = (message) => { throw new ComputeError(message, 'ENGINE_ARTIFACT_MISMATCH'); };
const active = (signal) => { if (signal?.aborted) throw abortError(); };
function pathOK(path) {
  return typeof path === 'string' && /^[A-Za-z0-9_./-]+$/.test(path) && !path.startsWith('/')
    && path.split('/').every((part) => part && part !== '.' && part !== '..');
}
function joinBytes(parts) {
  const bytes = new Uint8Array(parts.reduce((n, part) => n + part.byteLength, 0));
  let offset = 0;
  for (const part of parts) { bytes.set(part, offset); offset += part.byteLength; }
  return bytes;
}
async function boundedBytes(response, limit, signal) {
  if (!response.ok) throw new ComputeError(`Engine artifact HTTP ${response.status}`, 'ENGINE_ARTIFACT_UNAVAILABLE');
  const length = response.headers?.get?.('content-length');
  if (length && (!/^[0-9]+$/.test(length) || Number(length) > limit)) fail('Engine artifact exceeds its byte budget');
  if (!response.body?.getReader) {
    const data = new Uint8Array(await response.arrayBuffer());
    active(signal);
    if (data.byteLength > limit) fail('Engine artifact exceeds its byte budget');
    return data;
  }
  const reader = response.body.getReader(), chunks = [];
  let size = 0;
  try {
    while (true) {
      active(signal);
      const { done, value } = await reader.read();
      if (done) break;
      size += value.byteLength;
      if (size > limit) fail('Engine artifact exceeds its byte budget');
      chunks.push(value);
    }
  } catch (error) { await reader.cancel().catch(() => {}); throw error; }
  finally { reader.releaseLock(); }
  return joinBytes(chunks);
}

/** Fetch and verify the complete emitted graph, then import only Blob URLs
 * produced from those captured bytes. No WASM init performs a second fetch.
 * This optional loader deliberately supports the pinned one-helper graph;
 * unfamiliar static imports or exports fail rather than fetching unchecked JS.
 */
export async function loadVerifiedEngineGraph({ baseURL, manifest, signal,
  fetchImpl = globalThis.fetch, compile = WebAssembly.compile,
  createObjectURL = URL.createObjectURL.bind(URL), revokeObjectURL = URL.revokeObjectURL.bind(URL) } = {}) {
  active(signal);
  // Capture build identity before fetch/hash/compile can yield. A later UI or
  // loader configuration update must never relabel these captured bytes.
  manifest = structuredClone(manifest);
  const base = new URL(baseURL);
  if (!['http:', 'https:'].includes(base.protocol) || !base.pathname.endsWith('/')
      || (globalThis.location && base.origin !== globalThis.location.origin)) fail('Engine graph must use an explicit same-origin artifact directory');
  const declared = manifest?.bundle_files_sha256;
  const files = declared && Object.keys(declared).sort();
  if (!files?.length || files.length > MAX_FILES || files.some((path) => !pathOK(path) || !HEX.test(declared[path]))
      || !HEX.test(manifest.engine_build_id ?? '') || !HEX.test(manifest.bundle_sha256 ?? '')
      || !HEX.test(manifest.wasm_sha256 ?? '') || !HEX.test(manifest.bindings_sha256 ?? '')
      || declared['step2cam_bg.wasm'] !== manifest.wasm_sha256 || declared['step2cam.js'] !== manifest.bindings_sha256
      || !['single', 'threaded'].includes(manifest.variant)) fail('Missing complete engine graph identity');
  const helperPath = manifest.worker_helpers;
  if (manifest.variant === 'threaded' && (!pathOK(helperPath) || !helperPath.endsWith('/workerHelpers.no-bundler.js')
      || declared[helperPath] !== manifest.worker_helper_sha256 || manifest.owned_worker_factory_required !== true)) {
    fail('Threaded graph lacks its reviewed owned-worker helper identity');
  }
  const bytes = new Map(), urls = [];
  let total = 0, disposed = false, compiled;
  const dispose = () => {
    if (disposed) return;
    disposed = true;
    compiled = null;
    bytes.clear();
    for (const url of urls.splice(0)) revokeObjectURL(url);
  };
  try {
    for (const path of files) {
      active(signal);
      const response = await fetchImpl(new URL(path, base), { signal, cache: 'no-store' });
      const value = await boundedBytes(response, Math.min(MAX_FILE_BYTES, MAX_GRAPH_BYTES - total), signal);
      total += value.byteLength;
      if (await hash(value) !== declared[path]) fail(`Engine graph bytes differ: ${path}`);
      bytes.set(path, value);
    }
    const bundle = joinBytes(files.flatMap((path) => [encoder.encode(`${path}\0`), bytes.get(path), new Uint8Array([0])]));
    if (await hash(bundle) !== manifest.bundle_sha256) fail('Engine import graph differs from its bundle identity');
    const decoder = new TextDecoder('utf-8', { fatal: true });
    let bindings = decoder.decode(bytes.get('step2cam.js'));
    let helperURL = null;
    if (manifest.variant === 'threaded') {
      const helper = decoder.decode(bytes.get(helperPath));
      // The reviewed helper's only dynamic import is the verified bindings URL
      // supplied by wasm-bindgen's own builder.mainJS().
      if ((helper.match(/import\(data\.mainJS\)/g) ?? []).length !== 1
          || /\b(?:import|export)\s*(?:\(|['"{*]|[^;\n]+\bfrom\s*['"])/.test(helper.replace('import(data.mainJS)', ''))) {
        fail('Unrecognized owned-worker helper import graph');
      }
      helperURL = createObjectURL(new Blob([helper], { type: 'text/javascript' })); urls.push(helperURL);
      const statement = `import { startWorkers } from './${helperPath}';`;
      if (!bindings.startsWith(statement) || bindings.indexOf(statement, statement.length) >= 0) fail('Unrecognized threaded bindings helper import');
      bindings = bindings.replace(statement, `import { startWorkers } from '${helperURL}';`);
    }
    const withoutKnownImport = manifest.variant === 'threaded' ? bindings.replace(/^import[^\n]+\n/, '') : bindings;
    if (/\b(?:import|export)\s*(?:\(|['"*]|[^;\n]+\bfrom\s*['"])/.test(withoutKnownImport)) fail('Unrecognized bindings import graph');
    const bindingsURL = createObjectURL(new Blob([bindings], { type: 'text/javascript' })); urls.push(bindingsURL);
    active(signal);
    compiled = await compile(bytes.get('step2cam_bg.wasm'));
    active(signal);
    const rewrittenBindingsSha256 = await hash(encoder.encode(bindings));
    // Captured originals are no longer needed once compiled and hashed.
    bytes.clear();
    const identity = Object.freeze({ wasmSha256: manifest.wasm_sha256, bindingsSha256: manifest.bindings_sha256,
      buildId: manifest.engine_build_id, variant: manifest.variant, apiVersion: 1,
      sourceGraphSha256: manifest.bundle_sha256, bundleSha256: manifest.bundle_sha256,
      helperSha256: helperPath ? manifest.worker_helper_sha256 : null });
    return Object.freeze({ identity, bindingsURL, helperURL, totalBytes: total,
      rawFileSha256: Object.freeze({ ...declared }), rewrittenBindingsSha256,
      get module() { if (disposed) throw new ComputeError('Verified engine graph was discarded', 'ENGINE_DISCARDED'); return compiled; },
      get discarded() { return disposed; }, dispose });
  } catch (error) { dispose(); throw error; }
}
