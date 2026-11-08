import test from 'node:test';
import assert from 'node:assert/strict';
import { createThreadedRuntime, threadedCapabilities, createOwnedRayonPool, requestSharedCancellation, validateContextRetirement } from '../threaded-runtime.js';

const environment={ crossOriginIsolated:true,workerContext:true,sharedArrayBuffer:true,atomics:true };
const identity={ wasmSha256:'a'.repeat(64),bindingsSha256:'b'.repeat(64),buildId:'c'.repeat(64),sourceGraphSha256:'d'.repeat(64),bundleSha256:'d'.repeat(64),variant:'threaded',apiVersion:1 };
const taskJSON='{"version":1,"taskFingerprint":"unchanged-signed-descriptor"}';
const token={ epoch:'group-1',weight:3,policy:'admitted-usable-contexts-v1',owner:'main-broker' };
const deferred=() => { let resolve,reject;const promise=new Promise((a,b) => { resolve=a;reject=b; });return { promise,resolve,reject }; };
const tick=() => new Promise((resolve) => setTimeout(resolve,0));
const expected={ epoch:token.epoch,innerWorkers:2,sourceGraphSha256:identity.sourceGraphSha256,graphDisposed:true };
const receipt=(changes={}) => ({ closed:true,contextRetired:true,contextDisposed:true,policyStatus:'contexts-retired',retirement:'termination-issued',
  actualExitConfirmed:false,epoch:token.epoch,creationSealed:true,pendingCreations:0,ownedWorkers:0,terminationRequested:3,callerWorkers:1,childWorkers:2,...changes });

// Lifecycle mocks over actual shared WebAssembly.Memory, not browser Rayon or
// physical exit proof. MAIN alone owns real worker handles and admission leases.
function setup({ start,close,moduleChanges={},innerWorkers=2,admissionToken=token,memory }={}) {
  const trace=[],children=[];memory??=new WebAssembly.Memory({ initial:1,maximum:2,shared:true });
  const child=(id) => ({ id,requested:false,terminate() { this.requested=true;trace.push(`terminate-request:${id}`); } });
  const module={
    engine_identity:() => JSON.stringify({ buildId:identity.buildId,variant:identity.variant,apiVersion:1 }),
    initThreadPool:async (n) => { trace.push(`init:${n}`); },configure_preflight_workers:(n) => { trace.push(`configure:${n}`); },
    reset_preflight_metrics:() => trace.push('reset-metrics'),run_task:(task) => { trace.push('run-task');return task; },
    preflight_metrics:() => JSON.stringify({ requested_jobs:8,started_jobs:8,finished_jobs:8,active_jobs:0,peak_active_jobs:innerWorkers,rayon_worker_indices:Array.from({ length:innerWorkers },(_,i) => i) }),
    ...moduleChanges,
  };
  const poolOwner={ externalTeardown:true,
    async start(context) {
      if (start) return start(context,{ trace,child,children });
      for (let i=0;i<context.innerWorkers;i++) { const worker=child(i);children.push(worker);context.registerChild(worker); }
      await context.initialize();
    },
    async close(context) {
      trace.push('local-helper-close');if (close) return close(context,{ trace,children });
      children.forEach((worker) => worker.terminate());
      return { scope:'child-helper-bookkeeping',retainedChildHandles:0,pendingCreations:0,actualExitConfirmed:false };
    },
  };
  const verifiedEngine={ module,memory,wasmExports:{ memory },identity };
  return { trace,module,memory,children,poolOwner,verifiedEngine,
    runtime:createThreadedRuntime({ verifiedEngine,innerWorkers,admissionToken,poolOwner,environment }) };
}

