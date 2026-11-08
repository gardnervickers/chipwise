// Optional real-engine evidence; neither a benchmark nor default activation.
import { createComputeClient } from './client.js';
import { runThreadedJob } from './threaded-job.js';
import { loadVerifiedEngineGraph } from './verified-engine-graph.js';
import { workerBudgetUsage, GLOBAL_WORKER_BUDGET } from './pool.js';
import { createDetectedProject, resolveDetectedPlan, libraryFromProject } from '../project/detector-adapter.js';
import { resolvedValues, setOverride } from '../project/index.js';
const require = (ok, message) => { if (!ok) throw new Error(message); };
const hash = async bytes => [...new Uint8Array(await crypto.subtle.digest('SHA-256', bytes))].map(n => n.toString(16).padStart(2, '0')).join('');

export async function runInnerThreadProof({ innerWorkers = 2 } = {}) {
  require(crossOriginIsolated && GLOBAL_WORKER_BUDGET >= innerWorkers + 1 && innerWorkers >= 2, 'Real shared-WASM proof requires isolation and admission for caller plus at least two children');
  const [buildInfo, sample, library] = await Promise.all([fetch(new URL('../build-info.json', import.meta.url)).then(r => r.json()),
    fetch(new URL('../samples/vise-plate.json', import.meta.url)).then(r => r.json()), fetch(new URL('../tools.json', import.meta.url)).then(r => r.json())]);
  require(buildInfo.variants?.threaded?.owned_worker_factory_required, 'Build the reviewed owned-helper threaded artifact');
  const sampleURL = new URL('../samples/vise-plate.json', import.meta.url);
  const bytes = await fetch(new URL(sample.source.url, sampleURL)).then(r => r.arrayBuffer());
  const sourceHash = await hash(bytes);require(sourceHash === sample.source.sha256, 'Real STEP source changed');
  library.fixture_clearance_mm = sample.fixture_clearance_mm;
  const bootstrap = createComputeClient({ workerBudget: 1 });let detected;
  try { detected = (await bootstrap.compute({ name: sample.source.name, bytes, library, projectRevision: 0, projectFingerprint: sourceHash, sourceHash })).result; }
  finally { bootstrap.dispose(); }
  const { store, bindings } = createDetectedProject({ source: { filename: sample.source.name, contentHash: `sha256:${sourceHash}`, selectedPart: String(detected.analysis.binding.part) },
    analysis: detected.analysis, plan: detected.plan, library, sample });
  store.transact('Declare one-millimetre roughing depth for real independent-layer preflight work', draft => {
    for (const operation of draft.operations) if (resolvedValues(operation).kind === 'facing') setOverride(operation, 'toolId', 'em6');
    draft.snapshots.tools.find(tool => tool.id === 'em12').stepdown_mm = 1;
  });
  const request = () => {
    const stamp = store.beginGeneration();
    return { stamp, project: store.document, plan: resolveDetectedPlan(store.document, bindings, stamp),
      analysis: detected.analysis, mesh: detected.mesh, library: libraryFromProject(store.document) };
  };
  const graphs = [], events = [];
  const loadGraph = async options => { const graph = await loadVerifiedEngineGraph(options);graphs.push(graph);return graph; };
  const options = { buildInfo, artifactBaseURL: new URL('../', import.meta.url), innerWorkers, loadGraph,
    onBrokerEvent: event => events.push(event) };
  let peakAdmission = 0;
  const monitor = setInterval(() => { peakAdmission = Math.max(peakAdmission, workerBudgetUsage().activeWeight); }, 1);
  const plainClient = createComputeClient({ workerBudget: 1 });
  let threaded, plain;
  const input = request(), saved = store.save();
  try {
    const [sharedResult, plainResult] = await Promise.all([runThreadedJob(input, options),
      plainClient.compute({ ...input, stamp: { ...input.stamp, requestId: `${input.stamp.requestId}-plain-peer` }, options: { workerBudget: 1 } })]);
    threaded = sharedResult;plain = plainResult;
  } finally { clearInterval(monitor);plainClient.dispose(); }
  require(threaded.threading.mode === 'shared-wasm', `Threaded initialization fell back: ${threaded.threading.reason}`);
  require(threaded.result.stamp.engineBuildId === buildInfo.variants.threaded.engine_build_id
    && plain.result.stamp.engineBuildId === buildInfo.variants.single.engine_build_id, 'Instantiated peer engines differ from the immutable manifest');
  const counters = threaded.threading.taskMetrics.map(task => task.metrics);
  require(counters.some(metric => metric.requested_jobs >= 4 && metric.peak_active_jobs >= 2 && metric.rayon_worker_indices.length >= 2),
    'No actual overlapping native roughing preflight jobs on multiple Rayon worker indices were observed');
  require(counters.every(metric => metric.active_jobs === 0 && metric.started_jobs === metric.finished_jobs && metric.peak_active_jobs <= innerWorkers), 'Native preflight work exceeded or failed its reserved pool');
  const nc = threaded.result.programs.map(program => program.nc);
  require(JSON.stringify(nc) === JSON.stringify(plain.result.programs.map(program => program.nc)), 'Threaded and same-source plain peers emitted different exact NC');
  require(threaded.result.status === 'complete' && plain.result.status === 'complete'
    && threaded.result.programs.every(program => program.verification.fixtureBodies === 3 && program.uncertain === 0), 'Peer workload did not produce complete checked fixture programs');
  require(store.acceptGeneration(threaded, { status: 'success', result: threaded.result }) && store.save() === saved, 'Actual threaded response failed the project gate or changed authoring intent');
  require(peakAdmission <= GLOBAL_WORKER_BUDGET && workerBudgetUsage().activeWeight === 0 && graphs.every(graph => graph.discarded), 'Main retirement leaked admission or a loaded graph');
  const normal = { mode: threaded.threading.mode, counters, retirement: threaded.threading.retirement,
    ready: threaded.threading.ready, graphIdentity: threaded.threading.identity, peakAdmission,
    programs: await Promise.all(threaded.result.programs.map(async program => ({ motions: program.motions, sha256: await hash(new TextEncoder().encode(program.nc)), bytes: new TextEncoder().encode(program.nc).length }))) };
  const faultEvents = [], fallbackWorkers = [];
  let injected = false;
  const fault = await runThreadedJob(request(), { ...options, onBrokerEvent: event => faultEvents.push(event),
    workerFactory: (url, workerOptions, meta) => {
      if (meta.role === 'child' && !injected) { injected = true;throw new Error('Proof-injected child allocation failure'); }
      return new Worker(url, workerOptions);
    }, makeBaseline: () => createComputeClient({ workerBudget: 1, workerFactory: () => {
      const worker = new Worker(new URL('./worker.js', import.meta.url), { type: 'module' });fallbackWorkers.push(worker);return worker;
    } }) });
  require(injected && fault.threading.mode === 'single-worker-fallback' && fallbackWorkers.length >= 1,
    'Child allocation failure did not retire the group and create a fresh ordinary baseline worker');
  require(JSON.stringify(fault.result.programs.map(program => program.nc)) === JSON.stringify(nc), 'Fresh fallback changed the captured authoring workload NC');
  require(fault.threading.retirement.contextRetired && fault.threading.retirement.pendingCreations === 0
    && fault.threading.retirement.actualExitConfirmed === false && workerBudgetUsage().activeWeight === 0, 'Fallback retired context receipt or admission is incomplete');
  const abort = new AbortController(), cancelEvents = [];
  let scheduled = false;
  const cancelled = runThreadedJob(request(), { ...options, signal: abort.signal, onBrokerEvent: event => cancelEvents.push(event),
    onProgress: event => { if (event.event === 'wasm-start' && !scheduled) { scheduled = true;setTimeout(() => abort.abort(), 15); } } });
  let rejected = false;
  try { await cancelled; } catch (error) { if (error.name !== 'AbortError') throw error;rejected = true; }
  require(scheduled && rejected && cancelEvents.some(event => event.type === 'group-retired')
    && workerBudgetUsage().activeWeight === 0 && graphs.every(graph => graph.discarded), 'Hard cancellation did not retire all MAIN-owned contexts and release admission');
  const replacement = createComputeClient({ workerBudget: 1 });let next;
  try { next = await replacement.compute(request()); } finally { replacement.dispose(); }
  require(JSON.stringify(next.result.programs.map(program => program.nc)) === JSON.stringify(nc), 'Fresh post-cancel baseline changed exact NC');
  require(await hash(bytes) === sourceHash, 'Threaded pipeline detached or changed authoritative STEP bytes');
  return { passed: true, buildInfo, sourceHash, workload: { facingTool: 'em6', roughingTool: 'em12', roughingStepdownMm: 1,
    reason: 'At least four real roughing depth layers select the optional immutable preflight hotspot; both peers use exactly this saved input.' },
  normal, workerLifecycleEvents: events, allocationFailure: { fallback: fault.threading, events: faultEvents, freshBaselineWorkers: fallbackWorkers.length },
  cancellation: { rejected: true, events: cancelEvents, replacementNCExact: true },
  finalAdmission: workerBudgetUsage(), allGraphsDiscarded: graphs.every(graph => graph.discarded), savedIntentUnchanged: true,
  limitations: ['Only ordered roughing preflight is internally threaded; stock commits and dependent operations stay ordered.',
    'Context retirement uses the browser termination contract and reports actualExitConfirmed:false; physical OS-thread exit, RSS and instantaneous instruction cessation are not measured.',
    'Functional overlap and exact-result evidence is not a benchmark speedup claim.'] };
}
