import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { ComputeResultCache, reusableTask } from '../cache.mjs';

const hash = (bytes) => createHash('sha256').update(bytes).digest('hex');
const digest = async (bytes) => hash(bytes);
const engine = { wasmSha256:'a'.repeat(64), bindingsSha256:'b'.repeat(64), buildId:'source-digest:single', variant:'single', apiVersion:1 };
const extraction = () => ({ name:'part.step', selectedPart:0, analysis:{ features:[] },
  mesh:{ positions:[0,0,0,1,0,0,0,1,0], indices:[0,1,2] },
  geometry:{ positions:new Float32Array([0,0,0,1,0,0,0,1,0]), indices:new Uint32Array([0,1,2]) } });
const cache = (options = {}) => new ComputeResultCache({ digest, ...options });
function task(requestId = 'old') {
  return { version:1, id:'setup-top-task', setup:'top', taskFingerprint:'1'.repeat(64),
    stamp:{ requestId, projectRevision:requestId === 'old' ? 1 : 2, engineBuildId:engine.buildId, apiVersion:1, sourceHash:hash('STEP-source') },
    manifest:{ stock:{ size:[10,20,5], initialPose:[0,0,12] }, machine:{ max_feed_mm_min:1000 },
      fixtures:[{ size:[5,5,5], origin:[-10,0,0] }], verification:{ budget:1000 },
      operations:[{ id:'cut1', feed:100 },{ id:'cut2', feed:150 }], tools:[{ id:'mill', diameter:6, flutes:3 }] },
    requestedOperations:[{ id:'cut1', status:'queued' },{ id:'cut2', status:'queued' }], dependsOn:[], independentStock:true,
    preparationComplete:true, planningFingerprint:'4'.repeat(64), sourceBinding:{ source_sha256:hash('STEP-source'), part:0 } };
}
function resultFor(descriptor) {
  return { version:1, id:descriptor.id, setup:descriptor.setup, taskFingerprint:descriptor.taskFingerprint,
    stamp:structuredClone(descriptor.stamp), resultFingerprint:'2'.repeat(64), status:'complete', error:null, obstruction:null,
    export:{ eligible:true }, program:{ setup:descriptor.setup, taskFingerprint:descriptor.taskFingerprint,
      stamp:structuredClone(descriptor.stamp), nc:'G21\nM2\n', uncertain:0, uncertainMaterialReports:0,
      checks:{ motion_readback:'passed', restricted_linuxcnc_modal_readback:'passed' },
      verification:{ uncertainMotions:0, uncertainMaterialReports:0 },
      operations:descriptor.requestedOperations.map(({ id }) => ({ id, uncertain:0, uncertain_material:0 })) },
    operationOutcomes:descriptor.requestedOperations.map(({ id }) => ({ id, status:'generated', uncertain:0, uncertainMotions:0, uncertainMaterialReports:0 })) };
}
// Unit stand-in for Rust's verified semantic key. The production JS cache never
// derives this key from task fields or recomputes a Rust signature.
const semanticKey = (descriptor) => hash(JSON.stringify({ manifest:descriptor.manifest,
  sourceHash:descriptor.stamp.sourceHash, id:descriptor.id, requestedOperations:descriptor.requestedOperations }));

test('extraction key uses actual copied source bytes, selected part and every artifact identity field', async () => {
  const store = cache();
  const bytes = new Uint8Array([1,2,3]);
  const pending = store.extractionKey({ bytes, name:'part.step', selectedPart:0, engine });
  bytes[0] = 9;
  const key = await pending;
  assert.equal(key, await store.extractionKey({ bytes:new Uint8Array([1,2,3]), name:'part.step', selectedPart:0, engine }));
  assert.notEqual(key, await store.extractionKey({ bytes, name:'part.step', selectedPart:0, engine }));
  for (const change of [{ selectedPart:1 },{ name:'different.step' },{ engine:{ ...engine, wasmSha256:'c'.repeat(64) } },
    { engine:{ ...engine, bindingsSha256:'c'.repeat(64) } },{ engine:{ ...engine, buildId:'new' } },
    { engine:{ ...engine, variant:'parallel' } },{ engine:{ ...engine, apiVersion:2 } }]) {
    assert.notEqual(key, await store.extractionKey({ bytes:new Uint8Array([1,2,3]), name:'part.step', selectedPart:0, engine, ...change }));
  }
});

