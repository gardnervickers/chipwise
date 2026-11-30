import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';
import { test } from 'node:test';
import { EngagementClient, emptyTrace, engagementTool, recordSample, setupDirection, tracePositions } from '../js/engagement-playback.js';
import { EngagementModel } from './engagement-oracle-driver.mjs';
import { decodePaths } from '../js/api.js';

const three = new URL('../../web-next/vendor/three.module.min.js', import.meta.url).href;
registerHooks({ resolve: (name, context, next) => next(name === 'three' ? three : name, context) });
const { Playback, Stock, Timeline, toolShape } = await import('../js/sim.js');

const box = { min: { x: 0, y: 0, z: -8 }, max: { x: 30, y: 24, z: 0 } };
const tool = { kind: 'flat', diameter: 6, fluteLength: 8 };
function operation(chords, kinds, cutter = tool, dir = 1) {
  return { segs: Float32Array.from(chords.flat()), kinds, feed: 600, dir, tool: cutter, cutter: toolShape(cutter) };
}
const slot = [5, 12, -2, 22, 12, -2];
const jsonResponse = (object, status = 200) => Response.json(object, { status });

test('native chord feeds drive sim time and HUD rates for cuts, entries and links', () => {
  const kinds = ['rapid','lead','cut','plunge','cut','rapid'];
  const chords = kinds.map((_,i)=>[i*10,0,0,(i+1)*10,0,0]);
  const segments = Buffer.from(Float32Array.from(chords.flat()).buffer).toString('base64');
  const payload = {id:'pocket',segments,kinds,feedMmMin:[null,300,120,60,0,240]};
  const properties = {feed:600,plunge:30,time:0};
  const decode = item => decodePaths({ops:[item]})[0];
  const t = new Timeline([{...decode(payload),...properties}],6000);
  assert.deepEqual(Array.from(t.feed.slice(0,t.count)),[0,300,120,60,600,240]);
  for (let i=0; i<6; i++) assert.ok(Math.abs(t.tEnd[i]-[0.1,2.1,7.1,17.1,18.1,20.6][i])<1e-9);
  assert.equal(t.locate(6).i,2);
  const old = new Timeline([{...decode({...payload,feedMmMin:undefined}),...properties}]);
  assert.deepEqual(Array.from(old.feed.slice(0,old.count)),[0,600,600,30,600,0]);
  assert.equal(decode({...payload,feedMmMin:[440]}).feedMmMin,null);
});

test('catalog tool profiles include the face mill, rounded noses, and truncated chamfer land', () => {
  assert.deepEqual(engagementTool({ ...tool, kind: 'face' }), { radius: 3, fluteLength: 8, shape: 'flat' });
  assert.equal(engagementTool({ ...tool, kind: 'ball' }).shape, 'ball');
  assert.equal(engagementTool({ ...tool, kind: 'bullnose', cornerRadius: 1 }).cornerRadius, 1);
  const chamfer = engagementTool({ diameter: 6, flute_length: 3, type: 'chamfer_mill', pointAngle: null, angle: 90, tip_diameter: 0.5 });
  assert.equal(chamfer.shape, 'cone');
  assert.ok(Math.abs(chamfer.slope - 1) < 1e-12);
  assert.equal(chamfer.tipRadius, 0.25);
  assert.equal(engagementTool({ ...tool, kind: 'drill', pointAngle: 118 }).tipRadius, 0);
  for (const record of [{ kind: 'tap' }, { kind: 'threadMill' }, { kind: 'bullnose' }, { kind: 'drill' }]) {
    assert.deepEqual(engagementTool({ ...tool, ...record }), { radius: 3, fluteLength: 8, shape: 'unsupported' });
  }
  assert.equal(engagementTool({ ...tool, fluteLength: null }), null);
});

test('top and bottom are measured relative to the display setup; side cuts retain unknown history', async () => {
  const top = { side: 'top', frame: { rotation: [[1,0,0], [0,1,0], [0,0,1]] } };
  const bottom = { side: 'bottom', frame: { rotation: [[1,0,0], [0,-1,0], [0,0,-1]] } };
  assert.equal(setupDirection(bottom, bottom), 1);
  assert.equal(setupDirection(top, bottom), -1);
  assert.equal(setupDirection({ side: 'left' }, top), null);
  const timeline = new Timeline([{ ...operation([slot], ['cut']), axisUnsupported: true }]);
  const client = new EngagementClient(box, timeline, async (_path, { body }) => {
    assert.equal(JSON.parse(body).moves[0].tool, null);
    return jsonResponse({ id: 'side' });
  });
  await client.register();
});

test('only programmed moves reach the engine and a synthetic transfer stays identifiable', async () => {
  const timeline = new Timeline([operation([slot], ['cut']), operation([slot], ['rapid'])]);
  const calls = [];
  const client = new EngagementClient(box, timeline, async (path, { body }) => {
    const packet = JSON.parse(body);
    calls.push(packet);
    return jsonResponse(path.endsWith('/program') ? { id: 'p' } : { results: packet.samples });
  });
  const request = [2, 1, 0, 2].map(index => ({ index, fraction: 0.4 }));
  assert.deepEqual(await client.samples(request), [
    { index: 1, fraction: 0.4 }, { status: 'transfer' }, { index: 0, fraction: 0.4 }, { index: 1, fraction: 0.4 },
  ]);
  assert.deepEqual(calls[0].stock, box);
  assert.deepEqual(calls[0].moves.map(({ kind }) => kind), ['cut', 'rapid']);
  assert.deepEqual(calls[0].moves[0], { from: slot.slice(0,3), to: slot.slice(3), dir: 1,
    tool: { radius: 3, fluteLength: 8, shape: 'flat' }, kind: 'cut' });
});