test('unavailable capability returns MAIN decision request without fallback or local admission',async () => {
  const base=setup();
  for (const change of [
    { environment:{ ...environment,crossOriginIsolated:false } },{ environment:{ ...environment,workerContext:false } },
    { verifiedEngine:{ ...base.verifiedEngine,memory:new WebAssembly.Memory({ initial:1 }) } },
    { verifiedEngine:{ ...base.verifiedEngine,identity:{ ...identity,sourceGraphSha256:undefined } } },
    { verifiedEngine:{ ...base.verifiedEngine,identity:{ ...identity,bundleSha256:'e'.repeat(64) } } },
    { poolOwner:{ ...base.poolOwner,externalTeardown:false } },
  ]) {
    const runtime=createThreadedRuntime({ verifiedEngine:base.verifiedEngine,innerWorkers:2,admissionToken:token,poolOwner:base.poolOwner,environment,...change });
    const out=await runtime.run({ taskJSON,fallback:() => assert.fail('worker cannot choose baseline') });
    assert.equal(out.mode,'single-required');assert.equal(out.requiresMainRetirement,true);assert.equal(out.actualExitConfirmed,false);
  }
  assert.deepEqual(base.trace,[]);
});

test('generic worker global cannot satisfy dedicated caller requirement',() => {
  const previous=Object.getOwnPropertyDescriptor(globalThis,'WorkerGlobalScope');
  Object.defineProperty(globalThis,'WorkerGlobalScope',{ configurable:true,value:class { static [Symbol.hasInstance]() { return true; } } });
  try { const c=setup();assert.ok(threadedCapabilities({ verifiedEngine:c.verifiedEngine,poolOwner:c.poolOwner }).reasons.includes('dedicated_worker_caller_required')); }
  finally { if (previous) Object.defineProperty(globalThis,'WorkerGlobalScope',previous);else delete globalThis.WorkerGlobalScope; }
});

test('MAIN token is already acquired usable-context admission without release authority',async () => {
  for (const admissionToken of [null,{ ...token,weight:2 },{ ...token,owner:'caller' },{ ...token,policy:'os-threads' },{ ...token,epoch:'' },{ ...token,release:() => assert.fail('caller release') }]) {
    const c=setup({ admissionToken });assert.equal((await c.runtime.initialize()).reason,'main_owned_admission_token_required');assert.deepEqual(c.trace,[]);
  }
  const supplied={ ...token },c=setup({ admissionToken:supplied });supplied.epoch='relabelled';
  assert.deepEqual((await c.runtime.initialize()).admission,token);assert.equal(Object.isFrozen(c.runtime.state.admission),true);
  assert.equal(c.runtime.release,undefined);await c.runtime.dispose();assert.equal(c.runtime.state.admission.weight,3);
});

test('run captures exact primitive task before startup and never invokes arbitrary operation callbacks',async () => {
  const gate=deferred(),c=setup({ moduleChanges:{ initThreadPool:() => gate.promise } });
  await assert.rejects(c.runtime.run({ operation:async () => assert.fail('raw callback') }),{ code:'INVALID_REQUEST' });
  for (const value of ['',null,{},new String(taskJSON)]) await assert.rejects(c.runtime.run({ taskJSON:value }),{ code:'INVALID_REQUEST' });
  const request={ taskJSON },pending=c.runtime.run(request);request.taskJSON='changed';gate.resolve();assert.equal((await pending).result,taskJSON);await c.runtime.dispose();
});

test('signed synchronous result remains exact and local shutdown never claims group retirement or exit',async () => {
  const signed='{"stamp":{"requestId":"r1"},"resultFingerprint":"signed-output","program":"G21\\nM2"}';
  const c=setup({ moduleChanges:{ run_task:(task) => { assert.equal(task,taskJSON);return signed; } } });
  const [a,b]=await Promise.all([c.runtime.initialize(),c.runtime.initialize()]);assert.equal(a.mode,'shared-wasm');assert.equal(b.mode,'shared-wasm');
  assert.equal(c.trace.filter((x) => x==='init:2').length,1);assert.equal((await c.runtime.run({ taskJSON })).result,signed);
  const [first,second]=await Promise.all([c.runtime.dispose(),c.runtime.dispose()]);assert.equal(first,second);
  assert.equal(first.scope,'caller-local');assert.equal(first.contextRetired,false);assert.equal(first.actualExitConfirmed,false);assert.equal(first.requiresMainRetirement,true);
  assert.equal(c.trace.filter((x) => x==='local-helper-close').length,1);
  assert.throws(() => validateContextRetirement(first,expected),{ code:'THREAD_CONTEXT_RETIREMENT_UNPROVED' });
});

