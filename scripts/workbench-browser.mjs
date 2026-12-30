#!/usr/bin/env node
// Run existing browser tests against a fresh workbench in the Nix project shell.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { accessSync, constants, mkdtempSync, realpathSync, rmSync, statSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout as delay } from 'node:timers/promises';
import { run } from 'node:test';
import { tap } from 'node:test/reporters';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';

const root = realpathSync(fileURLToPath(new URL('..', import.meta.url)));
const lab = join(root, 'cam/lab');
const testsDir = join(root, 'cam/workbench/tests/browser');

function chromePath() {
  const dirs = (process.env.PATH ?? '').split(':').filter(Boolean);
  const candidates = process.env.CHROMIUM_PATH
    ? [resolve(process.env.CHROMIUM_PATH)]
    : ['google-chrome-stable', 'chromium', 'chromium-browser'].flatMap(name =>
        dirs.map(dir => join(dir, name)));
  for (const candidate of candidates) {
    try {
      accessSync(candidate, constants.X_OK);
      if (statSync(candidate).isFile()) return candidate;
    } catch { /* Check the next location. */ }
  }
  throw new Error('Chromium is unavailable. Set CHROMIUM_PATH to an installed executable.');
}

function start(command, args, env, pipeOutput = false) {
  const child = spawn(command, args, {
    cwd: root, env, detached: true, stdio: ['ignore', pipeOutput ? 'pipe' : 'inherit', 'inherit'],
  });
  const done = new Promise(resolveDone => {
    child.once('error', error => resolveDone({ error }));
    child.once('close', (code, signal) => resolveDone({ code, signal }));
  });
  return { child, done };
}

async function stop({ child, done }) {
  const active = () => child.pid && child.exitCode === null && child.signalCode === null;
  function kill(signal) {
    if (active()) {
      try { process.kill(-child.pid, signal); }
      catch (error) { if (error.code !== 'ESRCH') throw error; }
    }
  }
  kill('SIGTERM');
  if (await Promise.race([done.then(() => false), delay(2000, true, { ref: false })])) {
    kill('SIGKILL');
    await done;
  }
}

function untilAborted(promise, signal) {
  return new Promise((resolveResult, reject) => {
    const abort = () => reject(signal.reason);
    signal.addEventListener('abort', abort, { once: true });
    promise.then(resolveResult, reject).finally(() => signal.removeEventListener('abort', abort));
    if (signal.aborted) abort();
  });
}

async function command(executable, args, env, signal) {
  signal.throwIfAborted();
  const job = start(executable, args, env);
  try {
    const { code, signal: killed, error } = await untilAborted(job.done, signal);
    if (error) throw error;
    if (code !== 0) throw new Error(`${executable} exited with ${killed ?? code}`);
  } finally {
    await stop(job);
  }
}

function listen(server, signal) {
  const lines = createInterface({ input: server.child.stdout });
  const origin = new Promise((resolveOrigin, reject) => {
    lines.on('line', line => {
      console.log(line);
      const address = /^Chipwise CAM at (http:\/\/127\.0\.0\.1:[1-9]\d*)$/.exec(line);
      if (address) resolveOrigin(new URL(address[1]));
    });
    server.done.then(result => reject(result.error ?? new Error('Workbench exited before announcing its port.')));
  });
  return untilAborted(origin, AbortSignal.any([signal, AbortSignal.timeout(20000)]));
}

async function preflight(origin, chromiumPath, signal) {
  const response = await fetch(new URL('/api/shop', origin), {
    redirect: 'error', signal: AbortSignal.any([signal, AbortSignal.timeout(5000)]),
  });
  assert.equal(response.status, 200, 'Isolated workbench Shop endpoint');
  assert.deepEqual(await response.json(), { machines: [], tools: [] }, 'Disposable Shop starts empty');
  const { chromium } = createRequire(join(lab, 'package.json'))('playwright');
  const browser = await chromium.launch({
    executablePath: chromiumPath, timeout: 15000,
    args: ['--enable-unsafe-swiftshader', '--use-angle=swiftshader'],
  });
  try {
    const page = await browser.newPage();
    const workbench = await page.goto(new URL('/wb/', origin).href,
      { waitUntil: 'domcontentloaded', timeout: 10000 });
    assert.ok(workbench?.ok() && new URL(page.url()).origin === origin.origin, 'Chromium can open this workbench');
    assert.ok(await page.evaluate(() => !!document.createElement('canvas').getContext('webgl2')),
      'Chromium provides WebGL 2');
  } finally {
    await browser.close();
  }
}

