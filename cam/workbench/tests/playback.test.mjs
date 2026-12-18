import assert from 'node:assert/strict';
import test from 'node:test';
import { Vector3 } from 'three';
import { StockVolume } from '../view/volume.js';
import { PlaybackRequests, Timeline } from '../contracts/timeline.js';
import { restAt } from '../contracts/status.js';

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

test('the depth lens sees the occupied fraction of a boundary cell on either side of a wall', () => {
  for (const [sign,classification] of [[1,6],[-1,3]]) {
    const volume = Object.assign(new StockVolume(), {
      min:[1,-2,0], dims:[2,1,1], pitch:new Vector3(.75,1,.5),
      timeline:{count:1,t0:[0],t1:[1],total:1}, timeScale:1,
      removal:[0,0], classification:[0,0],
    });
    const cell = sign > 0 ? 0 : 1;
    volume.removal[cell] = 1;
    volume.classification[cell] = classification;
    const normal = new Vector3(sign,0,0);
    const at = x => volume.thicknessAt(new Vector3(x,-1.5,.25),normal);
    assert.ok(Math.abs(at(1.75-sign*.008) - .008) < 1e-9);
    assert.equal(at(1.75),0); // the occupied neighbour is behind the face
    assert.equal(at(1.75-sign*Number.EPSILON),0); // pick roundoff
    volume.setTime(1);
    assert.equal(at(1.75-sign*.008),0);
  }
});

test('the depth lens follows a normal across unequal cells and stops at the first gap', () => {
  const volume = Object.assign(new StockVolume(), {
    min:[0,0,0], dims:[4,4,1], pitch:new Vector3(.5,1,2),
    removal:new Uint16Array(16).fill(65535), classification:new Uint8Array(16),
  });
  const distance = () => volume.thicknessAt(new Vector3(.25,.5,1),new Vector3(1,2,0).normalize());
  // The ray crosses cell corners. Neighbours that it only touches don't
  // interrupt the first two cells. There is more stock beyond the gap.
  volume.removal[1] = volume.removal[4] = volume.removal[10] = 0;
  assert.ok(Math.abs(distance() - Math.hypot(.75,1.5)) < 1e-9);
  volume.classification[0] = 2;
  assert.ok(Math.abs(distance() - Math.hypot(.75,1.5)) < 1e-9);
  volume.removal[5] = 0;
  assert.equal(distance(),0);
});

test('the depth lens distinguishes a lasting thin band from bulk and temporary stock', () => {
  const volume = Object.assign(new StockVolume(), {
    min:[0,0,0], dims:[4,4,1], pitch:new Vector3(.34,.34,.5),
    timeline:{count:1,t0:[0],t1:[1],total:1}, timeScale:1,
    removal:new Uint16Array(16), classification:new Uint8Array(16),
  });
  const read = () => volume.thicknessAt(new Vector3(.06,.06,.25),new Vector3(1,1,0).normalize());
  volume.removal[0] = volume.removal[15] = 65535;
  volume.classification[0] = 6;
  assert.equal(read(),'thin'); // the bulk past a gap does not contribute

  volume.removal[5] = 65535;
  assert.ok(Math.abs(read() - Math.hypot(.62,.62)) < 1e-9);
  volume.classification[5] = 6;
  assert.equal(read(),'thin');

  volume.removal[5] = 1;
  assert.ok(Math.abs(read() - Math.hypot(.62,.62)) < 1e-9);
  volume.setTime(1);
  assert.equal(read(),'thin');
  volume.removal[0] = 0;
  assert.equal(read(),0);
});

test('the lens search boundary is inclusive regardless of pitch roundoff', () => {
  for (const w of [.5,.73,.87,1]) {
    const volume = Object.assign(new StockVolume(), {
      min:[0,0,0], dims:[5,1,1], pitch:new Vector3(w,1,1),
      removal:[0,0,0,65535,0], classification:[0,0,0,1,0],
    });
    const normal = new Vector3(1,0,0);
    const from = x => volume.thicknessAt(new Vector3(x,.5,.5),normal);
    assert.ok(Math.abs(from(0)-4*w) < 1e-9);
    volume.removal = [0,0,0,0,65535];
    volume.classification = [0,0,0,0,1];
    assert.equal(from(.9*w),0);
  }
});

// A job with a tool change before each toolpath. A setup's simulation
// clock has no tool change in it: the job clock adds each before its toolpath.
function changeJob(changes) {
  const ops = [['a', 's1', 10], ['c', 's1', 20], ['d', 's2', 6]].map(([id, setup, playbackTime]) =>
    ({id, setup, playbackTime, timeBreakdown:{toolChange:changes[id] ?? 0}}));
  return {
    setups:['s1', 's2'].map((id) => ({id, ops:ops.filter((op) => op.setup === id)})),
    ops:new Map(ops.map((op) => [op.id, op])),
  };
}
// Setup s1 simulated: `a` cuts 0–10, an authored 2 s dwell, `c` cuts 12–32.
const dwelling = new Map([['s1', {timeline:{total:32, ops:[{id:'a', t0:0, t1:10}, {id:'c', t0:12, t1:32}]}}]]);