test('cancellation after synchronous export rejects result and merely requests local shutdown',async () => {
  const controller=new AbortController();const c=setup({ moduleChanges:{ run_task:() => { c.trace.push('entered');controller.abort();c.trace.push('returned');return taskJSON; } } });
  await assert.rejects(c.runtime.run({ taskJSON,signal:controller.signal }),{ name:'AbortError' });await c.runtime.dispose();
  assert.ok(c.trace.includes('returned'));assert.equal(c.runtime.localShutdown.contextRetired,false);
});

test('async export replacement is a refusal and cannot invoke worker-local fallback',async () => {
  const c=setup({ moduleChanges:{ run_task:() => Promise.resolve(taskJSON) } });
  await assert.rejects(c.runtime.run({ taskJSON,fallback:() => assert.fail('worker fallback') }),{ code:'THREAD_EXPORT_CONTRACT_INVALID' });await c.runtime.dispose();
});

test('initialization failure requests MAIN action without awaiting a hanging local diagnostic',async () => {
  const stopping=deferred(),c=setup({ moduleChanges:{ initThreadPool:async () => { throw new Error('init failed'); } },close:() => stopping.promise });
  const out=await c.runtime.run({ taskJSON,fallback:() => assert.fail('worker fallback') });assert.equal(out.mode,'single-required');assert.equal(out.requiresMainRetirement,true);
  assert.equal(c.runtime.state.phase,'stopping-locally');stopping.resolve({ scope:'child-helper-bookkeeping' });await c.runtime.dispose();
});

test('startup abort settles without helper response and cannot later configure a retired instance',async () => {
  const starting=deferred(),stopping=deferred(),c=setup({ moduleChanges:{ initThreadPool:() => starting.promise },close:() => stopping.promise });
  const controller=new AbortController(),pending=c.runtime.initialize({ signal:controller.signal });controller.abort();await assert.rejects(pending,{ name:'AbortError' });
  starting.resolve();await tick();assert.equal(c.trace.some((x) => x.startsWith('configure:')),false);stopping.resolve({ scope:'child-helper-bookkeeping' });await c.runtime.dispose();
  await assert.rejects(c.runtime.initialize(),{ code:'THREAD_RUNTIME_CLOSED' });
});

test('modeled error stays refusal while WASM trap returns only a MAIN retirement request',async () => {
  let c=setup({ moduleChanges:{ run_task:() => { throw new Error('invalid authored input'); } } });await assert.rejects(c.runtime.run({ taskJSON }),/invalid authored input/);await c.runtime.dispose();
  c=setup({ moduleChanges:{ run_task:() => { throw new WebAssembly.RuntimeError('trap'); } } });const out=await c.runtime.run({ taskJSON,fallback:() => assert.fail('worker fallback') });
  assert.equal(out.mode,'single-required');assert.equal(out.reason,'trap');assert.equal(out.requiresMainRetirement,true);await c.runtime.dispose();
});

test('complete MAIN receipt with disposed exact source graph passes logical retirement policy',() => {
  const out=validateContextRetirement(receipt(),expected);assert.equal(out.actualExitConfirmed,false);assert.equal(out.budgetPolicy,'admitted-usable-contexts-v1');
  assert.equal(out.sourceGraphSha256,identity.sourceGraphSha256);assert.equal(out.graphDisposed,true);assert.equal(out.terminationRequested,3);
  assert.equal(out.ownedWorkers,0); // Handle bookkeeping; no physical live-thread measurement.
  assert.equal(validateContextRetirement(receipt({ childWorkers:0,terminationRequested:1 }),expected).contextRetired,true);
  // MAIN pre-start cancellation never acquired a caller/child handle. The same
  // sealed/disposed epoch policy, not a separate release path, permits cleanup.
  const neverCreated=validateContextRetirement(receipt({ callerWorkers:0,childWorkers:0,terminationRequested:0 }),expected);
  assert.equal(neverCreated.contextRetired,true);assert.equal(neverCreated.actualExitConfirmed,false);
});

