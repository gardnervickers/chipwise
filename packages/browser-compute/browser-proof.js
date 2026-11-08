// Browser-only integration proof. Run from the served application:
// await (await import('./compute/browser-proof.js')).runComputeProof()
import { createComputeClient, GLOBAL_WORKER_BUDGET } from './client.js';
import { WorkerPool } from './pool.js';
import { makeIdentity } from './protocol.js';

const now = () => performance.now();
const hex = (bytes) => [...new Uint8Array(bytes)].map((b) => b.toString(16).padStart(2, '0')).join('');
const digest = async (value) => hex(await crypto.subtle.digest('SHA-256', value));

function canonical(value) {
  if (Array.isArray(value)) return value.map(canonical);
  if (value && typeof value === 'object') return Object.fromEntries(Object.keys(value).sort()
    .filter((key) => !['stamp', 'taskFingerprint'].includes(key)).map((key) => [key, canonical(value[key])]));
  return value;
}

function artifact(result) {
  return canonical({ plan: result.plan, programs: result.programs, operationOutcomes: result.operationOutcomes,
    coverage: result.coverage, post_error: result.post_error, status: result.status, export: result.export });
}

function independentCandidates(plan, count) {
  if (!plan.setups?.length) throw new Error('Proof input has no setup');
  const result = structuredClone(plan);
  // These are explicit independent candidate snapshots of the same incoming
  // stock. This does not claim that a re-fixtured part transfers stock between
  // setups, or parallelize dependent operations within either manifest.
  result.setups = Array.from({ length: count }, (_, index) => {
    const setup = structuredClone(plan.setups[0]);
    setup.id = `proof${index}`;
    setup.operations.forEach((operation, i) => { operation.id = `proof${index}-operation${i}`; });
    return setup;
  });
  return result;
}

function overlap(executions) {
  let largest = 0;
  const pairs = [];
  for (let i = 0; i < executions.length; i++) for (let j = i + 1; j < executions.length; j++) {
    const a = executions[i], b = executions[j];
    if (a.workerInstanceId === b.workerInstanceId || a.phase !== 'wasm' || b.phase !== 'wasm') continue;
    const ms = Math.min(a.finishedAt, b.finishedAt) - Math.max(a.startedAt, b.startedAt);
    if (ms > 0) { largest = Math.max(largest, ms); pairs.push({ tasks: [a.engineTaskId, b.engineTaskId], overlapMs: ms }); }
  }
  return { largestMs: largest, pairs };
}

