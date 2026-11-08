import test from 'node:test';
import assert from 'node:assert/strict';
import { loadVerifiedEngineGraph } from '../verified-engine-graph.js';
const encode = (value) => new TextEncoder().encode(value);
const hash = async (bytes) => [...new Uint8Array(await crypto.subtle.digest('SHA-256', bytes))].map(n => n.toString(16).padStart(2, '0')).join('');
const helperPath = 'snippets/wasm-bindgen-rayon-test/src/workerHelpers.no-bundler.js';
async function fixture() {
  const files = { '.gitignore': encode('*'),
    [helperPath]: encode('export async function startWorkers() { return import(data.mainJS); }\n'),
    'step2cam.js': encode(`import { startWorkers } from './${helperPath}';\nexport function run_task(x) { return x; }\n`),
    'step2cam_bg.wasm': new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]) };
  const mapping = Object.fromEntries(await Promise.all(Object.entries(files).map(async ([path, data]) => [path, await hash(data)])));
  const parts = Object.keys(files).sort().flatMap(path => [encode(`${path}\0`), files[path], new Uint8Array([0])]);
  const bundle = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));let offset = 0;for (const p of parts) { bundle.set(p, offset); offset += p.length; }
  const manifest = { variant: 'threaded', engine_build_id: 'e'.repeat(64), bundle_files_sha256: mapping,
    wasm_sha256: mapping['step2cam_bg.wasm'], bindings_sha256: mapping['step2cam.js'], bundle_sha256: await hash(bundle),
    worker_helpers: helperPath, worker_helper_sha256: mapping[helperPath], owned_worker_factory_required: true };
  return { files, manifest, fetchImpl: async (url) => new Response(files[new URL(url).pathname.slice('/engine/'.length)]) };
}
test('complete captured graph is hashed and rewritten to owned Blob imports with exact compiled WASM bytes', async () => {
  const input = await fixture(), graph = await loadVerifiedEngineGraph({ ...input, baseURL: 'https://chipwise.test/engine/' });
  assert.ok(graph.module instanceof WebAssembly.Module);
  assert.equal(graph.identity.helperSha256, input.manifest.worker_helper_sha256);
  assert.equal(graph.identity.bundleSha256, input.manifest.bundle_sha256);
  const bindings = await fetch(graph.bindingsURL).then(r => r.text());
  assert.ok(bindings.includes(`from '${graph.helperURL}'`));
  assert.equal((await fetch(graph.helperURL).then(r => r.text())), new TextDecoder().decode(input.files[helperPath]));
  graph.dispose(); graph.dispose();
  assert.equal(graph.discarded, true);
  assert.throws(() => graph.module, { code: 'ENGINE_DISCARDED' });
  await assert.rejects(fetch(graph.bindingsURL));
});
test('different helper, WASM, aggregate graph, or path cannot receive a verified engine identity', async () => {
  for (const kind of ['helper', 'wasm', 'bundle', 'path']) {
    const input = await fixture();
    if (kind === 'helper') input.files[helperPath] = encode('tampered');
    if (kind === 'wasm') input.files['step2cam_bg.wasm'][7] = 1;
    if (kind === 'bundle') input.manifest.bundle_sha256 = '0'.repeat(64);
    if (kind === 'path') input.manifest.bundle_files_sha256['../foreign.js'] = '0'.repeat(64);
    await assert.rejects(loadVerifiedEngineGraph({ ...input, baseURL: 'https://chipwise.test/engine/' }), { code: 'ENGINE_ARTIFACT_MISMATCH' });
  }
});
test('abort and oversized artifact preflight create no executable Blob URLs', async () => {
  const input = await fixture();
  let made = 0;
  const options = { ...input, baseURL: 'https://chipwise.test/engine/', createObjectURL: () => { made++; return 'blob:unused'; } };
  const abort = new AbortController(); abort.abort();
  await assert.rejects(loadVerifiedEngineGraph({ ...options, signal: abort.signal }), { name: 'AbortError' });
  await assert.rejects(loadVerifiedEngineGraph({ ...options, fetchImpl: async () => new Response('', { headers: { 'content-length': String(64 * 1024 * 1024 + 1) } }) }), { code: 'ENGINE_ARTIFACT_MISMATCH' });
  assert.equal(made, 0);
});

test('manifest mutation while compile awaits cannot relabel already captured graph bytes', async () => {
  const input = await fixture();
  const original = structuredClone(input.manifest);
  let finish, compiling;
  const began = new Promise(resolve => { compiling = resolve; });
  const pending = loadVerifiedEngineGraph({ ...input, baseURL: 'https://chipwise.test/engine/',
    compile: async bytes => { const module = await WebAssembly.compile(bytes);compiling();return new Promise(resolve => { finish = () => resolve(module); }); } });
  await began;
  input.manifest.engine_build_id = 'f'.repeat(64);
  input.manifest.variant = 'single';
  input.manifest.bundle_sha256 = 'f'.repeat(64);
  input.manifest.bundle_files_sha256[helperPath] = 'f'.repeat(64);
  finish();
  const graph = await pending;
  assert.equal(graph.identity.buildId, original.engine_build_id);
  assert.equal(graph.identity.variant, original.variant);
  assert.equal(graph.identity.sourceGraphSha256, original.bundle_sha256);
  assert.deepEqual(graph.rawFileSha256, original.bundle_files_sha256);
  graph.dispose();
});