test('open races, missing ownership, terminate errors, stale epoch and physical-exit claims fail closed',() => {
  for (const change of [{ closed:false },{ contextRetired:false },{ contextDisposed:false },{ creationSealed:false },{ pendingCreations:1 },{ epoch:'old' },{ ownedWorkers:1 },
    { terminationRequested:2 },{ childWorkers:3,terminationRequested:4 },{ callerWorkers:0,terminationRequested:2 },{ callerWorkers:0,childWorkers:0,terminationRequested:1 },
    { callerWorkers:0,childWorkers:1,terminationRequested:1 },{ actualExitConfirmed:true },{ policyStatus:'exited' },{ retirement:'joined' },
    { errors:['terminate threw'] },{ terminationErrors:['failed'] },{ unownedChildren:1 },{ sourceGraphSha256:'f'.repeat(64) }]) {
    assert.throws(() => validateContextRetirement(receipt(change),expected),{ code:'THREAD_CONTEXT_RETIREMENT_UNPROVED' });
  }
  assert.throws(() => validateContextRetirement({ closed:true,pendingCreations:0,liveWorkers:0 },expected),{ code:'THREAD_CONTEXT_RETIREMENT_UNPROVED' });
});

test('MAIN must dispose its graph references and bind exact epoch and source identity independently of helper ACK',() => {
  for (const change of [{ graphDisposed:false },{ graphDisposed:undefined },{ sourceGraphSha256:undefined },{ epoch:'' }]) {
    assert.throws(() => validateContextRetirement(receipt(),{ ...expected,...change }),{ code:'THREAD_RETIREMENT_CONTEXT_INVALID' });
  }
});

test('replacement refuses same-realm old module or shared memory even after local shutdown',async () => {
  const c=setup();await c.runtime.initialize();await c.runtime.dispose();
  const duplicate=createThreadedRuntime({ verifiedEngine:c.verifiedEngine,innerWorkers:2,admissionToken:{ ...token,epoch:'new' },poolOwner:c.poolOwner,environment });
  assert.equal((await duplicate.initialize()).reason,'engine_or_shared_memory_already_claimed');
  const reused=setup({ memory:c.memory,admissionToken:{ ...token,epoch:'new' } });assert.equal((await reused.runtime.initialize()).reason,'engine_or_shared_memory_already_claimed');
  const fresh=setup({ admissionToken:{ ...token,epoch:'fresh' } });assert.equal((await fresh.runtime.initialize()).mode,'shared-wasm');assert.notEqual(fresh.memory,c.memory);assert.notEqual(fresh.memory.buffer,c.memory.buffer);await fresh.runtime.dispose();
});

test('verified artifact and admission epoch cannot be relabelled during asynchronous startup',async () => {
  const gate=deferred(),c=setup({ moduleChanges:{ initThreadPool:() => gate.promise } }),suppliedIdentity={ ...identity },suppliedToken={ ...token };
  const runtime=createThreadedRuntime({ verifiedEngine:{ ...c.verifiedEngine,identity:suppliedIdentity },innerWorkers:2,admissionToken:suppliedToken,poolOwner:c.poolOwner,environment });
  const pending=runtime.initialize();suppliedIdentity.sourceGraphSha256='e'.repeat(64);suppliedToken.epoch='changed';gate.resolve();const out=await pending;
  assert.equal(out.identity.sourceGraphSha256,identity.sourceGraphSha256);assert.equal(out.admission.epoch,token.epoch);await runtime.dispose();
});

