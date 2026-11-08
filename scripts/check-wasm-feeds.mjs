#!/usr/bin/env node
// Execute the actual browser WASM math boundary against the frozen Python
// oracle. This script never imports Python or substitutes a JS implementation.
import { createHash } from 'node:crypto';
import { readFile, readdir } from 'node:fs/promises';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { spawnSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import path from 'node:path';

const checkoutRoot = fileURLToPath(new URL('../', import.meta.url));
const argumentsByName = new Map();
for (let index = 2; index < process.argv.length; index += 2) {
  const name = process.argv[index], value = process.argv[index + 1];
  if (!['--source-root', '--artifact-root'].includes(name) || !value) throw new Error('Usage: check-wasm-feeds.mjs [--source-root IMMUTABLE_SOURCE] [--artifact-root BUILT_SITE]');
  argumentsByName.set(name, value);
}
const root = path.resolve(argumentsByName.get('--source-root') ?? checkoutRoot);
const artifactRoot = path.resolve(argumentsByName.get('--artifact-root') ?? path.join(checkoutRoot, 'site'));
const sha256 = (data) => createHash('sha256').update(data).digest('hex');
const read = (name) => readFile(path.join(root, name));
const readArtifact = (name) => readFile(path.join(artifactRoot, name));
async function filesBelow(directory) {
  const entries = await readdir(path.join(root, directory), { withFileTypes: true });
  const files = await Promise.all(entries.map((entry) => {
    const name = `${directory}/${entry.name}`;
    return entry.isDirectory() ? filesBelow(name) : entry.isFile() ? [name] : [];
  }));
  return files.flat();
}
// Mirror build_web.py's bounded kernel fingerprint, including bundled tables.
async function sourceFingerprint() {
  const patchNames = await readdir(path.join(root, 'patches')).catch((error) => {
    if (error.code === 'ENOENT') return []; // Accepted older snapshots predate optional patches.
    throw error;
  });
  const files = [
    'Cargo.toml', 'Cargo.lock', 'rust/Cargo.toml', 'rust/camlib-wasm32.patch',
    'upstream-sources.json', 'crates/chipwise-feeds/Cargo.toml',
    ...await filesBelow('rust/src'), ...await filesBelow('crates/chipwise-feeds/src'),
    ...patchNames.filter((name) => /^camlib-.*\.patch$/.test(name)).map((name) => `patches/${name}`),
  ];
  const digest = createHash('sha256');
  for (const name of files.sort()) {
    digest.update(name); digest.update('\0');
    digest.update(await read(name)); digest.update('\0');
  }
  return digest.digest('hex');
}
const buildBytes = await readArtifact('build-info.json');
const build = JSON.parse(buildBytes);
if (!build.compute_artifacts || !build.kernel_source_sha256) {
  throw new Error('Build a Rust/browser candidate with scripts/build-web.sh first.');
}
const sourceBefore = await sourceFingerprint();
const feedsSourceHashes = {};
for (const name of (await filesBelow('crates/chipwise-feeds/src')).sort()) feedsSourceHashes[name] = sha256(await read(name));
if (sourceBefore !== build.kernel_source_sha256) {
  throw new Error(`WASM artifact source ${build.kernel_source_sha256} differs from declared source ${sourceBefore}; rebuild that candidate or select its exact immutable source root.`);
}
const [wasm, bindings] = await Promise.all([readArtifact('step2cam/step2cam_bg.wasm'), readArtifact('step2cam/step2cam.js')]);
const engine = await import(pathToFileURL(path.join(artifactRoot, 'step2cam/step2cam.js')));
await engine.default({ module_or_path: wasm });
if (typeof engine.feeds_operation !== 'function') {
  throw new Error('The built WASM artifact has no feeds_operation export; rebuild after adding the thin feeds dispatcher.');
}

const exactIntegerKeys = new Set(['flutes', 'tool_number', 'restarts', 'initialization_tries', 'seed', 'radial_passes']);
function difference(actual, expected, location, tolerance, key = '') {
  if (typeof actual !== typeof expected || (actual === null) !== (expected === null)) {
    return `${location}: type/null mismatch ${JSON.stringify(actual)} != ${JSON.stringify(expected)}`;
  }
  if (typeof expected === 'number') {
    if (!Number.isFinite(actual) || !Number.isFinite(expected)) return `${location}: nonfinite number`;
    if (exactIntegerKeys.has(key)) return actual === expected ? null : `${location}: integer ${actual} != ${expected}`;
    const limit = Math.max(tolerance.float_absolute, tolerance.float_relative * Math.abs(expected));
    return Math.abs(actual - expected) <= limit ? null : `${location}: ${actual} != ${expected} (tolerance ${limit})`;
  }
  if (Array.isArray(expected)) {
    if (!Array.isArray(actual) || actual.length !== expected.length) return `${location}: array length/type mismatch`;
    for (let index = 0; index < expected.length; index++) {
      const error = difference(actual[index], expected[index], `${location}[${index}]`, tolerance);
      if (error) return error;
    }
    return null;
  }
  if (expected !== null && typeof expected === 'object') {
    if (Array.isArray(actual)) return `${location}: object replaced by array`;
    const a = Object.keys(actual).sort(), b = Object.keys(expected).sort();
    if (JSON.stringify(a) !== JSON.stringify(b)) return `${location}: keys ${JSON.stringify(a)} != ${JSON.stringify(b)}`;
    for (const childKey of b) {
      const error = difference(actual[childKey], expected[childKey], `${location}.${childKey}`, tolerance, childKey);
      if (error) return error;
    }
    return null;
  }
  return actual === expected ? null : `${location}: ${JSON.stringify(actual)} != ${JSON.stringify(expected)}`;
}
const fixtureDir = 'tests/fixtures/rust-feeds';
const names = (await readdir(path.join(root, fixtureDir))).filter((name) => name.endsWith('.json')).sort();
const fixtures = await Promise.all(names.map(async (name) => {
  const bytes = await read(`${fixtureDir}/${name}`);
  return { name, bytes, document: JSON.parse(bytes) };
}));
const generatorHash = sha256(await read('scripts/generate-rust-feeds-fixtures.py'));
for (const { name, document } of fixtures) {
  if (document.oracle.source_sha256['scripts/generate-rust-feeds-fixtures.py'] !== generatorHash) {
    throw new Error(`Oracle ${name} was not frozen by the generator retained in the declared source root`);
  }
}
const runnerPath = 'crates/chipwise-feeds/examples/dispatch_json.rs';
const runnerHash = sha256(await read(runnerPath));
const nativeTarget = path.join(tmpdir(), `chipwise-feeds-native-${sourceBefore.slice(0, 16)}`);
function runNative(requests) {
  const run = spawnSync('cargo', ['run', '--quiet', '--locked', '--manifest-path', path.join(root, 'Cargo.toml'), '-p', 'chipwise-feeds', '--example', 'dispatch_json'], {
    cwd: root, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024,
    env: { ...process.env, CARGO_TARGET_DIR: nativeTarget },
    input: requests.map((request) => JSON.stringify(request)).join('\n') + '\n',
  });
  if (run.status !== 0) throw new Error(`Native runner from declared source failed: ${run.error?.message ?? run.stderr}`);
  const outputs = run.stdout.trim().split('\n').filter(Boolean).map((line) => JSON.parse(line));
  if (outputs.length !== requests.length) throw new Error(`Native runner produced ${outputs.length} outputs for ${requests.length} requests`);
  return outputs;
}
const nativeOracle = runNative(fixtures.flatMap(({ document }) => document.cases.map(({ kind, input }) => ({ kind, input }))));
let nativeIndex = 0;
const fixtureHashes = {};
const counts = {};
const failures = [];
let evaluated = 0;
for (const { name, bytes, document } of fixtures) {
  fixtureHashes[name] = sha256(bytes);
  const seen = new Set();
  for (const test of document.cases) {
    if (seen.has(test.id)) throw new Error(`Duplicate fixture ID in ${name}: ${test.id}`);
    seen.add(test.id);
    evaluated++;
    counts[test.kind] = (counts[test.kind] ?? 0) + 1;
    try {
      const output = engine.feeds_operation(test.kind, JSON.stringify(test.input));
      const actual = JSON.parse(output);
      const native = nativeOracle[nativeIndex];
      const nativeError = difference(native, test.expected, `native/${name}/${test.id}`, document.tolerances);
      if (nativeError) failures.push(nativeError);
      const error = difference(actual, test.expected, `${name}/${test.id}`, document.tolerances);
      if (error) failures.push(error);
      const crossTargetError = difference(actual, native, `WASM-native/${name}/${test.id}`, document.tolerances);
      if (crossTargetError) failures.push(crossTargetError);
    } catch (error) {
      failures.push(`${name}/${test.id}: WASM export threw ${error.message ?? error}`);
    }
    nativeIndex++;
  }
}

const first = fixtures.find(({ name }) => name === 'evaluate_cut.json').document.cases[0].input;
const calculator = fixtures.find(({ name }) => name === 'calculator.json').document.cases[0].input;
const clone = (value) => structuredClone(value);
const malformedMachine = clone(first); malformedMachine.request.machine.min_rpm = malformedMachine.request.machine.max_rpm + 1;
const overflowDefaults = clone(calculator);
overflowDefaults.profiles.family.material_adjustments.aluminum = { surface_speed_scale: 1e308, chipload_scale: 1 };
const overflowingTap = {
  machine: clone(first.request.machine), material: clone(first.request.material),
  options: { nominal_diameter_mm: 1e308, pitch_mm: 1, tap_drill_mm: 5 },
};
const rejected = [];
const probes = [
  ['unknown-operation', '__unknown_feeds_operation__', {}],
  ['missing-calculate-bounds', 'calculate', { profiles: calculator.profiles, options: {} }],
  ['overflow-defaults', 'resolve_defaults', overflowDefaults],
  ['overflow-deep-ratio', 'deep_hole_derating', { depth_mm: 1e308, diameter_mm: 1e-308 }],
  ['overflow-tapping', 'calculate_tapping', overflowingTap],
  ['invalid-drill-diameter', 'generic_drill_feed', { tool: { ...first.request.tool, family: 'drill', diameter_mm: 0 }, material_name: 'aluminum' }],
  ['invalid-drill-lip-count', 'generic_drill_feed', { tool: { ...first.request.tool, family: 'drill', flutes: 0 }, material_name: 'aluminum' }],
  ['invalid-machine', 'evaluate_cut', malformedMachine],
];
const nativeProbes = runNative(probes.map(([, kind, input]) => ({ kind, input })));
for (const [index, [name, kind, input]] of probes.entries()) {
  try {
    const result = JSON.parse(engine.feeds_operation(kind, JSON.stringify(input)));
    const invalidCut = result.ok === true && result.result?.valid === false;
    if (result.ok !== false && !invalidCut) throw new Error('invalid input accepted');
    if (result.ok === false && (!result.error?.type || !result.error?.message)) throw new Error('error lacks category/message');
    const native = nativeProbes[index];
    if (native.ok !== false && !(native.ok === true && native.result?.valid === false)) throw new Error('native accepted invalid input');
    const crossTargetError = difference(result, native, `WASM-native/probe/${name}`, { float_absolute: 1e-11, float_relative: 1e-9 });
    if (crossTargetError) throw new Error(crossTargetError);
    rejected.push(name);
  } catch (error) {
    failures.push(`${name}: ${error.message ?? error}`);
  }
}
// Malformed JSON is outside the typed operation DTO and may throw at parsing.
const nativeMalformed = spawnSync(path.join(nativeTarget, 'debug/examples/dispatch_json'), [], {
  cwd: root, encoding: 'utf8', input: '{\n', maxBuffer: 1024 * 1024,
});
if (nativeMalformed.status !== 1 || nativeMalformed.signal || nativeMalformed.error || !nativeMalformed.stderr.trim() || /panicked|unreachable executed/.test(nativeMalformed.stderr)) {
  failures.push('malformed-json: native parser accepted input, failed to execute, or panicked');
}
try {
  const result = JSON.parse(engine.feeds_operation('calculate', '{'));
  if (result.ok !== false || !result.error?.message) failures.push('malformed-json: accepted or lacks a structured error');
  else rejected.push('malformed-json');
} catch (error) {
  if (error instanceof WebAssembly.RuntimeError) failures.push(`malformed-json: WASM trapped (${error.message})`);
  else rejected.push('malformed-json');
}

const sourceAfter = await sourceFingerprint();
if (sourceAfter !== sourceBefore) failures.push('Kernel source changed during the differential run');
for (const { name } of fixtures) {
  if (fixtureHashes[name] !== sha256(await read(`${fixtureDir}/${name}`))) failures.push(`Fixture ${name} changed during the differential run`);
}
if (!buildBytes.equals(await readArtifact('build-info.json')) ||
    sha256(wasm) !== sha256(await readArtifact('step2cam/step2cam_bg.wasm')) ||
    sha256(bindings) !== sha256(await readArtifact('step2cam/step2cam.js'))) {
  failures.push('Built artifact changed during the differential run');
}
console.log(JSON.stringify({
  engine: 'actual-step2cam-webassembly-feeds', kernelSourceSha256: sourceBefore,
  scope: argumentsByName.has('--source-root') ? 'declared-immutable-source-snapshot' : 'current-checkout',
  sourceRoot: root, artifactRoot, nativeRunnerSha256: runnerHash, oracleGeneratorSha256: generatorHash,
  feedsSourceSha256: feedsSourceHashes,
  wasmSha256: sha256(wasm), bindingsSha256: sha256(bindings), fixtureSha256: fixtureHashes,
  oracleCases: evaluated, operationCounts: counts, rejectionProbes: rejected,
  unsupportedOperations: [], declaredSourceMatchesArtifact: true, nativeCases: nativeOracle.length,
  oracleSemantics: 'exact categories, keys, nulls, arrays and integer counts; frozen per-file numeric tolerances',
  passed: failures.length === 0, failures,
}, null, 2));
if (failures.length) {
  console.error(`${failures.length} WASM feeds differential failures in ${evaluated} cases`);
  process.exitCode = 1;
}
