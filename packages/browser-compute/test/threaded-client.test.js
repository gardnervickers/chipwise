import test from 'node:test';
import assert from 'node:assert/strict';
Object.defineProperty(globalThis, 'navigator', { value:{ hardwareConcurrency:5 }, configurable:true });
const { createThreadedComputeClient } = await import('../threaded-job.js');
const { simulationMemoryUsage } = await import('../simulation-session.js');
const id = 'a'.repeat(64), single = 'b'.repeat(64);
const graphIdentity = { buildId:id, variant:'threaded', apiVersion:1, wasmSha256:'c'.repeat(64), bindingsSha256:'d'.repeat(64), sourceGraphSha256:'e'.repeat(64) };
const deferred = () => { let resolve, reject; const promise = new Promise((a,b) => { resolve=a; reject=b; }); return { promise,resolve,reject }; };
const tick = () => new Promise(resolve => setImmediate(resolve));
const request = () => ({ stamp:{ requestId:crypto.randomUUID(), projectId:'doc', projectRevision:1, projectFingerprint:'fp', generationId:'nonce', sourceHash:'source' },
  analysis:{}, mesh:{ positions:[0,0,0,1,0,0,0,1,0], indices:[0,1,2] }, library:{ tools:[], machine:{} }, project:{ operations:[] }, plan:{ setups:[] }, options:{ preview:false, simulation:{ maxBytes:1024 } } });
const stamp = (input, build=id) => ({ ...input.stamp, protocolVersion:1, planFingerprint:input.stamp.projectFingerprint, engineBuildId:build });
function harness({ closeGate, queryGate, startGate, loadGate, foreign=false, startupMode='shared-wasm', baseline }={}) {
  const records=[], trace=[]; let config;
  const options = { buildInfo:{ variants:{ threaded:{ directory:'step2cam-threaded' }, single:{ engine_build_id:single } } }, innerWorkers:2,
    admit:async () => { trace.push('admit'); return { weight:3, release() { trace.push('release'); } }; },
    loadGraph:async () => { if (loadGate) await loadGate.promise; return { identity:graphIdentity, bindingsURL:'blob:bindings', helperURL:'blob:helper', module:{}, discarded:false, dispose() { this.discarded=true; trace.push('graph-dispose'); } }; },
    makeBroker:configuration => {
      config=configuration; let job, binding;
      const record={ config, calls:[], activeQueries:0, peakQueries:0 }; records.push(record);
      return { get state() { return { epoch:configuration.epoch }; },
        async start() { if (startGate) await startGate.promise; return { mode:startupMode, memoryCreatedInCaller:true, sharedMemory:true, sourceGraphSha256:graphIdentity.sourceGraphSha256, compiledIdentity:{ buildId:id } }; },
        async request(action,payload) {
          record.calls.push({ action,payload });
          if (action==='prepare') {
            const s={ ...payload.context.stamp, engineBuildId:id };
            const task={ id:'task', setup:'top', stamp:s, taskFingerprint:'f'.repeat(64), dependsOn:[], sourceBinding:{ source_sha256:'source' }, stockId:'stock',
              stockProvenance:{ rotation:[[1,0,0],[0,1,0],[0,0,1]], originModel:[0,0,0] }, manifest:{ tools:[] } };
            job={ version:1, stamp:s, jobFingerprint:'job', tasks:[task] }; return job;
          }
          if (action==='run') {
            const task=payload.task;
            const nc='G21\nM2\n', ncHash=[...new Uint8Array(await crypto.subtle.digest('SHA-256',new TextEncoder().encode(nc)))].map(n=>n.toString(16).padStart(2,'0')).join('');
            const result={ version:1, stamp:foreign ? { ...job.stamp,projectRevision:99 } : job.stamp, taskFingerprint:task.taskFingerprint, resultFingerprint:'1'.repeat(64), program:{ nc } };
            binding={ stamp:task.stamp, taskFingerprint:task.taskFingerprint, setup:task.setup, sourceBinding:task.sourceBinding, stockId:task.stockId,
              resultFingerprint:result.resultFingerprint, postedNcSha256:ncHash, basis:'planned_source_motion', postedRoundedReplay:false, jobFingerprint:job.jobFingerprint,
              attemptId:payload.stream.context.attemptId, handle:'handle' };
            return { mode:'shared-wasm', result:JSON.stringify(result), metrics:{ peak_active_jobs:2 }, auxiliary:{ simulation:{ available:true, handle:'handle', metadata:{ version:1,
              payloadBytes:100, maxPayloadBytes:1024, exportAuthority:false, availableInterval:{ firstCompleted:0,lastCompleted:2 }, binding } } } };
          }
          if (action==='finish') return { version:1, stamp:job.stamp, status:'complete', programs:[payload.results[0].program] };
          if (action==='simulation-release') return true;
          if (action.startsWith('simulation-')) {
            record.activeQueries++; record.peakQueries=Math.max(record.peakQueries,record.activeQueries);
            if (queryGate) await queryGate.promise;
            record.activeQueries--;
            return { version:1, binding, handle:'handle', cursor:{ completed:payload.completed,fraction:payload.fraction }, exportAuthority:false,
              nativeGrid:[2,2],displayGrid:[2,2],displayAggregation:'minimum_lower_and_maximum_upper_over_each_complete_source_block',
              stock:{ min:[0,0,-11],max:[10,10,0] },lowerMm:[-1,-1,-1,-1],upperMm:[0,0,0,0],stockVolume:{ remaining_lower_mm3:100 },
              tool:{ tipMm:[1,2,3],assembly:{ id:'em6',holders:[{}] },sourceMotion:{ id:'1' } },frames:[] };
          }
        },
        async close() { trace.push('close'); if (closeGate) await closeGate.promise; return { epoch:configuration.epoch,closed:true,contextRetired:true,contextDisposed:true,creationSealed:true,
          policyStatus:'contexts-retired',retirement:'termination-issued',actualExitConfirmed:false,pendingCreations:0,ownedWorkers:0,callerWorkers:1,childWorkers:2,terminationRequested:3 }; },
      };
    },
    ...(baseline ? { makeBaseline:() => baseline } : {}),
  };
  return { options, records,trace, fail() { config.onEvent({ type:'group-failure',error:{ message:'caller died' } }); } };
}