test('concurrent chains and metrics beyond admitted inner count are refused',async () => {
  const gate=deferred(),c=setup({ moduleChanges:{ initThreadPool:() => gate.promise } }),pending=c.runtime.run({ taskJSON });
  await assert.rejects(c.runtime.run({ taskJSON }),{ code:'THREAD_RUNTIME_BUSY' });gate.resolve();await pending;await c.runtime.dispose();
  const invalid=setup({ moduleChanges:{ preflight_metrics:() => JSON.stringify({ requested_jobs:8,started_jobs:8,finished_jobs:8,active_jobs:0,peak_active_jobs:3,rayon_worker_indices:[0,1,2] }) } });
  await assert.rejects(invalid.runtime.run({ taskJSON }),{ code:'THREAD_METRICS_INVALID' });await invalid.runtime.dispose();
});

test('cooperative flag requires exported descriptor and never substitutes for MAIN retirement',async () => {
  const c=setup({ moduleChanges:{ preflight_cancel_descriptor:() => JSON.stringify({ format:'chipwise-shared-cancel',version:1,engineBuildId:identity.buildId,byteOffset:16,element:'u32' }) } });
  await c.runtime.initialize();assert.equal(c.runtime.cancellation.buffer,c.memory.buffer);assert.equal(requestSharedCancellation(c.runtime.cancellation),true);
  await assert.rejects(c.runtime.run({ taskJSON }),{ name:'AbortError' });assert.equal(c.trace.includes('run-task'),false);await c.runtime.dispose();
  assert.equal(c.runtime.localShutdown.contextRetired,false);assert.equal(requestSharedCancellation({ buffer:new ArrayBuffer(16),byteOffset:0,element:'u32' }),false);
});

test('skipped or repeated engine initialization never configures a pool',async () => {
  for (const repeat of [false,true]) {
    const c=setup({ start:async (owner,{ child,children }) => { for (let i=0;i<owner.innerWorkers;i++) { const w=child(i);children.push(w);owner.registerChild(w); }if (repeat) { await owner.initialize();await owner.initialize(); } } });
    assert.equal((await c.runtime.initialize()).mode,'single-required');assert.equal(c.trace.some((x) => x.startsWith('configure:')),false);await c.runtime.dispose();
  }
});

test('zero child-helper handles remain local bookkeeping, never MAIN retirement or physical exit',async () => {
  let factory;const handles=[];
  const helpers={ setThreadWorkerFactory:(f) => { factory=f; },threadWorkerCount:() => handles.filter((w) => !w.requested).length,
    terminateThreadWorkers:async () => { handles.forEach((w) => w.terminate());return { closed:true,pendingCreations:0,liveWorkers:0 }; } };
  const owner=createOwnedRayonPool({ helpers,externalTeardown:true,ownedWorkerFactory:() => { const w={ requested:false,terminate() { this.requested=true; } };handles.push(w);return w; } });
  await owner.start({ registerChild:() => {},initialize:async () => { await Promise.all([factory('worker.js'),factory('worker.js')]); } });const diagnostic=await owner.close();
  assert.equal(diagnostic.scope,'child-helper-bookkeeping');assert.equal(diagnostic.actualExitConfirmed,false);assert.equal(diagnostic.retainedChildHandles,0);assert.equal(diagnostic.terminationRequestsCompleted,true);
  assert.throws(() => validateContextRetirement(diagnostic,expected),{ code:'THREAD_CONTEXT_RETIREMENT_UNPROVED' });
});

