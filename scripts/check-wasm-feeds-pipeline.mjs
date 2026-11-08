#!/usr/bin/env node
// Actual saved-project -> Rust WASM recommendation -> incremental CAM -> NC.
// No browser, Python, live catalog, or JavaScript feeds implementation is used.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFile, readdir, mkdir, mkdtemp, writeFile, rm } from "node:fs/promises";
import { fileURLToPath, pathToFileURL } from "node:url";
import { spawnSync } from "node:child_process";
import { tmpdir } from "node:os";
import path from "node:path";

const checkout = fileURLToPath(new URL("../", import.meta.url));
const scriptPath = fileURLToPath(import.meta.url);
const scriptBytes = await readFile(scriptPath);
const args = new Map();
for (let index = 2; index < process.argv.length; index += 2) {
  const name = process.argv[index], value = process.argv[index + 1];
  if (!["--source-root", "--artifact-root", "--validation-root"].includes(name) || !value) throw new Error("Usage: check-wasm-feeds-pipeline.mjs [--source-root IMMUTABLE_KERNEL] [--artifact-root BUILT_SITE] [--validation-root FIXTURES_AND_PROJECT_MODULES]");
  args.set(name, value);
}
const artifactRoot = path.resolve(args.get("--artifact-root") ?? path.join(checkout, "site"));
const validationRoot = path.resolve(args.get("--validation-root") ?? checkout);
const sha = (bytes) => createHash("sha256").update(bytes).digest("hex");
const artifact = (name) => readFile(path.join(artifactRoot, name));
const buildBytes = await artifact("build-info.json");
const build = JSON.parse(buildBytes);
assert(build.compute_artifacts && /^[a-f0-9]{64}$/.test(build.kernel_source_sha256), "Build a retained profile-capable kernel first");
const sourceRoot = path.resolve(args.get("--source-root") ?? path.join(checkout, build.source_snapshot ?? ""));
const source = (name) => readFile(path.join(sourceRoot, name));
async function below(root, directory) {
  return (await Promise.all((await readdir(path.join(root, directory), { withFileTypes: true })).map((entry) => {
    const name = `${directory}/${entry.name}`;
    return entry.isDirectory() ? below(root, name) : entry.isFile() ? [name] : [];
  }))).flat();
}
async function kernelHash() {
  const patches = await readdir(path.join(sourceRoot, "patches")).catch((error) => error.code === "ENOENT" ? [] : Promise.reject(error));
  const files = ["Cargo.toml", "Cargo.lock", "rust/Cargo.toml", "rust/camlib-wasm32.patch", "upstream-sources.json", "crates/chipwise-feeds/Cargo.toml", ...await below(sourceRoot, "rust/src"), ...await below(sourceRoot, "crates/chipwise-feeds/src"), ...patches.filter((name) => /^camlib-.*\.patch$/.test(name)).map((name) => `patches/${name}`)];
  const digest = createHash("sha256");
  for (const name of files.sort()) { digest.update(name); digest.update("\0"); digest.update(await source(name)); digest.update("\0"); }
  return digest.digest("hex");
}
const kernelBefore = await kernelHash();
assert.equal(kernelBefore, build.kernel_source_sha256, "Selected source is not the kernel that produced this artifact");
const variant = build.variants?.single ?? build;
assert.equal(variant.variant ?? "single", "single", "This bounded pipeline proof uses the single-thread artifact");
assert(!variant.features?.includes("wasm-threads"), "Thread-pool execution has its own acceptance proof");
const directory = variant.directory ?? "step2cam";
const wasmName = `${directory}/step2cam_bg.wasm`, bindingsName = `${directory}/step2cam.js`;
const [wasm, bindings] = await Promise.all([artifact(wasmName), artifact(bindingsName)]);
assert.equal(sha(wasm), variant.wasm_sha256, "WASM bytes differ from immutable build metadata");
assert.equal(sha(bindings), variant.bindings_sha256, "Bindings differ from immutable build metadata");
const vendorBytes = await source("vendor/camlib/.chipwise-source.json");
const vendor = JSON.parse(vendorBytes);
for (const [name, expected] of Object.entries(vendor.files)) assert.equal(sha(await source(`vendor/camlib/${name}`)), expected, `Retained vendor file changed: ${name}`);

