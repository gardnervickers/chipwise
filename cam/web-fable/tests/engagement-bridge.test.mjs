import assert from 'node:assert/strict';
import { once } from 'node:events';
import { createServer } from 'node:http';
import { test } from 'node:test';
import { engagementRoutes } from '../engagement-bridge.mjs';

test('the HTTP bridge retains native stock across concurrent, random-access sample batches', async (t) => {
  const handle = engagementRoutes();
  const server = createServer((req, res) => handle(req.url, req, res));
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const base = `http://127.0.0.1:${server.address().port}/engagement/`;
  const post = (path, object, extraHeaders) => fetch(base + path, {
    method: 'POST', headers: { 'content-type': 'application/json', ...extraHeaders }, body: JSON.stringify(object),
  });
  const program = {
    stock: { min: { x: -15, y: -10, z: -8 }, max: { x: 15, y: 10, z: 0 } },
    moves: Array.from({ length: 2 }, () => ({
      from: [-8, 0, -2], to: [8, 0, -2], dir: 1,
      kind: 'cut', tool: { radius: 2, fluteLength: 4, shape: 'flat' },
    })),
  };
  program.forceModels = { mill: {
    tool: program.moves[0].tool, rotation: 'clockwise',
    coefficients: { shearNPerMm2: [1000, 0, 0], edgeNPerMm: [0, 0, 0] },
    teeth: [{ phaseOffsetRad: 0, stations: [{ radiusMm: 2, heightMm: 1, phaseOffsetRad: 0,
      normal: [1, 0], widthMm: 2, edgeLengthMm: 2 }] }],
  } };
  let id;
  t.after(async () => {
    if (id) await fetch(base + 'program/' + id, { method: 'DELETE' });
    await new Promise((resolve) => server.close(resolve));
  });
  assert.equal((await post('program', program, { origin: 'https://another.invalid' })).status, 403);
  const opened = await post('program', program);
  const registration = await opened.json();
  assert.equal(opened.status, 200, JSON.stringify(registration));
  id = registration.id;
  assert.equal(typeof id, 'string');
  for (const kind of ['raipd', undefined]) {
    const bad = { ...program, moves: [{ ...program.moves[0], kind }] };
    assert.equal((await post('program', bad)).status, 400);
  }
  const queries = [1, 0].map((index) => post('sample', { id, samples: [{ index, fraction: 0.5 }] }));
  const replies = await Promise.all((await Promise.all(queries)).map((res) => res.json()));
  assert.equal(replies[0].results[0].angleDeg, 0);
  assert.equal(replies[1].results[0].angleDeg, 180);
  const forced = await post('sample', { id, samples: [{ index: 0, fraction: 0.5,
    force: { model: 'mill', feedMmMin: 600, rpm: 5000, phases: 4 } }] });
  assert.equal(forced.status, 200);
  assert.equal((await forced.json()).results[0].force.peakNormN, 240);
  const invalid = await post('sample', { id, samples: [{ index: 9, fraction: 0.5 }] });
  assert.equal(invalid.status, 400);
  assert.equal(typeof (await invalid.json()).error, 'string');
  await fetch(base + 'program/' + id, { method: 'DELETE' });
  assert.equal((await post('sample', { id, samples: [] })).status, 404);
});