export async function runComputeProof({ stepURL = new URL('../plate.step', import.meta.url),
  libraryURL = new URL('../tools.json', import.meta.url), candidateCount = 2,
  workerBudget = Math.min(2, GLOBAL_WORKER_BUDGET), testCancellation = true } = {}) {
  const [build, stepResponse, libraryResponse] = await Promise.all([
    fetch(new URL('../build-info.json', import.meta.url)).then((r) => r.json()),
    fetch(stepURL), fetch(libraryURL),
  ]);
  if (!build.compute_artifacts) throw new Error('Build the real WASM artifacts before running the compute proof');
  if (!stepResponse.ok || !libraryResponse.ok) throw new Error('Proof input or tool library unavailable');
  const bytes = await stepResponse.arrayBuffer();
  const sourceHash = await digest(bytes);
  const library = await libraryResponse.json();
  const bootstrap = createComputeClient({ workerBudget: 1 });
  let detected;
  try {
    detected = (await bootstrap.compute({ name: 'proof.step', bytes, library,
      projectRevision: 1, projectFingerprint: sourceHash, sourceHash })).result;
  } finally { bootstrap.dispose(); }
  const plan = independentCandidates(detected.plan, Math.max(2, candidateCount));
  const request = { name: 'proof.step', analysis: detected.analysis, mesh: detected.mesh, library, plan,
    projectRevision: 2, projectFingerprint: await digest(new TextEncoder().encode(JSON.stringify(plan))), sourceHash };
  const run = async (count) => {
    const client = createComputeClient({ workerBudget: count });
    const began = now();
    try {
      const response = await client.compute(request);
      return { response, elapsedMs: now() - began };
    } finally { client.dispose(); }
  };
  const sequential = await run(1);
  const parallel = await run(workerBudget);
  if (sequential.response.result.programs.length !== plan.setups.length
      || sequential.response.result.programs.some((program) => !(program.motions > 0))) {
    throw new Error('Proof input did not generate real motion programs for every candidate');
  }
  const sequentialArtifact = JSON.stringify(artifact(sequential.response.result));
  const parallelArtifact = JSON.stringify(artifact(parallel.response.result));
  if (sequentialArtifact !== parallelArtifact) throw new Error('Generated artifacts differ across worker budgets');
  if (await digest(bytes) !== sourceHash) throw new Error('Compute detached or mutated authoritative source bytes');
  const concurrent = overlap(parallel.response.metrics.executions);
  if (workerBudget > 1 && concurrent.largestMs <= 0) {
    throw new Error('Independent real WASM calls did not overlap; no multicore proof established');
  }
  let cancellation = { tested: false };
  if (testCancellation) {
    let scheduled = false;
    let terminated = 0;
    let cancelStartedAt;
    let startedExecution;
    let timer;
    const client = createComputeClient({ workerBudget: 1,
      workerFactory: () => {
        const worker = new Worker(new URL('./worker.js', import.meta.url), { type: 'module' });
        const terminate = worker.terminate.bind(worker);
        worker.terminate = () => { terminated++; terminate(); };
        return worker;
      },
      onState: (state) => {
        if (state.execution?.phase === 'wasm-start' && !scheduled) {
          scheduled = true;
          startedExecution = state.execution;
          timer = setTimeout(() => { cancelStartedAt = now(); client.cancel(); }, 15);
        }
      },
    });
    try {
      try {
        await client.compute(request);
        throw new Error('Proof workload finished before cancellation; choose a longer workload');
      } catch (error) {
        if (error.name !== 'AbortError') throw error;
      }
      const settleMs = now() - cancelStartedAt;
      if (!terminated) throw new Error('Cancellation did not terminate a worker');
      const cancelledWorkers = terminated;
      const replacement = await client.compute(request);
      if (JSON.stringify(artifact(replacement.result)) !== sequentialArtifact) throw new Error('Replacement worker changed generated artifacts');
      cancellation = { tested: true, terminatedWorkers: cancelledWorkers, settleMs, replacementAccepted: true,
        startedExecution, cancelAfterWasmStartMs: performance.timeOrigin + cancelStartedAt - startedExecution.startedAt };
    } finally { clearTimeout(timer); client.dispose(); }
  }
  return { engine: 'real-step2cam-camlib-wasm', architecture: 'bounded-dedicated-single-thread-wasm-workers',
    crossOriginIsolated, hardwareConcurrency: navigator.hardwareConcurrency, globalWorkerBudget: GLOBAL_WORKER_BUDGET,
    requestedWorkerBudget: workerBudget, candidateCount: plan.setups.length,
    artifactsIdentical: true, artifactSha256: await digest(new TextEncoder().encode(sequentialArtifact)), sourceBytesPreserved: true,
    generationStatus: sequential.response.result.status, exportEligible: sequential.response.result.export?.eligible,
    generatedMotions: sequential.response.result.programs.map((program) => ({ setup: program.setup, motions: program.motions })),
    sequential: { elapsedMs: sequential.elapsedMs, metrics: sequential.response.metrics },
    parallel: { elapsedMs: parallel.elapsedMs, metrics: parallel.response.metrics, overlap: concurrent },
    cancellation, limitations: [
      'Timing is an integration proof, not a statistically sampled performance benchmark.',
      'Each task is an independent incoming-stock snapshot; dependent operations remain sequential within a task.',
      'This is real concurrent WASM in dedicated workers, not wasm-bindgen-rayon or shared-memory intra-operation parallelism.',
      'Browser checks do not establish physical machining safety or Python whole-program checker parity.',
    ] };
}