test('retained native session owns full lease and memory until validated async retirement', async () => {
  const gate=deferred(), h=harness({ closeGate:gate }), client=createThreadedComputeClient(h.options);
  const response=await client.compute(request());
  assert.equal(response.simulation.available,true); assert.equal(response.threading.retirement,null);
  assert.equal(h.trace.includes('release'),false); assert.equal(simulationMemoryUsage().reservedBytes,1024);
  const snapshot=await client.seekSimulation('task',{ completed:1,fraction:0.5 });
  assert.deepEqual(snapshot.pose.tipMm,[1,2,3]); assert.equal(snapshot.pose.assembly.holders.length,1);
  assert.equal(client.releaseSimulation(),true); assert.equal(client.simulation,null);
  await tick(); assert.equal(simulationMemoryUsage().reservedBytes,1024); assert.equal(h.trace.includes('release'),false);
  gate.resolve(); await client.whenRetired();
  assert.equal(simulationMemoryUsage().reservedBytes,0); assert.deepEqual(h.trace.slice(-3),['close','graph-dispose','release']); client.dispose();
});

test('replacement retires old ownership before admitting next group', async () => {
  const h=harness(), client=createThreadedComputeClient(h.options);
  await client.compute(request());
  const next=client.compute(request());
  assert.equal(client.simulation,null);
  await next; await tick();
  assert.equal(h.trace.filter(x=>x==='close').length,1); assert.equal(h.trace.filter(x=>x==='release').length,1);
  client.dispose(); await client.whenRetired(); assert.equal(simulationMemoryUsage().reservedBytes,0);
});

test('coalesced seeks serialize broker queries and invalidate rejects active plus queued work', async () => {
  const gate=deferred(), close=deferred(), h=harness({ queryGate:gate,closeGate:close }), client=createThreadedComputeClient(h.options);
  await client.compute(request());
  const first=client.seekSimulation('task',{ completed:0,fraction:0 }), firstReject=assert.rejects(first,{ name:'AbortError' });
  const middle=client.seekSimulation('task',{ completed:1,fraction:0 }), middleReject=assert.rejects(middle,{ name:'AbortError' });
  const latest=client.seekSimulation('task',{ completed:2,fraction:0 }), lastReject=assert.rejects(latest,{ name:'AbortError' });
  client.invalidate({ projectId:'doc',projectRevision:2,projectFingerprint:'new' });
  await Promise.all([firstReject,middleReject,lastReject]); assert.equal(client.simulation,null);
  assert.equal(h.records[0].peakQueries,1); assert.equal(simulationMemoryUsage().reservedBytes,1024);
  gate.resolve(); close.resolve(); await client.whenRetired(); assert.equal(simulationMemoryUsage().reservedBytes,0); client.dispose();
});

test('idle caller failure synchronously revokes authority while quota remains held', async () => {
  const close=deferred(), h=harness({ closeGate:close }), events=[], client=createThreadedComputeClient({ ...h.options,onSimulation:e=>events.push(e) });
  await client.compute(request()); h.fail();
  assert.equal(client.simulation,null); assert.equal(simulationMemoryUsage().reservedBytes,1024);
  assert.throws(()=>client.seekSimulation('task',{ completed:0,fraction:0 }),{ code:'SIMULATION_UNAVAILABLE' });
  assert.equal(events.at(-1).type,'retire'); close.resolve(); await client.whenRetired(); client.dispose();
});

