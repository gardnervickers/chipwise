// Optional real-browser evidence. This helper never supplies fixture outcomes
// or synthesizes material removal; the retained worker owns native replay.
import { createComputeClient } from './client.js';
import { simulationMemoryUsage } from './simulation-session.js';
import { resolvedValues, setOverride } from '../project/index.js';
import { createDetectedProject, resolveDetectedPlan, libraryFromProject } from '../project/detector-adapter.js';

const check = (condition, message) => { if (!condition) throw new Error(message); };
const hash = async (bytes) => [...new Uint8Array(await crypto.subtle.digest('SHA-256', bytes))].map((n) => n.toString(16).padStart(2, '0')).join('');
const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
function trackedWorkers() {
  const records = [];
  return { records, factory() {
    const worker = new Worker(new URL('./worker.js', import.meta.url), { type: 'module', name: 'chipwise-stream-proof' });
    const record = { worker, terminated: false, actions: [] };
    const post = worker.postMessage.bind(worker), stop = worker.terminate.bind(worker);
    worker.postMessage = (...args) => { record.actions.push(args[0].action); post(...args); };
    worker.terminate = () => { record.terminated = true; stop(); };
    records.push(record); return worker;
  } };
}
async function expectAbort(promise) {
  try { await promise; throw new Error('Expected an invalidated query to reject'); }
  catch (error) { check(error.name === 'AbortError', `Expected AbortError, received ${error.message}`); }
}

