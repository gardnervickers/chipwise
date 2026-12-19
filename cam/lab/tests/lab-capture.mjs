import assert from 'node:assert/strict';
import { once } from 'node:events';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { dirname, extname, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright';
import { exportCases } from './lab-fixture.mjs';
import { captureMachineCase, machineCases } from './lab-machine.mjs';

const tests = dirname(fileURLToPath(import.meta.url));
const web = resolve(tests, '..');
const vendor = resolve(web, '../workbench/vendor');
const live = process.env.CHIPWISE_WEB_URL;
const data = process.env.CHIPWISE_LAB_DATA;
const baselines = process.env.CHIPWISE_LAB_BASELINE;
const machine = process.argv.includes('--machine');
assert(process.argv.slice(2).every(arg => arg === '--machine'), 'Usage: npm run lab -- [--machine]');
assert(!(live && data), 'Choose CHIPWISE_WEB_URL or CHIPWISE_LAB_DATA');
assert(!(machine && baselines), 'Pixel comparisons apply to part replay only');
const fixtureMode = !live && !data;
const output = process.env.CHIPWISE_LAB_RESULTS
  ? resolve(process.env.CHIPWISE_LAB_RESULTS)
  : await mkdtemp(resolve(tmpdir(), 'chipwise-lab-'));
assert(!baselines || resolve(baselines) !== output, 'Use different baseline and result directories');
const tolerance = { channel: 14, fraction: 0.002 };
const viewport = { width: 1440, height: 960 };
const contentType = {
  '.html': 'text/html; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.bin': 'application/octet-stream',
};

function staticServer(dataRoot) {
  return createServer(async (request, response) => {
    try {
      const url = new URL(request.url, 'http://localhost');
      const path = decodeURIComponent(url.pathname);
      const fromData = path.startsWith('/lab-data/');
      const fromVendor = path.startsWith('/workbench/vendor/');
      const root = fromData ? dataRoot : fromVendor ? vendor : web;
      const relative = fromData ? path.slice('/lab-data/'.length)
        : fromVendor ? path.slice('/workbench/vendor/'.length)
        : path === '/lab/' ? 'index.html' : path.replace(/^\/(lab\/)?/, '');
      const file = resolve(root, relative);
      const type = contentType[extname(file)];
      if (!file.startsWith(root + sep) || !type) throw new Error('Unknown asset');
      const bytes = await readFile(file);
      response.writeHead(200, { 'content-type': type, 'content-length': bytes.length });
      response.end(bytes);
    } catch {
      response.writeHead(404).end('Asset not found');
    }
  });
}

function casePath(root, id, name) {
  const parts = id.split('/');
  assert(parts.every((part) => part !== '.' && part !== '..' && /^[\w.-]+$/.test(part)), `Unsafe case ID: ${id}`);
  return resolve(root, ...parts, name);
}

async function write(path, bytes) {
  await mkdir(dirname(path), { recursive: true });
  await writeFile(path, bytes);
}

async function compare(browserPage, expected, actual) {
  return browserPage.evaluate(async ({ expected, actual, channel, fraction }) => {
    async function open(base64) {
      const image = await createImageBitmap(await (await fetch(`data:image/png;base64,${base64}`)).blob());
      const canvas = document.createElement('canvas');
      canvas.width = image.width;
      canvas.height = image.height;
      const context = canvas.getContext('2d', { willReadFrequently: true });
      context.drawImage(image, 0, 0);
      const pixels = context.getImageData(0, 0, canvas.width, canvas.height).data;
      image.close();
      return { width: canvas.width, height: canvas.height, pixels };
    }
    const [before, after] = await Promise.all([open(expected), open(actual)]);
    const width = Math.max(before.width, after.width);
    const height = Math.max(before.height, after.height);
    const canvas = document.createElement('canvas');
    canvas.width = width;
    canvas.height = height;
    const context = canvas.getContext('2d');
    const diff = context.createImageData(width, height);
    let different = 0;
    for (let y = 0; y < height; y++) {
      for (let x = 0; x < width; x++) {
        const a = 4 * (y * before.width + x);
        const b = 4 * (y * after.width + x);
        const d = 4 * (y * width + x);
        const inBoth = x < before.width && y < before.height && x < after.width && y < after.height;
        let changed = !inBoth;
        if (inBoth) {
          for (let c = 0; c < 4; c++) changed ||= Math.abs(before.pixels[a + c] - after.pixels[b + c]) > channel;
        }
        if (changed) {
          different++;
          diff.data.set([255, 0, 128, 255], d);
        } else {
          for (let c = 0; c < 3; c++) diff.data[d + c] = 200 + after.pixels[b + c] / 5;
          diff.data[d + 3] = 255;
        }
      }
    }
    const differingFraction = different / (width * height);
    const sameSize = before.width === after.width && before.height === after.height;
    const match = sameSize && differingFraction <= fraction;
    if (!match) context.putImageData(diff, 0, 0);
    return {
      match, different, differingFraction,
      expectedSize: [before.width, before.height], actualSize: [after.width, after.height],
      diff: match ? null : canvas.toDataURL('image/png').split(',')[1],
    };
  }, { expected: expected.toString('base64'), actual: actual.toString('base64'), ...tolerance });
}

async function checkFrame(browserPage, id, name, png) {
  const actualPath = casePath(output, id, name + '.png');
  const diffPath = casePath(output, id, name + '.diff.png');
  await write(actualPath, png);
  await rm(diffPath, { force: true });
  if (!baselines) return { name, match:true, compared:false };
  const baselinePath = casePath(baselines, id, name + '.png');
  let expected;
  try {
    expected = await readFile(baselinePath);
  } catch (error) {
    if (error.code !== 'ENOENT') throw error;
    return { name, match: false, error: 'Missing baseline', actualPath };
  }
  const { diff, ...result } = await compare(browserPage, expected, png);
  if (diff) {
    await write(diffPath, Buffer.from(diff, 'base64'));
    return { name, ...result, actualPath, diffPath };
  }
  return { name, ...result, compared:true };
}

const state = (page) => page.evaluate(() => window.labCapture.state());
const resetCamera = (page) => page.evaluate(() => window.labCapture.resetCamera());

async function checkFocus(page, attribute) {
  const buttons = page.locator(`[${attribute}]:visible`);
  const candidates = await buttons.evaluateAll((elements, attribute) => elements.map((element, index) => ({
    index, location: JSON.parse(element.getAttribute(attribute)),
  })), attribute);
  const chosen = candidates.find(({ location }) => location.point_mm && location.item != null)
    ?? candidates.find(({ location }) => location.point_mm);
  if (!chosen) return { focused: false, highlighted: false };
  await resetCamera(page);
  const before = await state(page);
  await buttons.nth(chosen.index).click();
  const after = await state(page);
  assert.notDeepEqual(after.target, before.target, `${attribute} left the camera target unchanged`);
  assert(after.target.every((value, i) => Math.abs(value - chosen.location.point_mm[i]) < 1e-5),
    `${attribute} focused ${after.target}, expected ${chosen.location.point_mm}`);
  const highlighted = after.highlightedLines.length > 0;
  if (chosen.location.item != null) {
    const { op_id, span, item } = chosen.location;
    assert(highlighted, `${attribute} did not highlight the attributed move`);
    assert(after.highlightedSources.length > 0 && after.highlightedSources.every((source) =>
      source.op_id === op_id && source.span === span && source.item === item),
    `${attribute} highlighted a different canonical move`);
  }
  return { focused: true, highlighted: chosen.location.item != null && highlighted };
}

async function checkComparison(page, current, record) {
  if (!current.comparison) {
    assert.match(await page.locator('#lab-comparison').innerText(), /no reference program/i);
    return;
  }
  const control = page.locator('#lab-show-comparison');
  await control.uncheck();
  assert.equal((await state(page)).comparisonOverlay, false, 'Reference overlay remained visible');
  await control.check();
  assert.equal((await state(page)).comparisonOverlay, true, 'Reference overlay did not render');
  const table = page.locator('#lab-comparison table');
  assert(await table.locator('tbody tr').count(), 'Comparison has no metric rows');
  record.comparison = true;
  // The synthetic overlay has its own interaction check. Use the live
  // no-counterpart view for the shared reference screenshots.
  if (fixtureMode) {
    assert.match(await table.innerText(), /cycle time/i);
    await page.evaluate(() => window.labCapture.suppressComparison());
  }
}

async function waitForReady(page, region) {
  await page.waitForFunction((region) => {
    const panel = document.querySelector('#lab-' + region);
    const diagnostic = document.querySelector('#lab-case-status');
    if (!diagnostic.hidden && diagnostic.classList.contains('bad')) throw new Error(diagnostic.textContent);
    if (panel.dataset.state === 'error') throw new Error(panel.textContent);
    return panel.dataset.state === 'ready';
  }, region, { polling: 50 });
}

async function captureCase(page, url, entry, record) {
  const caseUrl = new URL(url);
  caseUrl.hash = entry.id.split('/').map(encodeURIComponent).join('/');
  const errors = [];
  const onError = (error) => errors.push(error.message);
  page.on('pageerror', onError);
  try {
    // A new document isolates case load timings and keeps hash-only
    // navigation from picking up the previous case's ready state.
    await page.goto('about:blank');
    const start = performance.now();
    await page.goto(caseUrl.href);
    const scene = page.locator('#lab-scene');
    await waitForReady(page, 'scene');
    record.sceneReadyMs = Math.round(performance.now() - start);
    await waitForReady(page, 'report');
    record.reportReadyMs = Math.round(performance.now() - start);
    await page.evaluate(() => document.fonts.ready);
    const current = await state(page);
    assert.equal(current.caseId, entry.id);
    assert(current.duration > 0, `Missing playback timeline for ${entry.id}`);
    record.duration = current.duration;
    record.volume = current.volume;
    if (fixtureMode || live) {
      assert(['progressive', 'final'].includes(current.volume), `No simulated stock for ${entry.id}`);
    }
    await checkComparison(page, current, record);
    await resetCamera(page);
    let startImage;
    record.changedPixels = 0;
    for (const [name, fraction] of [['start', 0], ['middle', 0.5], ['end', 1], ['panels', 0]]) {
      const frameStart = performance.now();
      const renderMs = await page.evaluate((seconds) => {
        const begin = performance.now();
        window.labCapture.seek(seconds);
        return Math.round((performance.now() - begin) * 10) / 10;
      }, current.duration * fraction);
      const options = { animations: 'disabled', caret: 'hide', scale: 'css' };
      const png = name === 'panels'
        ? await page.screenshot({ ...options, fullPage: true })
        : await scene.screenshot(options);
      const captureMs = Math.round(performance.now() - frameStart);
      // Do not accept a lost WebGL context or a blank, frozen viewport as
      // a new visual reference. Check the captured pixels even without a baseline.
      if (name === 'start') startImage = png;
      if (name === 'middle' || name === 'end') {
        const delta = await compare(page, startImage, png);
        record.changedPixels = Math.max(record.changedPixels, delta.different);
      }
      const frame = await checkFrame(page, entry.id, name, png);
      record.frames.push({ ...frame, renderMs, captureMs });
    }
    assert(record.changedPixels > 0, 'Playback rendered the same scene at all three times');
    record.gate = await checkFocus(page, 'data-gate-location');
    record.mutation = await checkFocus(page, 'data-mutation-witness');
    assert.deepEqual(errors, [], 'Lab browser errors');
  } catch (error) {
    if (errors.length) throw new Error(errors.join('\n'), { cause: error });
    throw error;
  } finally {
    page.off('pageerror', onError);
  }
}

async function run(fixture) {
  const server = live ? null : staticServer(data ? resolve(data) : fixture);
  const summary = { provider: live ? 'live' : 'static', baseline: baselines ?? null, tolerance, viewport, cases: [] };
  let browser;
  try {
    if (server) {
      server.listen(0, '127.0.0.1');
      await once(server, 'listening');
    }
    const base = live || `http://127.0.0.1:${server.address().port}`;
    const url = new URL('/lab/?capture=1', base);
    if (server) url.searchParams.set('data', '../lab-data/');
    const indexUrl = new URL(live ? '/api/lab/cases' : '/lab-data/index.json', base);
    const singleProcess = process.env.CHROMIUM_SINGLE_PROCESS === '1';
    const args = ['--disable-crashpad-for-testing', '--enable-unsafe-swiftshader', '--use-angle=swiftshader',
      ...(singleProcess ? ['--single-process', '--use-gl=angle', '--disable-gpu-sandbox']
        : [])];
    browser = process.env.CHIPWISE_CHROMIUM_CDP
      ? await chromium.connectOverCDP(process.env.CHIPWISE_CHROMIUM_CDP)
      : await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args });
    const context = await browser.newContext({ viewport, deviceScaleFactor: 1, colorScheme: 'light', reducedMotion: 'reduce' });
    const page = await context.newPage();
    page.setDefaultTimeout(90_000);
    const response = await context.request.get(indexUrl.href);
    assert(response.ok(), `Case index returned HTTP ${response.status()}`);
    const index = await response.json();
    assert(index.cases.length, 'The Lab index has no cases');
    assert.equal(index.schema_version, 2, 'Re-export cases with the current chipwise-camcheck');
    if (machine) {
      for (const id of machineCases.keys()) assert(index.cases.some((entry) => entry.id === id), 'Missing case ' + id);
    }
    for (const entry of index.cases) {
      if (machine && !machineCases.has(entry.id)) continue;
      const record = { id: entry.id, frames: [] };
      summary.cases.push(record);
      try {
        if (machine) {
          const detailUrl = new URL(live ? '/api/lab/cases/' + encodeURIComponent(entry.id) : '/lab-data/cases/' + entry.id + '/case.json',base);
          Object.assign(record,await captureMachineCase(page,url,entry,detailUrl,output,write));
        } else {
          await captureCase(page, url, entry, record);
        }
      } catch (error) {
        record.error = error.message;
      }
      const failed = record.error || record.frames.some((frame) => !frame.match);
      const timing = machine ? '' : ` · scene ${record.sceneReadyMs ?? '—'} ms · report ${record.reportReadyMs ?? '—'} ms`;
      console.log(`${failed ? 'FAIL' : 'PASS'} ${entry.id}${timing}`);
      if (record.error) console.error(record.error);
      for (const frame of record.frames.filter(({ match }) => !match)) {
        console.error(`  ${frame.name} · ${frame.error ?? (100 * frame.differingFraction).toFixed(3) + '% differing pixels'}`);
      }
    }
    if (!machine && fixtureMode) assert(summary.cases.some((record) => record.comparison), 'Missing the synthetic reference comparison');
    if (!machine && (fixtureMode || live)) {
      for (const kind of ['gate', 'mutation']) {
        assert(summary.cases.some((record) => record[kind]?.highlighted),
          `No ${kind} click focused the scene and highlighted a move`);
      }
    }
  } catch (error) {
    summary.error = error.message;
    console.error(error.message);
  } finally {
    try {
      await browser?.close();
    } finally {
      if (server) await new Promise((done) => server.close(done));
    }
  }
  const failed = Boolean(summary.error) || summary.cases.some((record) => record.error || record.frames.some((frame) => !frame.match));
  await write(resolve(output, 'summary.json'), JSON.stringify({ ...summary, passed: !failed }, null, 2) + '\n');
  console.log(`Lab captures and summary: ${output}`);
  if (failed) process.exitCode = 1;
}

const fixture = fixtureMode ? await mkdtemp(resolve(tmpdir(), 'chipwise-lab-cases-')) : null;
try {
  if (fixture) await exportCases(fixture, machine);
  await run(fixture);
} finally {
  if (fixture) await rm(fixture, {recursive:true, force:true});
}