// Machine seconds of tool change between job times a and b.
const changed = (clock, a, b) => clock.changes.reduce((sum, c) => sum + Math.max(0, Math.min(b, c.t1) - Math.max(a, c.t0)), 0);

test('playback skips every tool change and plays moves and dwells at speed', () => {
  // Frames and times are binary fractions, so every sum below is exact.
  const frame = 1/64;
  for (const [changes, sims] of [[{a:32, c:32, d:8}, dwelling], [{a:45, c:8, d:5}, new Map()]]) {
    const clock = Timeline.fromDocument(changeJob(changes), sims);
    const moving = clock.spans.reduce((sum, s) => sum + s.t1 - s.t0, 0) + (sims.size ? 2 : 0);
    // The clock keeps every tool change: its total is the cycle time.
    assert.equal(clock.total, moving + changes.a + changes.c + changes.d);
    assert.deepEqual(clock.changes.map((c) => c.t1 - c.t0), [changes.a, changes.c, changes.d]);
    for (const speed of [1, .25, 2]) {
      let t = 0, frames = 0, playing = true;
      while (playing) {
        const step = clock.step(t, frame, speed);
        // Each frame plays exactly speed × frame of motion or dwell, and
        // skips whole any tool change it reaches, first, mid-job or across setups.
        assert.equal(step.t - t - changed(clock, t, step.t), frame*speed);
        assert.ok(!clock.changes.some((c) => c.t0 <= step.t && step.t < c.t1), `frame at ${step.t} is in a tool change`);
        ({t, playing} = step);
        frames++;
      }
      assert.equal(t, clock.total);
      assert.equal(frames*frame, moving/speed, 'wall time is the moves and dwells alone');
    }
  }
});

test('one frame skips a change it starts in, lands on or crosses, several at once', () => {
  // a: change 0–8, cut 8–18, dwell 18–20; c: change 20–28, cut 28–48;
  // d in the next setup: change 48–56, cut 56–62.
  const clock = Timeline.fromDocument(changeJob({a:8, c:8, d:8}), dwelling);
  assert.deepEqual(clock.changes.map((c) => [c.t0, c.t1]), [[0, 8], [20, 28], [48, 56]]);
  assert.equal(clock.total, 62);
  assert.equal(clock.play(0, 0, 1), 8, 'first play starts at the first move');
  assert.equal(clock.play(24, .5, 1), 28.5, 'from mid-change');
  assert.equal(clock.play(19, 1, 1), 28, 'the dwell plays; landing on a change skips it');
  assert.equal(clock.play(10, 1, 1), 11);
  assert.equal(clock.play(0, 32, 1), 56, 'three changes in one frame, into the next setup');
  assert.equal(clock.play(0, 16, 2), 56);
  assert.equal(clock.play(50, 0, 4), 56);
  assert.equal(clock.play(56, 2, 1), 58, 'after the last change, machine time');
  // Scrubbing into a change still shows it: tool and stock wait.
  assert.equal(clock.at(24).local, 12);
  assert.equal(clock.step(17, 50, 1).t, 62);
  assert.equal(clock.step(17, 50, 1).playing, false);
});

test('a skipped tool change keeps every danger stop and waits at the fence', () => {
  const clock = Timeline.fromDocument(changeJob({a:8, c:8, d:8}), dwelling);
  // A finding during a tool change sits at the start of the next toolpath.
  const stops = [{key:'x', t:28}, {key:'y', t:33}];
  const at = clock.step(17, 50, 1, stops);
  assert.deepEqual([at.stop, at.playing, at.t], [stops[0], false, 17]);
  assert.equal(clock.step(28, 6, 1, stops, restAt(null, stops[0])).stop, stops[1]);
  // A stop the clock puts inside a skipped change is not jumped over.
  assert.equal(clock.step(19, 1, 1, [{t:24}]).stop.t, 24);
  // Behind a fence, playback skips the change up to the fence and waits.
  const fenced = Timeline.fromDocument(changeJob({c:32}), new Map([['s1', {...dwelling.get('s1'), same:new Set(['a'])}]]));
  assert.equal(fenced.fence, 44);
  const held = fenced.step(11, 1, 1);
  assert.deepEqual([held.t, held.playing], [fenced.limit, true]);
  assert.equal(fenced.step(held.t, 1, 1).t, fenced.limit);
  // Once the toolpath is in, it plays on from the end of the change.
  const lifted = Timeline.fromDocument(changeJob({c:32}), dwelling);
  assert.equal(lifted.step(held.t, .5, 1).t, 44.5);
});