test('overlapping requests share registration and recover once from an evicted program', async () => {
  const timeline = new Timeline([operation([slot], ['cut'])]);
  const requests = [];
  let registered = 0;
  const client = new EngagementClient(box, timeline, async (path, { body }) => {
    const packet = JSON.parse(body);
    if (path.endsWith('/program')) return jsonResponse({ id: ++registered });
    requests.push(packet.id);
    return packet.id === 1 ? jsonResponse({ error: 'expired' }, 404) : jsonResponse({ results: [packet.samples[0].fraction] });
  });
  assert.deepEqual(await Promise.all([0.25, 0.75].map(fraction => client.samples([{ index: 0, fraction }]))), [[0.25], [0.75]]);
  assert.equal(registered, 2);
  assert.deepEqual(requests, [1, 1, 2, 2]);
});

test('the angle, removal and rapid traces keep separate witnesses and flag uncertain samples', () => {
  const timeline = new Timeline([operation([slot, [22,12,-2,22,12,-4], [22,12,-4,22,12,4]], ['cut', 'plunge', 'rapid'])]);
  const positions = [...tracePositions(timeline, 0, engagementTool(tool))];
  assert.deepEqual([...new Set(positions.map(position => position.index))], [0,1,2]);
  for (const { time, index, fraction } of positions) {
    const actual = timeline.locate(time);
    assert.equal(actual.i, index);
    assert.ok(Math.abs(actual.f - fraction) < 1e-10);
  }
  const trace = emptyTrace(5), op = timeline.ops[0];
  for (const [angleDeg, sweptAreaMm2, time] of [[180,0.002,0.2],[168,12,0.3]]) {
    recordSample(trace, op, { result: { status: 'ok', angleDeg, sweptAreaMm2 }, time });
  }
  recordSample(trace, op, { result: { status: 'ok', rapid: true, rapidContact: true, angleDeg: 360 }, time: 1 });
  recordSample(trace, op, { result: { status: 'uncertain' }, time: 1.2 });
  assert.equal(trace.angleDeg.peak.time, 0.2);
  assert.equal(trace.sweptAreaMm2.peak.time, 0.3);
  assert.equal(trace.rapidTime, 1);
  assert.equal(trace.uncertain, true);
});

test('the native raster-link result follows playback time and is independent of mesh resolution and seek order', async () => {
  const path = operation([[25,18,-2,12,18,-2], [12,18,-2,12,15,-2]], ['cut','lead']);
  const timeline = new Timeline([path]);
  let model;
  const client = new EngagementClient(box, timeline, async (url, { body }) => {
    const packet = JSON.parse(body);
    if (url.endsWith('/program')) {
      model = new EngagementModel(packet.stock, packet.moves);
      return jsonResponse({ id: 'native' });
    }
    return jsonResponse({ results: packet.samples.map(({ index, fraction }) => model.sample(index, fraction)) });
  });
  const time = timeline.tEnd[0] + (timeline.tEnd[1] - timeline.tEnd[0]) * 11 / 14;
  let first;
  for (const resolution of [30, 133]) {
    const playback = new Playback(timeline, new Stock(box, null, resolution, { headless: true }));
    playback.seek(timeline.total);
    playback.seek(time);
    const [reading] = await client.samples([{ index: playback.i, fraction: playback.f }]);
    assert.ok(Math.abs(reading.angleDeg - 168) <= 2, JSON.stringify(reading));
    assert.equal(reading.axialDepthMm, 2);
    if (first) assert.deepEqual(reading, first);
    first = reading;
  }
});

test('a catalog cutter descriptor reaches the native program and custom cuts skip the display heightfield', async () => {
  const bands = [{ bottom: 0, top: 1, radius: 4 }, { bottom: 1, top: 3, radius: 2 }];
  const catalog = { diameter: 8, flute_length: 3, type: 'slot_mill', engagementGeometry: { shape: 'bands', bands } };
  const timeline = new Timeline([operation([slot], ['cut'], catalog)]);
  assert.equal(timeline.ops[0].cutter, null);
  let native;
  const client = new EngagementClient(box, timeline, async (url, { body }) => {
    const packet = JSON.parse(body);
    if (url.endsWith('/program')) {
      assert.deepEqual(packet.moves[0].tool, { radius: 4, fluteLength: 3, shape: 'bands', bands });
      native = new EngagementModel(packet.stock, packet.moves);
      return jsonResponse({ id: 'custom' });
    }
    const results = packet.samples.map(({ index, fraction }) => native.sample(index, fraction));
    return jsonResponse({ results });
  });
  const [result] = await client.samples([{ index: 0, fraction: 0.5 }]);
  assert.equal(result.status, 'ok');
  assert.ok(Math.abs(result.sweptAreaMm2 - 12) < 0.05);
});
