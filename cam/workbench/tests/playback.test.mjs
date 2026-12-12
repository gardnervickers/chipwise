import assert from 'node:assert/strict';
import test from 'node:test';
import { StockVolume } from '../view/volume.js';
import { PlaybackRequests } from '../contracts/timeline.js';

const url = (rev, id) => `http://localhost/sim?rev=${rev}&setup=${id}`;

test('the announced setup installs before a stalled earlier setup, once', async () => {
  let release;
  const stalled = new Promise(resolve => { release = resolve; });
  const fetched = [], installed = [];
  const requests = new PlaybackRequests(url, 4, true, undefined, async (address, {setup, rev}) => {
    assert.equal(address, url(4, setup));
    assert.equal(rev, 4);
    fetched.push(setup);
    if (setup === 'top') await stalled;
    return {timeline:setup, volume:{url:'/' + setup}};
  }, async address => address);
  const loading = requests.load(['top', 'bottom'], (id, timeline, _, decoded) => {
    assert.equal(id, timeline);
    assert.equal(decoded, 'http://localhost/' + id);
    installed.push(id);
  });
  await requests.request('bottom');
  await requests.request('bottom');
  assert.deepEqual(installed, ['bottom']);
  release();
  await loading;
  assert.deepEqual(installed, ['bottom', 'top']);
  assert.deepEqual(fetched, ['top', 'bottom']);
});

test('pre-snapshot events are shared and canceled revisions cannot install', async () => {
  for (const stale of [false, true]) {
    const fetched = [], installed = [];
    const requests = new PlaybackRequests(url, 4, false, undefined, async (_, {setup}) => {
      fetched.push(setup);
      return {timeline:setup};
    });
    requests.request('bottom');
    requests.request('bottom');
    assert.deepEqual(fetched, ['bottom']);
    if (stale) requests.controller.abort();
    await requests.load(['bottom'], id => installed.push(id));
    assert.deepEqual(installed, stale ? [] : ['bottom']);
    assert.deepEqual(fetched, ['bottom']);
  }
});

test('a feed edit needs no volume transfer unless the partial stock changed', async () => {
  for (const changed of [false, true]) {
    let installed = 'same', downloads = 0;
    const requests = new PlaybackRequests(url, 4, true, () => installed,
      async () => ({timeline:4, volume:{key:'same', url:'/stock'}}), async () => ++downloads);
    requests.request('bottom');
    await Promise.resolve();
    if (changed) installed = 'partial';
    await requests.load(['bottom'], () => {});
    assert.equal(downloads, Number(changed));
  }
});

test('two speeds share the same stock through a dwell, a cut and a scrub', () => {
  const volume = new StockVolume();
  Object.assign(volume, {removal:[1,3,65535,0], classification:[0,0,0,0],
    timeScale:.5, pitch:{x:1,y:1,z:1}, mesh:{material:{uniforms:{playhead:{}}}}});
  for (const duration of [1, 10]) {
    volume.timeline = {count:2, total:duration+4, t0:[0,duration+2], t1:[duration,duration+4]};
    volume.setTime(duration + 1);
    assert.equal(volume.mesh.material.uniforms.playhead.value, 1);
    assert.equal(volume.stockAt(0), false);
    assert.equal(volume.stockAt(1), true);
    assert.equal(volume.stockAt(1, duration + 3), false);
    assert.equal(volume.stockAt(0, duration / 4), true);
    assert.deepEqual([...volume.removedBetween([[0,duration], [duration+2,duration+4]])], [1,1]);
  }
});