test('late factory handles still reach helper tracking after local registration refuses',async () => {
  const factoryGate=deferred(),terminationGate=deferred(),controller=new AbortController(),handles=new Set(),trace=[];let factory,pending;
  const helpers={ setThreadWorkerFactory:(f) => { factory=f; },threadWorkerCount:() => handles.size,
    async terminateThreadWorkers() { await pending;await Promise.all([...handles].map(async (w) => { await w.terminate();handles.delete(w); }));return { closed:true,pendingCreations:0,liveWorkers:0 }; } };
  const worker={ async terminate() { trace.push('terminate-request');await terminationGate.promise; } };
  const owner=createOwnedRayonPool({ helpers,externalTeardown:true,ownedWorkerFactory:() => factoryGate.promise });
  const starting=owner.start({ signal:controller.signal,registerChild:() => { throw new Error('facade retired'); },initialize:() => { pending=factory('worker.js').then((w) => { handles.add(w);trace.push('helper-owned'); });return pending; } });
  const refused=assert.rejects(starting,/facade retired/);await tick();controller.abort();let settled=false;const closing=owner.close().then((out) => { settled=true;return out; });
  factoryGate.resolve(worker);await tick();assert.equal(settled,false);assert.deepEqual(trace,['helper-owned','terminate-request']);terminationGate.resolve();await refused;assert.equal((await closing).actualExitConfirmed,false);
});

test('local termination failure stays diagnostic and cannot mint a successful MAIN receipt',async () => {
  const c=setup({ close:async () => { throw new Error('terminate proxy threw'); } });await c.runtime.initialize();await assert.rejects(c.runtime.dispose(),/terminate proxy threw/);
  assert.equal(c.runtime.localShutdown.contextRetired,false);assert.throws(() => validateContextRetirement(c.runtime.localShutdown,expected),{ code:'THREAD_CONTEXT_RETIREMENT_UNPROVED' });
});

test('actual synchronous stream export preserves signed result and captures immediate return with isolated callback arrays',async () => {
  const emitted=[],positions=new Float32Array(new SharedArrayBuffer(24)),flags=new Uint8Array(new SharedArrayBuffer(1));
  positions.set([1,2,3,4,5,6]);flags[0]=1;
  const signed={ version:1,stamp:{ requestId:'stream' },resultFingerprint:'native-signed' };
  const c=setup({ moduleChanges:{ run_task_stream:(task,context,options,callback) => {
    assert.equal(task,taskJSON);assert.deepEqual(JSON.parse(context),{ attemptId:'real-attempt',jobFingerprint:'job' });
    assert.deepEqual(JSON.parse(options),{ maxPreviewBytes:1024,simulation:{ maxBytes:1024 } });
    callback('{"sequence":0}',positions,flags);
    return JSON.stringify({ result:signed,preview:{ emittedBytes:100 },simulation:{ available:true,handle:'native' } });
  } } });
  const result=await c.runtime.run({ taskJSON,stream:{ context:{ attemptId:'real-attempt',jobFingerprint:'job' },options:{ maxPreviewBytes:1024,simulation:{ maxBytes:1024 } } },onPreview:value=>emitted.push(value) });
  assert.deepEqual(JSON.parse(result.result),signed);assert.equal(result.auxiliary.transportTaskId,'real-attempt');
  assert.equal(result.auxiliary.simulation.handle,'native');assert.equal(result.metrics.peak_active_jobs,2);
  assert(result.execution.finishedAt>=result.execution.startedAt);
  assert(emitted[0].positions.buffer instanceof ArrayBuffer);assert(emitted[0].flags.buffer instanceof ArrayBuffer);
  assert.notEqual(emitted[0].positions.buffer,positions.buffer);positions[0]=99;assert.equal(emitted[0].positions[0],1);
  await c.runtime.dispose();
});

test('stream options are captured before async initialization and a missing export requests main fallback',async () => {
  const gate=deferred();let observed;
  const c=setup({ moduleChanges:{ initThreadPool:()=>gate.promise,run_task_stream:(_task,context)=>{ observed=JSON.parse(context);return JSON.stringify({ result:{ version:1 } }); } } });
  const stream={ context:{ attemptId:'original' },options:{} },pending=c.runtime.run({ taskJSON,stream });
  stream.context.attemptId='mutated';gate.resolve();await pending;assert.equal(observed.attemptId,'original');await c.runtime.dispose();
  const absent=setup();await assert.rejects(absent.runtime.run({ taskJSON,stream:{ context:{},options:{} } }),{ code:'THREADS_UNAVAILABLE' });await absent.runtime.dispose();
});