test('missing or mismatched actual engine identity disables reuse', async () => {
  const store = cache();
  for (const field of Object.keys(engine)) {
    const incomplete = { ...engine }; delete incomplete[field];
    assert.equal(await store.extractionKey({ bytes:new Uint8Array([1]), name:'part.step', engine:incomplete }), null);
  }
  const descriptor = task();
  assert.equal(await store.taskKey({ task:descriptor, semanticKey:semanticKey(descriptor), engine:{ ...engine, buildId:'foreign' } }), null);
  assert.equal(await store.taskKey({ task:descriptor, semanticKey:semanticKey(descriptor), engine:{ ...engine, apiVersion:2 } }), null);
  assert.equal(await store.taskKey({ task:descriptor, semanticKey:'operation-id-only', engine }), null);
  descriptor.stamp.sourceHash = 'unverified-source-hint';
  assert.equal(await store.taskKey({ task:descriptor, semanticKey:'c'.repeat(64), engine }), null);
  for (const mutate of [
    (t) => { t.preparationComplete = false; },(t) => { t.independentStock = false; },
    (t) => { t.dependsOn = ['prior-stock']; },(t) => { t.sourceBinding.part = null; },
    (t) => { t.sourceBinding.source_sha256 = hash('foreign-source'); },(t) => { delete t.planningFingerprint; },
  ]) {
    const incomplete = task(); mutate(incomplete);
    assert.equal(await store.taskKey({ task:incomplete, semanticKey:'c'.repeat(64), engine }), null);
    assert.equal(store.putTask('task:v1:'+'c'.repeat(64), { task:incomplete, result:resultFor(incomplete) }), false);
  }
});

test('feed-only edits reuse extraction and clones survive caller edits and transfers', async () => {
  const store = cache();
  const input = { bytes:new Uint8Array([1,2,3]), name:'part.step', selectedPart:0, engine };
  const key = await store.extractionKey(input);
  const source = extraction();
  assert.equal(store.putExtraction(key, source), true);
  source.mesh.positions[0] = 200;
  const first = store.getExtraction(key);
  assert.equal(first.mesh.positions[0], 0);
  structuredClone(first.geometry, { transfer:[first.geometry.positions.buffer, first.geometry.indices.buffer] });
  first.mesh.positions[0] = 400;
  const keyAfterFeedEdit = await store.extractionKey({ ...input, feed_mm_min:500, projectRevision:2 });
  const second = store.getExtraction(keyAfterFeedEdit);
  assert.equal(second.mesh.positions[0], 0);
  assert.equal(second.geometry.positions.length, 9);
});

test('whole task key preserves independent setup reuse and invalidates all declared stock-chain dependencies', async () => {
  const store = cache(); const original = task();
  const key = await store.taskKey({ task:original, semanticKey:semanticKey(original), engine });
  const unrelatedSetup = task(); unrelatedSetup.setup = 'bottom'; unrelatedSetup.manifest.operations[0].feed = 900;
  // Changing a different setup cannot change this task's exact manifest/key.
  assert.equal(key, await store.taskKey({ task:task('new'), semanticKey:semanticKey(task('new')), engine }));
  const mutations = [
    (t) => { t.manifest.operations[0].feed++; },
    (t) => { t.manifest.operations.reverse(); },
    (t) => { t.manifest.tools[0].diameter++; },
    (t) => { t.manifest.tools[0].flutes++; },
    (t) => { t.manifest.machine.max_feed_mm_min++; },
    (t) => { t.manifest.fixtures[0].origin[0]++; },
    (t) => { t.manifest.stock.initialPose[2]++; },
    (t) => { t.manifest.stock.size[2]++; },
    (t) => { t.manifest.verification.budget++; },
    (t) => { t.stamp.sourceHash = hash('other-STEP'); },
  ];
  for (const mutate of mutations) {
    const changed = task(); mutate(changed);
    assert.notEqual(key, await store.taskKey({ task:changed, semanticKey:semanticKey(changed), engine }));
  }
});

test('partial, refused, uncertain, foreign or unchecked results are never stored', async () => {
  const descriptor = task(); const key = await cache().taskKey({ task:descriptor, semanticKey:semanticKey(descriptor), engine });
  const mutations = [
    (r) => { r.status = 'partial'; },(r) => { r.status = 'refused'; },(r) => { r.status = 'uncertain'; },
    (r) => { r.error = 'generation failed'; },(r) => { r.program.uncertain = 1; },
    (r) => { r.program.uncertainMaterialReports = 1; },(r) => { r.program.verification.uncertainMotions = 1; },
    (r) => { r.program.checks.motion_readback = 'unavailable'; },(r) => { r.operationOutcomes[0].status = 'blocked'; },
    (r) => { r.operationOutcomes.pop(); },(r) => { r.program.operations[1].id = 'cut1'; },
    (r) => { r.program.stamp.requestId = 'other'; },(r) => { r.stamp.projectRevision++; },
    (r) => { r.taskFingerprint = '3'.repeat(64); },(r) => { r.export.eligible = false; },
  ];
  for (const mutate of mutations) {
    const store = cache(); const value = resultFor(descriptor); mutate(value);
    assert.equal(store.putTask(key, { task:descriptor, result:value }), false);
    assert.equal(store.stats.entries, 0);
  }
});