async function browserTests(files, signal) {
  const missed = new Set(files);
  let failed = false;
  let skipped = 0;
  const tests = run({ files, concurrency: 1, signal });
  tests.on('test:fail', () => { failed = true; });
  tests.on('test:pass', test => {
    if (test.skip || test.todo) {
      skipped += 1;
      return;
    }
    // Node reports an empty test module as a synthetic passing file test.
    if (test.details.type === 'test' && test.file && resolve(root, test.name) !== test.file) {
      missed.delete(test.entryFile ?? test.file);
    }
  });
  for await (const chunk of tests.compose(tap)) process.stdout.write(chunk);
  signal.throwIfAborted();
  if (failed || skipped || missed.size) {
    const missing = [...missed].map(file => file.slice(root.length + 1)).join(', ');
    const reasons = [
      failed && 'a browser test failed',
      skipped && `${skipped} skipped or todo`,
      missing && `no passing tests in ${missing}`,
    ].filter(Boolean);
    throw new Error(`Browser checks incomplete: ${reasons.join('; ')}.`);
  }
}

async function main() {
  const { values, positionals } = parseArgs({
    options: { timeout: { type: 'string', default: '900' } }, allowPositionals: true,
  });
  const seconds = Number(values.timeout);
  if (!positionals.length || !Number.isSafeInteger(seconds) || seconds < 1 || seconds > 3600) {
    throw new Error('Usage: node scripts/workbench-browser.mjs [--timeout seconds] cam/workbench/tests/browser/*.browser.mjs');
  }
  const files = [...new Set(positionals.map(file => realpathSync(resolve(root, file))))];
  for (const file of files) {
    if (dirname(file) !== testsDir || !file.endsWith('.browser.mjs')) {
      throw new Error(`Expected a Workbench .browser.mjs test: ${file}`);
    }
  }
  const chromium = chromePath();
  const scratch = mkdtempSync('/tmp/cwb.');
  const abort = new AbortController();
  const interrupt = () => abort.abort(new Error('Browser run interrupted.'));
  process.on('SIGTERM', interrupt);
  process.on('SIGINT', interrupt);
  const signal = AbortSignal.any([abort.signal, AbortSignal.timeout(seconds * 1000)]);
  const env = { ...process.env, TMPDIR: scratch, TMP: scratch, TEMP: scratch,
    CHROMIUM_PATH: chromium, NODE_PATH: join(lab, 'node_modules') };
  const target = resolve(root, env.CARGO_TARGET_DIR ?? 'target');
  let server;
  try {
    console.log(`Browser work directory: ${scratch}`);
    await command('npm', ['ci', '--offline', '--include=dev', '--ignore-scripts', '--no-audit', '--no-fund',
      '--prefix', lab], env, signal);
    await command('cargo', ['build', '--locked', '--profile', 'quick', '-p', 'chipwise-cam-server',
      '--bin', 'chipwise-cam'], env, signal);
    server = start(join(target, 'quick/chipwise-cam'), ['serve', '--host', '127.0.0.1',
      '--port', '0', '--workspace', join(scratch, 'jobs'), '--event-log-dir', 'off'], env, true);
    const origin = await listen(server, signal);
    Object.assign(process.env, { TMPDIR: scratch, TMP: scratch, TEMP: scratch,
      CHROMIUM_PATH: chromium, NODE_PATH: env.NODE_PATH, CHIPWISE_WB_URL: origin.href });
    await preflight(origin, chromium, signal);
    await browserTests(files, signal);
  } finally {
    if (server) await stop(server);
    rmSync(scratch, { recursive: true, force: true });
    process.off('SIGTERM', interrupt);
    process.off('SIGINT', interrupt);
    console.log(`Removed browser work directory: ${scratch}`);
  }
}

try {
  await main();
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