/** Verify the same canonical vise fixture that the browser UI renders. */
export async function runFixtureProof({ sampleURL = new URL('../samples/vise-plate.json', import.meta.url),
  libraryURL = new URL('../tools.json', import.meta.url) } = {}) {
  const sampleResponse = await fetch(sampleURL);
  if (!sampleResponse.ok) throw new Error('Canonical vise sample unavailable; rebuild the site');
  const sample = await sampleResponse.json();
  const [stepResponse, libraryResponse] = await Promise.all([
    fetch(new URL(sample.source.url, sampleURL)), fetch(libraryURL),
  ]);
  if (!stepResponse.ok || !libraryResponse.ok) throw new Error('Fixture proof source or library unavailable');
  const bytes = await stepResponse.arrayBuffer();
  const sourceHash = await digest(bytes);
  if (sourceHash !== sample.source.sha256) throw new Error('Canonical fixture sample STEP checksum mismatch');
  const library = await libraryResponse.json();
  library.fixture_clearance_mm = sample.fixture_clearance_mm;
  const client = createComputeClient({ workerBudget: 1 });
  let detected;
  let generated;
  let plan;
  let toolCorrection;
  try {
    detected = (await client.compute({ bytes, name: sample.source.name, library,
      projectRevision: 1, projectFingerprint: sourceHash, sourceHash })).result;
    plan = structuredClone(detected.plan);
    plan.setups = [{ ...plan.setups[0], ...structuredClone(sample.setup) }];
    // Exercise an explicit tool correction before generation. The canonical
    // diagnostic names em6, so that real assembly must belong to the signed
    // generated task rather than being inserted into a task afterwards.
    const correctedOperation = plan.setups[0].operations.find((operation) => operation.kind === 'facing');
    if (!correctedOperation) throw new Error('The canonical proof requires a facing operation for its tool correction');
    correctedOperation.toolId = sample.verificationCases[0].toolId;
    toolCorrection = { operationId: correctedOperation.id, toolId: correctedOperation.toolId };
    const fingerprint = await digest(new TextEncoder().encode(JSON.stringify(plan)));
    generated = await client.compute({ analysis: detected.analysis, mesh: detected.mesh, library, plan,
      projectRevision: 2, projectFingerprint: fingerprint, sourceHash });
  } finally { client.dispose(); }
  const fixtureIds = sample.setup.fixtures.map((fixture) => fixture.id).sort();
  if (JSON.stringify(canonical(generated.result.plan.setups[0].fixtures)) !== JSON.stringify(canonical(sample.setup.fixtures))) {
    throw new Error('Rendered sample fixture geometry changed across generation');
  }
  if (!generated.result.programs.length || generated.result.status !== 'complete'
      || generated.result.programs.some((program) => !(program.motions > 0)
        || program.verification?.fixtureBodies !== fixtureIds.length || program.verification?.uncertainMotions !== 0)) {
    const error = new Error(`Canonical fixture generation is not fully checked: ${generated.result.status}; ${generated.result.post_error ?? ''}`);
    error.details = { status: generated.result.status, postError: generated.result.post_error,
      operationOutcomes: generated.result.operationOutcomes,
      programs: generated.result.programs.map((program) => ({ setup: program.setup, motions: program.motions,
        verification: program.verification, checks: program.checks })) };
    throw error;
  }
  const identity = makeIdentity({ projectRevision: 2, projectFingerprint: generated.projectFingerprint,
    projectId: 'canonical-fixture-proof', sourceHash }, `fixture-proof-${crypto.randomUUID()}`);
  const pool = new WorkerPool({ concurrency: 1,
    workerFactory: () => new Worker(new URL('./worker.js', import.meta.url), { type: 'module' }) });
  const signal = new AbortController().signal;
  const probes = [];
  try {
    const prepared = await pool.run('prepare', { analysis: detected.analysis, mesh: detected.mesh, library,
      context: { stamp: { ...identity, planFingerprint: identity.projectFingerprint }, plan } }, identity, { signal });
    const task = prepared.job.tasks[0];
    const actualIds = task.manifest.verification?.scene?.scene?.bodies?.map((body) => body.id).sort();
    if (JSON.stringify(actualIds) !== JSON.stringify(fixtureIds)) throw new Error('The signed task omitted canonical fixture bodies');
    for (let i = 0; i < sample.verificationCases.length; i++) {
      const example = sample.verificationCases[i];
      const motion = { id: i + 1, operation: example.id, tool: example.toolId, kind: 'cut',
        curve: { kind: 'line', start: example.startTipMm, end: example.endTipMm }, feed_mm_min: 100 };
      const result = await pool.run('verify-motion', { task, motion }, identity, { signal });
      if (result.taskFingerprint !== task.taskFingerprint
          || Object.keys(task.stamp).some((key) => result.stamp?.[key] !== task.stamp[key])) {
        throw new Error('Fixture diagnostic returned a foreign task stamp');
      }
      const expected = example.expectedFixtureStatus === 'violation' ? 'refused' : example.expectedFixtureStatus;
      if (result.status !== expected) throw new Error(`${example.id}: expected ${expected}, received ${result.status}`);
      if (example.expectedFixtureId && !result.report.findings?.some((finding) => finding.object_id === example.expectedFixtureId && finding.witness)) {
        throw new Error(`${example.id}: collision did not identify its fixture and witness`);
      }
      if (result.export?.eligible !== false) throw new Error('A diagnostic motion must never authorize NC export');
      probes.push({ id: example.id, status: result.status, report: result.report,
        taskFingerprint: result.taskFingerprint, resultFingerprint: result.resultFingerprint });
    }
  } finally { pool.dispose(); }
  return { engine: 'real-step2cam-camlib-wasm', sampleId: sample.id, sourceSha256: sourceHash,
    fixtureIds, fixtureGeometry: sample.setup.fixtures, toolCorrection, generatedStatus: generated.result.status,
    exportEligible: generated.result.export.eligible,
    programs: generated.result.programs.map((program) => ({ setup: program.setup, motions: program.motions,
      verification: program.verification, checks: program.checks })), probes,
    limitations: sample.limitations };
}