test('reuse calls the engine rebind and never directly accepts old-generation signatures', async () => {
  const store = cache(); const oldTask = task(); const oldResult = resultFor(oldTask);
  const key = await store.taskKey({ task:oldTask, semanticKey:semanticKey(oldTask), engine });
  store.putTask(key, { task:oldTask, result:oldResult });
  const current = task('new'); current.taskFingerprint = '3'.repeat(64);
  assert.equal(reusableTask(current, oldResult), false);
  let rebound = 0;
  const reused = await store.reuseTask({ key, task:current, run:() => assert.fail('unexpected regeneration'),
    rebind:async (priorTask, priorResult, nextTask) => {
      rebound++; assert.deepEqual(priorTask, oldTask); assert.deepEqual(priorResult, oldResult); assert.deepEqual(nextTask, current);
      return resultFor(nextTask);
    } });
  assert.equal(rebound, 1); assert.equal(reused.cacheHit, true);
  assert.equal(reused.result.stamp.requestId, 'new');
  assert.equal(oldResult.stamp.requestId, 'old');
  assert.equal(store.getTask(key).result.stamp.requestId, 'old');
});

test('a rejected or unavailable rebind regenerates without inventing a cache hit', async () => {
  const store = cache(); const descriptor = task(); const key = await store.taskKey({ task:descriptor, semanticKey:semanticKey(descriptor), engine });
  store.putTask(key, { task:descriptor, result:resultFor(descriptor) });
  let runs = 0;
  const fresh = await store.reuseTask({ key, task:descriptor, run:async () => { runs++; return resultFor(descriptor); },
    rebind:async () => { throw new Error('Rust rejected the original content fingerprint'); } });
  assert.equal(fresh.cacheHit, false); assert.equal(runs, 1);
  assert.equal(store.stats.candidateHits, 1);
  assert.equal(store.stats.hits, undefined);
  const noApi = await store.reuseTask({ key, task:descriptor, run:async () => { runs++; return resultFor(descriptor); } });
  assert.equal(noApi.cacheHit, false); assert.equal(runs, 2);
});

test('cancellation cannot populate caches or return a stale candidate', async () => {
  const store = cache(); const descriptor = task(); const key = await store.taskKey({ task:descriptor, semanticKey:semanticKey(descriptor), engine });
  const controller = new AbortController();
  await assert.rejects(store.reuseTask({ key, task:descriptor, signal:controller.signal,
    run:async () => { controller.abort(); return resultFor(descriptor); } }), { name:'AbortError' });
  assert.equal(store.stats.entries, 0);
  store.putTask(key, { task:descriptor, result:resultFor(descriptor) });
  const nextController = new AbortController();
  await assert.rejects(store.reuseTask({ key, task:descriptor, signal:nextController.signal,
    rebind:async () => { nextController.abort(); return resultFor(descriptor); }, run:() => assert.fail('cancel must not regenerate') }), { name:'AbortError' });
});

test('LRU and byte limits bound retained clones; oversize and shared payloads are not stored', async () => {
  const store = cache({ maxEntries:2, maxBytes:100_000 });
  const keys = await Promise.all([1,2,3].map((part) => store.extractionKey({ bytes:new Uint8Array([part]), name:'part.step', engine })));
  for (const key of keys.slice(0,2)) store.putExtraction(key, extraction());
  store.getExtraction(keys[0]); store.putExtraction(keys[2], extraction());
  assert.equal(store.getExtraction(keys[1]), null);
  assert.ok(store.getExtraction(keys[0])); assert.equal(store.stats.entries, 2); assert.equal(store.stats.evictions, 1);
  const small = cache({ maxBytes:1 }); assert.equal(small.putExtraction(keys[0], extraction()), false);
  assert.equal(small.stats.entries, 0);
  if (typeof SharedArrayBuffer !== 'undefined') {
    const value = extraction(); value.extra = new Uint8Array(new SharedArrayBuffer(100));
    assert.equal(store.putExtraction(keys[0], value), false);
  }
  store.clear(); assert.equal(store.stats.bytes, 0); assert.equal(store.stats.entries, 0);
});