export async function runStreamingSimulationProof({ sampleURL = new URL('../samples/vise-plate.json', import.meta.url),
  testCancellation = true } = {}) {
  const [sample, library, buildInfo] = await Promise.all([
    fetch(sampleURL).then((r) => r.json()), fetch(new URL('../tools.json', import.meta.url)).then((r) => r.json()),
    fetch(new URL('../build-info.json', import.meta.url)).then((r) => r.json()),
  ]);
  check(buildInfo.compute_artifacts && buildInfo.features?.includes('provisional-streaming'), 'Build the actual optional streaming WASM first');
  const checkEngine = (response) => {
    check(typeof buildInfo.engine_build_id === 'string' && response.result.stamp?.engineBuildId === buildInfo.engine_build_id,
      'The instantiated planner build differs from this proof manifest');
    check(response.result.programs.every((program) => program.stamp?.engineBuildId === buildInfo.engine_build_id),
      'A generated program belongs to another compiled engine');
  };
  check(simulationMemoryUsage().reservedBytes === 0, 'Use a neutral page without other active simulation clients');
  const bytes = await fetch(new URL(sample.source.url, sampleURL)).then((r) => r.arrayBuffer());
  const sourceHash = await hash(bytes);
  check(sourceHash === sample.source.sha256, 'The actual STEP source checksum differs');
  library.fixture_clearance_mm = sample.fixture_clearance_mm;
  const bootstrap = createComputeClient({ workerBudget: 1 });
  let detected;
  try { detected = (await bootstrap.compute({ name: sample.source.name, bytes, library,
    projectRevision: 0, projectFingerprint: sourceHash, sourceHash })).result; }
  finally { bootstrap.dispose(); }
  const { store, bindings } = createDetectedProject({ source: { filename: sample.source.name,
    contentHash: `sha256:${sourceHash}`, selectedPart: String(detected.analysis.binding.part) },
  analysis: detected.analysis, plan: detected.plan, library, sample });
  store.transact('Use the sample tool correction', (draft) => {
    for (const operation of draft.operations) {
      const kind = resolvedValues(operation).kind;
      if (kind === 'facing') setOverride(operation, 'toolId', 'em6');
      if (kind === 'roughing') setOverride(operation, 'toolId', 'em12');
    }
  });
  const request = (options) => {
    const stamp = store.beginGeneration();
    return { stamp, project: store.document, plan: resolveDetectedPlan(store.document, bindings, stamp),
      analysis: detected.analysis, mesh: detected.mesh, library: libraryFromProject(store.document), options };
  };
  const events = [], fullWorkers = trackedWorkers();
  let returned = false;
  const fullClient = createComputeClient({ workerBudget: 1, workerFactory: () => fullWorkers.factory(), onPreview: (event) => {
    if (event.type === 'chunk') events.push({ type: 'chunk', arrivedAt: performance.timeOrigin + performance.now(),
      beforeResult: !returned, taskId: event.chunk.metadata.taskId, sequence: event.chunk.metadata.sequence,
      bytes: event.chunk.bytes, lastMotionId: event.chunk.metadata.lastMotionId });
    else events.push({ type: event.type, reason: event.reason });
  } });
  let streaming, cancellation = { tested: false };
  const fullRequest = request({ preview: { maxBytes: 4 * 1024 * 1024, segmentsPerChunk: 64 } });
  try {
    const saved = store.save();
    const response = await fullClient.compute(fullRequest); returned = true;
    checkEngine(response);
    check(store.acceptGeneration(response, { status: 'success', result: response.result }), 'The actual current project rejected its streamed result');
    check(store.save() === saved, 'Streaming changed saved authoring intent');
    const first = events.find((event) => event.type === 'chunk');
    const execution = response.metrics.executions.find((event) => event.engineTaskId === first?.taskId && event.phase === 'wasm');
    check(first?.beforeResult && execution && first.arrivedAt < execution.finishedAt, 'No actual worker chunk arrived while synchronous WASM was still computing');
    check(response.result.status === 'complete', 'Full fixture generation was not complete');
    check(response.metrics.preview.tasks.every((task) => task.rejected === null && task.receivedBytes <= task.reservedBytes), 'A native preview failed validation or its task budget');
    check(response.metrics.preview.tasks.reduce((n, task) => n + task.receivedBytes, 0) <= 4 * 1024 * 1024, 'The aggregate preview budget was exceeded');
    check(events.at(-1)?.type === 'retire', 'Final checked output did not retire provisional paths');
    streaming = { first, execution, firstDeliveryLeadMs: execution.finishedAt - first.arrivedAt,
      chunks: events.filter((event) => event.type === 'chunk').length,
      accounting: response.metrics.preview, motions: response.result.programs.map((p) => p.motions), savedIntentUnchanged: true };
  } finally { fullClient.dispose(); }
  if (testCancellation) {
    const workers = trackedWorkers();
    let cancelled = false, chunks = 0, retirement = false;
    const client = createComputeClient({ workerBudget: 1, workerFactory: () => workers.factory(), onPreview: (event) => {
      if (event.type === 'chunk') { chunks++; if (!cancelled) { cancelled = true; client.cancel(); } }
      if (event.type === 'retire') retirement = true;
    } });
    try {
      await expectAbort(client.compute(request({ preview: { segmentsPerChunk: 16 } })));
      check(cancelled && retirement && workers.records.every((record) => record.terminated), 'Cancel did not retire paths and terminate the active worker');
      const count = chunks; await tick();
      check(chunks === count, 'A retired generation published a late chunk');
      cancellation = { tested: true, chunksBeforeCancel: count, terminatedWorkers: workers.records.length, provisionalRetired: retirement };
    } finally { client.dispose(); }
  }
  store.transact('Select one small hole for replay lifecycle evidence', (draft) => {
    let selected = false;
    for (const operation of draft.operations) {
      const values = resolvedValues(operation);
      operation.enabled = !selected && values.kind === 'holes' && values.diameter === 4.2;
      if (operation.enabled) { selected = true; setOverride(operation, 'toolId', 'drill4.2'); }
    }
    check(selected, 'The canonical sample has no small hole');
  });
  const workers = trackedWorkers(), snapshots = [], clients = [];
  const client = createComputeClient({ workerBudget: 4, workerFactory: () => workers.factory(),
    onSimulation: (event) => { if (event.type === 'snapshot') snapshots.push(event.snapshot.cursor); } });
  clients.push(client);
  const replayOptions = { preview: false, simulation: { maxBytes: 32 * 1024 * 1024 } };
  try {
    const input = request(replayOptions), saved = store.save();
    const response = await client.compute(input);
    checkEngine(response);
    check(store.acceptGeneration(response, { status: 'success', result: response.result }), 'Retained simulation response failed its project gate');
    check(response.simulation.available && workers.records.length === 1 && !workers.records[0].terminated, 'The exact native archive worker was not retained after generation');
    check(response.metrics.workerBudget === 1, 'Capture unexpectedly spread handles across workers');
    const archive = response.simulation.tasks.find((task) => task.available), taskId = archive.taskId;
    check(archive.artifact.stamp.engineBuildId === buildInfo.engine_build_id,
      'The native retained archive belongs to another compiled engine');
    const last = archive.metadata.availableInterval.lastCompleted;
    check(last > 0 && archive.metadata.truncated === false, 'The bounded hole archive did not retain its whole actual source interval');
    const original = await client.seekSimulation(taskId, { completed: 0, fraction: 0 });
    const remaining = await client.seekSimulation(taskId, { completed: last, fraction: 0 });
    const reverse = await client.seekSimulation(taskId, { completed: 0, fraction: 0 });
    check(remaining.stock.volume.removed_upper_mm3 > 0 && original.stock.volume.removed_upper_mm3 === 0, 'No actual native stock removal was returned');
    check(JSON.stringify(original.stock.volume) === JSON.stringify(reverse.stock.volume)
      && original.stock.heights.every((n, i) => n === reverse.stock.heights[i]), 'Backward replay failed to restore actual original stock');
    check(remaining.stock.heights instanceof Float64Array && remaining.stock.lowerHeights instanceof Float64Array,
      'Native conservative stock intervals lost Float64 precision');
    const timeline = await client.simulationTimeline(taskId, 0, 256);
    const moving = timeline.frames.find((frame) => ['cut', 'plunge'].includes(frame.kind) && frame.durationSeconds > 0);
    check(moving, 'The actual timeline has no removal motion');
    const half = await client.seekSimulation(taskId, { completed: moving.completedBefore, fraction: 0.5 });
    check(half.pose.assembly?.holders?.length > 0 && half.pose.sourceMotion?.id === moving.motionId, 'The scrub pose is missing its bound complete tool assembly');
    const beforeQueries = workers.records[0].actions.filter((action) => action === 'simulation-snapshot').length;
    const old = client.seekSimulation(taskId, { completed: 0, fraction: 0 }); const oldAbort = expectAbort(old);
    const middle = client.seekSimulation(taskId, { completed: 1, fraction: 0 }); const middleAbort = expectAbort(middle);
    const latest = client.seekSimulation(taskId, { completed: last, fraction: 0 });
    await oldAbort; await middleAbort; await latest;
    const coalescedQueries = workers.records[0].actions.filter((action) => action === 'simulation-snapshot').length - beforeQueries;
    check(coalescedQueries === 2, 'Scrubbing did not retain one active and one latest pending query');
    const motion = (kind, start, end) => ({ id: '9007199254740993', operation: 'simulation-probe', tool: original.pose.assembly.id,
      kind, curve: { kind: 'line', start, end }, feed_mm_min: kind === 'rapid' ? null : 100 });
    const stockProbe = await client.probeSimulation(taskId, { completed: 0, fraction: 0 }, motion('rapid', original.pose.tipMm, [25, 25, -5]));
    const jawProbe = await client.probeSimulation(taskId, { completed: 0, fraction: 0 }, motion('cut', [22, -6, -8], [82, -6, -8]));
    check(stockProbe.stockContact.status === 'violation' && stockProbe.stockContact.findings.some((item) => item.finding?.witness), 'Rapid-stock diagnostic has no native collision witness');
    check(jawProbe.scene.findings.some((item) => item.object_id === 'vise-fixed-jaw' && item.witness), 'The exact fixture diagnostic lost its jaw witness');
    check(stockProbe.partTargetCoverage === 'not_configured' && stockProbe.exportAuthority === false && stockProbe.stockMutated === false,
      'Diagnostic checks hid unknown target coverage or claimed export authority');
    check(store.save() === saved, 'Replay or diagnostic queries changed saved authoring intent');
    const nc = response.result.programs.map((program) => program.nc);
    const second = createComputeClient({ workerBudget: 1 }); clients.push(second);
    const secondResult = await second.compute({ ...input, stamp: { ...input.stamp, requestId: `${input.stamp.requestId}-second` } });
    const quota = simulationMemoryUsage();
    const third = createComputeClient({ workerBudget: 1 }); clients.push(third);
    const thirdResult = await third.compute({ ...input, stamp: { ...input.stamp, requestId: `${input.stamp.requestId}-third` } });
    check(!thirdResult.simulation.available && /budget|reserved/.test(thirdResult.simulation.reason ?? ''), 'A third client exceeded the global archive reservation bound');
    check(JSON.stringify(thirdResult.result.programs.map((program) => program.nc)) === JSON.stringify(nc), 'Archive admission changed ordinary checked NC');
    second.dispose(); third.dispose();
    const pending = client.seekSimulation(taskId, { completed: 0, fraction: 0 }), rejected = expectAbort(pending);
    store.transact('Invalidate a retained playhead', (draft) => { draft.source.filename = 'renamed.step'; });
    client.invalidate({ projectId: store.document.id, projectRevision: store.revision, projectFingerprint: store.fingerprint });
    await rejected;
    check(workers.records[0].terminated && client.simulation === null && simulationMemoryUsage().reservedBytes === 0,
      'Edit did not terminate the archive worker and release its reservation');
    check(!store.acceptGeneration(response, { status: 'success', result: response.result }), 'An old accepted archive result survived a project edit');
    const tiny = createComputeClient({ workerBudget: 1 }); clients.push(tiny);
    const tinyResult = await tiny.compute(request({ preview: false, simulation: { maxBytes: 1024 } }));
    check(!tinyResult.simulation.available && tinyResult.simulation.tasks.every((task) => task.available === false), 'An insufficient native archive budget fabricated replay availability');
    check(JSON.stringify(tinyResult.result.programs.map((program) => program.nc)) === JSON.stringify(nc), 'Insufficient archive memory changed checked NC');
    return { passed: true, buildInfo, sourceSha256: sourceHash, streaming, cancellation,
      simulation: { retainedWorkerInstances: workers.records.length, completedMotions: last,
        artifact: archive.artifact, capturedTransform: archive.setupTransform,
        originalVolume: original.stock.volume, remainingVolume: remaining.stock.volume,
        repeatedReverseExact: true, dimensions: remaining.stock.dimensions, nativeGrid: remaining.stock.nativeGrid,
        partialCursor: half.cursor, tipMm: half.pose.tipMm, holderSections: half.pose.assembly.holders.length,
        nominalTimeSeconds: half.nominalTimeSeconds, timeBasis: half.timeBasis, coalescedNativeQueries: coalescedQueries,
        rapidStockWitness: stockProbe.stockContact.findings.find((item) => item.finding?.witness),
        fixtureWitness: jawProbe.scene.findings.find((item) => item.object_id === 'vise-fixed-jaw'),
        partTargetCoverage: stockProbe.partTargetCoverage, globalReservationAtCapacity: quota,
        secondClientAvailable: secondResult.simulation.available, thirdClientRefusedCapture: true,
        editReleasedWorkerAndMemory: true, staleScrubRejected: true, staleGenerationRejected: true,
        insufficientArchive: tinyResult.simulation, savedIntentUnchangedBeforeEdit: true,
        sourceBytesPreserved: await hash(bytes) === sourceHash },
      limitations: ['Stock is the actual native height interval field, with conservative coarse lower/upper display bounds; overhangs and cavities are not resolved.',
        'Replay is bound to planned source motions checked by the post, not an independent posted-file or controller trajectory replay.',
        'Time excludes acceleration, ATC, dwell and controller time; material-target gouging is not configured for this sample.'] };
  } finally { for (const owner of clients) owner.dispose(); }
}