// Freeze exactly the modules/inputs this proof executes. The kernel snapshot is
// independently immutable; validation files may live in the declared checkout.
const inputNames = [
  "packages/project/package.json", "packages/project/index.js", "packages/project/detector-adapter.js", "packages/project/sample-vise.js", "packages/project/feeds-sample.js",
  "tests/fixtures/plate.analysis.json", "tests/fixtures/plate.mesh.json", "tests/fixtures/rust-golden/plate.plan.json",
  "tests/fixtures/browser-cam/vise-plate.json", "tests/fixtures/browser-cam/feeds-vise-plate.json", "tests/fixtures/browser-cam/feeds-vise-profiles.json",
  "rust/examples/feeds_pipeline_json.rs",
];
const frozen = new Map(await Promise.all(inputNames.map(async (name) => [name, await readFile(path.join(validationRoot, name))])));
const inputHashes = Object.fromEntries([...frozen].map(([name, bytes]) => [name, sha(bytes)]));
const runner = "rust/examples/feeds_pipeline_json.rs";
assert.equal(sha(await source(runner)), inputHashes[runner], "The native pipeline runner is not retained with the selected kernel; recapture its validation assets");
const scratch = await mkdtemp(path.join(tmpdir(), "chipwise-feeds-pipeline-"));
try {
  for (const [name, bytes] of frozen) { const destination = path.join(scratch, name); await mkdir(path.dirname(destination), { recursive: true }); await writeFile(destination, bytes); }
  await mkdir(path.join(scratch, "engine"));
  await writeFile(path.join(scratch, "engine/package.json"), '{"type":"module"}\n');
  await writeFile(path.join(scratch, "engine/step2cam.js"), bindings);
  const engine = await import(pathToFileURL(path.join(scratch, "engine/step2cam.js")));
  await engine.default({ module_or_path: wasm });
  for (const name of ["create_job", "run_task", "finish_job", "engine_identity"]) assert.equal(typeof engine[name], "function", `Missing ${name} export`);
  const identity = JSON.parse(engine.engine_identity());
  assert.equal(identity.buildId, variant.engine_build_id);
  assert.equal(identity.variant, "single");
  assert.equal(identity.apiVersion, 1);
  const { createFeedsSampleProject, resolveFeedsSamplePlan } = await import(pathToFileURL(path.join(scratch, "packages/project/feeds-sample.js")));
  const { createDetectedProject, resolveDetectedPlan, libraryFromProject } = await import(pathToFileURL(path.join(scratch, "packages/project/detector-adapter.js")));
  const { ProjectStore, effectiveValue, setOverride, resetOverride } = await import(pathToFileURL(path.join(scratch, "packages/project/index.js")));
  const json = (name) => JSON.parse(frozen.get(name));
  const analysis = json("tests/fixtures/plate.analysis.json"), mesh = json("tests/fixtures/plate.mesh.json");
  const plan = json("tests/fixtures/rust-golden/plate.plan.json"), sample = json("tests/fixtures/browser-cam/feeds-vise-plate.json"), profiles = json("tests/fixtures/browser-cam/feeds-vise-profiles.json"), baseSample = json("tests/fixtures/browser-cam/vise-plate.json");
  const sourceBinding = { filename: "plate.step", contentHash: `sha256:${analysis.binding.source_sha256}`, selectedPart: String(analysis.binding.part) };
  const { store, bindings: geometry } = createFeedsSampleProject({ id: "feeds-pipeline-project", source: sourceBinding, analysis, plan, sample, profiles, baseSample });
  const rough = store.document.operations.find((operation) => effectiveValue(operation, "kind")?.value === "roughing");
  assert.equal(rough.enabled, false);
  const disabledReason = effectiveValue(rough, "disabledReason")?.value;
  assert.match(disabledReason, /instantaneous entry\/corner engagement/);
  const saved = store.save();
  const clone = () => ProjectStore.open(saved);
  const faceId = store.document.operations.find((operation) => effectiveValue(operation, "kind")?.value === "facing").id;
  const hole8Id = store.document.operations.find((operation) => effectiveValue(operation, "diameter")?.value === 8).id;
  const requests = [], outputs = [], labels = [];
  function run(label, current, resolver = resolveFeedsSamplePlan, transform = (input) => input) {
    const stamp = current.beginGeneration(`feeds-proof-${label}`);
    const input = transform({ analysis, mesh, library: libraryFromProject(current.document), context: { plan: resolver(current.document, geometry, stamp), stamp } });
    const before = JSON.stringify(input);
    const job = JSON.parse(engine.create_job(JSON.stringify(input.analysis), JSON.stringify(input.mesh), JSON.stringify(input.library), JSON.stringify(input.context)));
    const results = job.tasks.map((task) => JSON.parse(engine.run_task(JSON.stringify(task))));
    const result = JSON.parse(engine.finish_job(JSON.stringify(job), JSON.stringify(results)));
    assert.equal(JSON.stringify(input), before, "Generation changed its authored request");
    requests.push(input); outputs.push({ job, results, result }); labels.push(label);
    return outputs.at(-1);
  }
  const numbers = (nc, letter) => nc.split(/\s+/).filter((word) => word.startsWith(letter)).map((word) => Number(word.slice(1))).filter(Number.isFinite);
  const posted = (nc, letter, value) => assert(numbers(nc, letter).some((number) => Math.abs(number - value) <= 0.000500001), `Posted ${letter} lacks ${value}`);
  const rowFor = (output, id) => output.result.cuttingData.find((row) => row.operationId === id);
  function complete(output, count = 4) {
    assert.equal(output.result.status, "complete", JSON.stringify(output.result.operationOutcomes));
    assert.equal(output.result.export.eligible, true);
    assert.equal(output.result.operationOutcomes.length, count);
    assert(output.result.operationOutcomes.every((operation) => operation.status === "generated"));
    assert.equal(output.result.programs.length, 1);
    const program = output.result.programs[0];
    assert.equal(program.uncertain, 0); assert.equal(program.verification.fixtureBodies, 3);
    assert.equal(program.verification.clearMotions, program.motions);
    assert.equal(program.checks.motion_readback, "passed");
    assert.equal(program.checks.restricted_linuxcnc_modal_readback, "passed");
    assert.equal(program.checks.general_whole_program_intent, "unavailable_python_decoder");
    assert.equal(program.checks.controller_execution, "not_checked");
    for (const row of output.result.cuttingData) { posted(program.nc, "S", row.spindle_rpm); posted(program.nc, "F", row.feed_mm_min); }
    return program;
  }
  const baseline = run("baseline", store), baselineProgram = complete(baseline);
  assert.equal(baseline.result.cuttingData.length, 4);
  assert(numbers(baselineProgram.nc, "F").every((feed) => feed > 1), "Static compatibility feed leaked into active profile NC");
  const motionLines = baselineProgram.nc.split("\n").filter((line) => /^G[0-3] /.test(line));
  assert.equal(motionLines.length, baselineProgram.motions);
  for (const row of baseline.result.cuttingData) {
    const diagnostic = row.diagnostics;
    assert.equal(diagnostic.source, "chipwise-feeds"); assert.equal(diagnostic.profileBinding.id, profiles.id); assert.equal(diagnostic.profileBinding.toolId, row.toolId);
    assert.equal(diagnostic.result.valid, true); assert.equal(diagnostic.wholeOperationDynamicLoadValidated, false);
    assert.equal(diagnostic.request.machine.name, profiles.machine.name);
    assert.match(diagnostic.request.provenance.machine.basis, /illustrative/);
    assert.equal(diagnostic.request.tool.tool_id, row.toolId);
    const operation = baseline.job.tasks[0].manifest.operations.find((operation) => operation.id === row.operationId);
    if (operation.kind === "drilling") {
      const range = baselineProgram.operations.find((range) => range.id === operation.id);
      const minimumZ = Math.min(...motionLines.slice(range.start, range.end).flatMap((line) => numbers(line, "Z")));
      assert(Math.abs(diagnostic.result.doc_mm + minimumZ) <= 0.000500001, "Modeled drill depth differs from posted final tip depth");
      assert.equal(diagnostic.result.woc_mm, diagnostic.request.tool.diameter_mm);
      assert.equal(operation.retract_feed_mm_min, row.feed_mm_min);
    } else {
      assert.equal(operation.kind, "facing"); assert.equal(diagnostic.result.doc_mm, 1); assert.equal(diagnostic.result.woc_mm, 6);
      assert.equal(diagnostic.engagementBasis, "maximum_axial_layer_and_full_width_lateral_proxy");
    }
  }
  const reopened = run("save-reopen", clone());
  assert.equal(complete(reopened).nc, baselineProgram.nc);
  const cappedStore = clone();
  cappedStore.transact("Explicit illustrative spindle cap", (draft) => {
    draft.snapshots.profiles.find((profile) => profile.id === "cam-library").values.machine.max_spindle_rpm = 2500;
    draft.snapshots.profiles.find((profile) => profile.id === "illustrative-feeds-inputs").values.profiles.machine.max_rpm = 2500;
  });
  const capped = run("machine-cap-2500", cappedStore), cappedProgram = complete(capped);
  assert(Math.abs(rowFor(capped, faceId).spindle_rpm - 2500) < 1e-8); posted(cappedProgram.nc, "S", 2500);
  assert.notEqual(capped.job.tasks[0].taskFingerprint, baseline.job.tasks[0].taskFingerprint);
  const overrideStore = clone(), automatic = rowFor(baseline, faceId);
  overrideStore.transact("Intentional feed and spindle overrides", (draft) => {
    const operation = draft.operations.find((operation) => operation.id === faceId);
    setOverride(operation, "feed_mm_min", automatic.feed_mm_min * 0.9); setOverride(operation, "spindle_rpm", automatic.spindle_rpm * 0.95);
  });
  const overridden = run("user-overrides", overrideStore), overriddenProgram = complete(overridden), overriddenRow = rowFor(overridden, faceId);
  assert.equal(overriddenRow.diagnostics.origins.feedMmMin, "user"); assert.equal(overriddenRow.diagnostics.origins.spindleRpm, "user");
  assert.equal(overriddenRow.feed_mm_min, automatic.feed_mm_min * 0.9); assert.equal(overriddenRow.spindle_rpm, automatic.spindle_rpm * 0.95);
  assert.equal(overriddenRow.automaticRecommendation.feed_mm_min, automatic.automaticRecommendation.feed_mm_min);
  posted(overriddenProgram.nc, "F", overriddenRow.feed_mm_min); posted(overriddenProgram.nc, "S", overriddenRow.spindle_rpm);
  overrideStore.transact("Reset cutting overrides to automatic", (draft) => {
    const operation = draft.operations.find((operation) => operation.id === faceId); resetOverride(operation, "feed_mm_min"); resetOverride(operation, "spindle_rpm");
  });
  const reset = run("reset-to-automatic", overrideStore); assert.equal(complete(reset).nc, baselineProgram.nc);
  const toolStore = clone(); toolStore.transact("Select current smaller tool", (draft) => setOverride(draft.operations.find((operation) => operation.id === faceId), "toolId", "em3"));
  const smaller = run("tool-change-em3", toolStore), smallerProgram = complete(smaller), smallerRow = rowFor(smaller, faceId);
  assert.equal(smallerRow.toolId, "em3"); assert.equal(smallerRow.diagnostics.request.tool.diameter_mm, 3); assert.equal(smallerRow.diagnostics.result.woc_mm, 3);
  assert.notEqual(smallerProgram.nc, baselineProgram.nc); assert(smallerProgram.nc.includes("T2\n"));
  const missing = run("missing-input-refusal", clone(), resolveFeedsSamplePlan, (input) => { const changed = structuredClone(input); delete changed.context.plan.setups[0].operations[0].feeds; return changed; });
  assert.equal(missing.result.export.eligible, false); assert.equal(missing.result.programs.length, 0);
  assert.match(missing.result.operationOutcomes.find((operation) => operation.id === faceId).reason, /missing inputs cannot fall back/);
  assert.deepEqual(missing.job.plan, requests.at(-1).context.plan);
  const boreStore = clone(); boreStore.transact("Request automatic bore outside the entry-load model", (draft) => setOverride(draft.operations.find((operation) => operation.id === hole8Id), "toolId", "em6"));
  const bore = run("automatic-bore-model-scope-refusal", boreStore);
  assert.equal(bore.result.export.eligible, false);
  const refusedBore = bore.result.operationOutcomes.find((operation) => operation.id === hole8Id);
  assert.equal(refusedBore.status, "refused"); assert.match(refusedBore.reason, /steady peripheral model does not establish virgin helical-entry loads/);
  assert(!bore.result.programs.some((program) => program.operations.some((operation) => operation.id === hole8Id)));
  const manualLibrary = structuredClone(profiles.library); manualLibrary.cutting_data_mode = "static_library";
  Object.assign(manualLibrary.tools.find((tool) => tool.id === "em6"), { feed_mm_min: 240, plunge_mm_min: 60, spindle_rpm: 3000 });
  const manual = createDetectedProject({ id: "manual-centerline-project", source: sourceBinding, analysis, plan, library: manualLibrary, sample: baseSample });
  manual.store.transact("Explicit manual centerline bore only", (draft) => {
    for (const operation of draft.operations) { operation.enabled = effectiveValue(operation, "diameter")?.value === 8; if (operation.enabled) setOverride(operation, "toolId", "em6"); }
  });
  const manualStamp = manual.store.beginGeneration("feeds-proof-manual-centerline");
  const manualInput = { analysis, mesh, library: libraryFromProject(manual.store.document), context: { plan: resolveDetectedPlan(manual.store.document, manual.bindings, manualStamp), stamp: manualStamp } };
  const manualOutput = run("legacy-manual-centerline", manual.store, () => manualInput.context.plan);
  const manualProgram = complete(manualOutput, 1);
  assert.deepEqual(manualProgram.motionFeedAdjustments, []);
  const circles = manualProgram.nc.split("\n").filter((line) => /^G[23] /.test(line)); assert(circles.length > 0); assert(circles.every((line) => numbers(line, "F")[0] === 240));
  const badProfile = clone(); badProfile.transact("Missing profile", (draft) => setOverride(draft.operations.find((operation) => operation.id === faceId), "toolId", "unconfigured-tool"));
  assert.throws(() => resolveFeedsSamplePlan(badProfile.document, geometry, badProfile.beginGeneration()), /no frozen feeds profile/);
  assert.equal(store.save(), saved, "Refusals changed the saved authoritative project");
  const modifiedTask = structuredClone(baseline.job.tasks[0]); modifiedTask.manifest.operations[0].feed_mm_min += 1;
  assert.throws(() => engine.run_task(JSON.stringify(modifiedTask)), /fingerprint/);
  const modifiedResults = structuredClone(baseline.results); modifiedResults[0].program.nc += "\n";
  assert.throws(() => engine.finish_job(JSON.stringify(baseline.job), JSON.stringify(modifiedResults)), /fingerprint/);

  // Compile and execute the same adapter/post implementation natively from the
  // exact retained source, with the same compiled engine identity. Comparing NC
  // and numerical diagnostics catches target-boundary errors, not just DTO shape.
  const nativeTarget = path.join(tmpdir(), `chipwise-feeds-pipeline-native-${kernelBefore.slice(0, 16)}`);
  const nativeArgs = ["run", "--quiet", "--locked", "--manifest-path", path.join(sourceRoot, "Cargo.toml"), "-p", "step2cam", "--example", "feeds_pipeline_json"];
  if (variant.features?.length) nativeArgs.push("--features", variant.features.join(","));
  const nativeRun = spawnSync("cargo", nativeArgs, { cwd: sourceRoot, encoding: "utf8", maxBuffer: 64 * 1024 * 1024, env: { ...process.env, CARGO_TARGET_DIR: nativeTarget, CHIPWISE_ENGINE_BUILD_ID: identity.buildId, CHIPWISE_ENGINE_VARIANT: identity.variant }, input: requests.map((input) => JSON.stringify(input)).join("\n") + "\n" });
  assert.equal(nativeRun.status, 0, `Retained native adapter oracle failed: ${nativeRun.error?.message ?? nativeRun.stderr}`);
  const native = nativeRun.stdout.trim().split("\n").filter(Boolean).map((line) => JSON.parse(line)); assert.equal(native.length, outputs.length);
  function near(actual, expected, location) {
    assert.equal(typeof actual, typeof expected, `${location} type`);
    if (typeof expected === "number") { assert(Number.isFinite(actual) && Math.abs(actual - expected) <= Math.max(1e-10, Math.abs(expected) * 1e-9), `${location}: ${actual} != ${expected}`); return; }
    if (expected === null || typeof expected !== "object") { assert.equal(actual, expected, location); return; }
    assert.deepEqual(Object.keys(actual).sort(), Object.keys(expected).sort(), `${location} keys`);
    for (const key of Object.keys(expected)) near(actual[key], expected[key], `${location}.${key}`);
  }
  for (let index = 0; index < outputs.length; index++) {
    assert.equal(native[index].ok, true, `${labels[index]} native error`);
    const actual = native[index].result.result, expected = outputs[index].result;
    assert.equal(actual.status, expected.status, labels[index]); assert.deepEqual(actual.export, expected.export, labels[index]);
    assert.deepEqual(actual.operationOutcomes.map(({ id, status }) => ({ id, status })), expected.operationOutcomes.map(({ id, status }) => ({ id, status })), labels[index]);
    assert.deepEqual(actual.programs.map((program) => program.nc), expected.programs.map((program) => program.nc), `${labels[index]} NC bytes`);
    near(actual.cuttingData, expected.cuttingData, `${labels[index]}.cuttingData`);
  }
  assert.equal(await kernelHash(), kernelBefore, "Retained kernel changed during proof");
  assert((await readFile(scriptPath)).equals(scriptBytes), "Proof script changed during execution");
  for (const [name, expected] of Object.entries(vendor.files)) assert.equal(sha(await source(`vendor/camlib/${name}`)), expected, `Vendor changed during proof: ${name}`);
  for (const [name, bytes] of frozen) assert.equal(sha(await readFile(path.join(validationRoot, name))), sha(bytes), `Validation input changed during proof: ${name}`);
  assert((await artifact("build-info.json")).equals(buildBytes), "Artifact metadata changed during proof");
  assert.equal(sha(await artifact(wasmName)), sha(wasm)); assert.equal(sha(await artifact(bindingsName)), sha(bindings));
  console.log(JSON.stringify({
    engine: "actual-rust-wasm-saved-profile-cam-linuxcnc-pipeline", status: "passed", acceptance: "Node-hosted real WASM and native adapter evidence; no UI, controller or physical acceptance",
    kernelSourceSha256: kernelBefore, sourceRoot, artifactRoot, validationRoot, engineIdentity: identity, buildInfoSha256: sha(buildBytes), wasmSha256: sha(wasm), bindingsSha256: sha(bindings), vendorManifestSha256: sha(vendorBytes), scriptSha256: sha(scriptBytes), inputs: inputHashes,
    savedProjectSha256: sha(saved), projectFingerprint: store.fingerprint, disabledRoughing: { id: rough.id, reason: disabledReason, finishedCoverage: "unverified" },
    checks: { jsonHostRoundTrip: true, immutableTaskAndResultMismatchRejected: true, saveReopenExactNc: true, userOverrideAndResetExactNc: true, currentToolProfileRebound: true, missingInputsRefused: true, automaticBoreEntryModelScopeRefused: true, manualCenterlineBoreUnchanged: true, nativeCrossTargetNcBytes: true, nativeCrossTargetNumericalDiagnostics: true },
    cases: labels.map((name, index) => ({ name, requestSha256: sha(JSON.stringify(requests[index])), inputStamp: outputs[index].job.stamp, jobFingerprint: outputs[index].job.jobFingerprint, taskFingerprints: outputs[index].job.tasks.map((task) => task.taskFingerprint), resultFingerprints: outputs[index].results.map((result) => result.resultFingerprint), status: outputs[index].result.status, programs: outputs[index].result.programs.length, postedNcSha256: outputs[index].result.programs.map((program) => sha(program.nc)) })),
    baseline: { motions: baselineProgram.motions, fixtureBodies: baselineProgram.verification.fixtureBodies, uncertain: baselineProgram.uncertain, operations: baseline.result.cuttingData.map((row) => ({ id: row.operationId, toolId: row.toolId, rpm: row.spindle_rpm, feedMmMin: row.feed_mm_min, docMm: row.diagnostics.result.doc_mm, wocMm: row.diagnostics.result.woc_mm, profileBinding: row.diagnostics.profileBinding, engagementBasis: row.diagnostics.engagementBasis, cuttingModelScope: row.diagnostics.cuttingModelScope })) },
  }, null, 2));
} finally { await rm(scratch, { recursive: true, force: true }); }