test('cancellation during pending graph acquisition tracks its eventual disposal', async () => {
  const load=deferred(), h=harness({ loadGate:load }), client=createThreadedComputeClient(h.options);
  const pending=client.compute(request()), rejected=assert.rejects(pending,{ name:'AbortError' });
  await tick(); client.cancel(); let done=false; const retirement=client.whenRetired().then(()=>{done=true;});
  await tick(); assert.equal(done,false); load.resolve(); await rejected; await retirement;
  assert.equal(h.trace.filter(x=>x==='graph-dispose').length,1); assert.equal(h.trace.filter(x=>x==='release').length,1); assert.equal(h.records.length,0); client.dispose();
});

test('fresh baseline fallback transfers live replay ownership and retires it on edit', async () => {
  let ended=0, calls=0;
  const baseline={ simulation:{ available:true,tasks:[] }, async compute(input) { calls++; return { result:{ stamp:stamp(input,single),programs:[] },simulation:this.simulation,metrics:{} }; },
    seekSimulation:async()=>({ actualBaseline:true }), simulationTimeline:async()=>({}),probeSimulation:async()=>({}),cancel(){},dispose(){ended++;} };
  const h=harness({ startupMode:'single-required',baseline }),client=createThreadedComputeClient(h.options);
  const response=await client.compute(request()); assert.equal(response.threading.mode,'single-worker-fallback'); assert.equal(ended,0); assert.equal(calls,1);
  assert.equal((await client.seekSimulation('task',{})).actualBaseline,true); assert.equal(h.trace.includes('release'),true);
  client.invalidate(); await client.whenRetired(); assert.equal(ended,1); client.dispose();
});

test('identity mismatch refuses fallback and releases only after teardown', async () => {
  const h=harness({ foreign:true }),client=createThreadedComputeClient(h.options);
  await assert.rejects(client.compute(request()),{ code:'RESULT_MISMATCH' }); await client.whenRetired(); assert.equal(client.simulation,null); assert.equal(simulationMemoryUsage().reservedBytes,0); client.dispose();
});

test('reentrant result observer releases replay and cannot return an available dead session', async () => {
  const h=harness(); let client;
  client=createThreadedComputeClient({ ...h.options,onState:state=>{ if(state.status==='ready') client.releaseSimulation(); } });
  const response=await client.compute(request()); assert.equal(response.simulation.available,false); await client.whenRetired(); assert.equal(simulationMemoryUsage().reservedBytes,0); client.dispose();
});

test('reentrant loading cancellation starts no lease and whenRetired observes all work',async () => {
  const h=harness();let client;
  client=createThreadedComputeClient({ ...h.options,onProgress:event=>{ if(event.stage==='loading') client.cancel(); } });
  await assert.rejects(client.compute(request()),{ name:'AbortError' });await client.whenRetired();
  assert.equal(h.trace.includes('admit'),false);assert.equal(simulationMemoryUsage().reservedBytes,0);client.dispose();
});

test('release during startup prevents retention without leaking the captured archive',async () => {
  const gate=deferred(),h=harness({ startGate:gate }),client=createThreadedComputeClient(h.options);
  const pending=client.compute(request());await tick();client.releaseSimulation();gate.resolve();
  const response=await pending;assert.equal(response.simulation.available,false);await client.whenRetired();
  assert.equal(h.trace.filter(x=>x==='release').length,1);assert.equal(simulationMemoryUsage().reservedBytes,0);client.dispose();
});

test('fallback preview retirement is terminal before final currentness check and cannot return stale success',async()=>{
  const h=harness({startupMode:'single-required'});let client,callbackState;
  h.options.makeBaseline=callbacks=>({simulation:{available:false},async compute(input){
    callbacks.onPreview({type:'chunk',chunk:{native:true}});
    return {result:{stamp:stamp(input,single),programs:[]},simulation:{available:false},metrics:{}};
  },cancel(){},dispose(){}});
  client=createThreadedComputeClient({...h.options,onPreview:event=>{if(event.type==='retire'){callbackState=client.state.status;client.cancel();}}});
  await assert.rejects(client.compute(request()),{name:'AbortError'});
  assert.notEqual(callbackState,'ready');assert.equal(client.state.status,'cancelled');await client.whenRetired();client.dispose();
});

test('baseline retire clears provisional use and never causes a second ready-state callback',async()=>{
  const h=harness({startupMode:'single-required'}),retireStates=[];let client;
  h.options.makeBaseline=callbacks=>({simulation:{available:false},async compute(input){
    callbacks.onPreview({type:'chunk',chunk:{native:true}});callbacks.onPreview({type:'retire',reason:'Generation finished'});
    return {result:{stamp:stamp(input,single),programs:[]},simulation:{available:false},metrics:{}};
  },cancel(){},dispose(){}});
  client=createThreadedComputeClient({...h.options,onPreview:event=>{if(event.type==='retire'){retireStates.push(client.state.status);if(client.state.status==='ready')client.cancel();}}});
  await client.compute(request());assert.equal(client.state.status,'ready');assert.equal(retireStates.length,1);assert.notEqual(retireStates[0],'ready');await client.whenRetired();client.dispose();
});
