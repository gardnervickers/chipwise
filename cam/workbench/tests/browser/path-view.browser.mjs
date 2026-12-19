import assert from 'node:assert/strict';
import test from 'node:test';
import { render } from './webgl.mjs';

// Read the composited colour, including Three's stencil state between draws
// and frames. A material inspection alone won't catch a stale stencil mask
// after orbiting, or the same pass stamped opaque by a later operation.
test('crowded strokes leave the underlying material legible across frames and operations',
  {timeout:30000}, async () => {
    const results = await render(['view/paths.js','view/moves.js'], async () => {
      const T = await import('three');
      const {PathLayer} = await import('./view/paths.js');
      const samples = [];
      for (const antialias of [false,true]) {
        const renderer = new T.WebGLRenderer({antialias,stencil:true,alpha:true});
        renderer.setSize(65,65);
        const gl = renderer.getContext();
        const camera = new T.OrthographicCamera(-32,32,32,-32,.1,100);
        camera.position.z = 10;
        const scene = new T.Scene();
        const part = new T.Mesh(new T.PlaneGeometry(50,50),new T.MeshBasicMaterial());
        const paths = new PathLayer({multisample:gl.getParameter(gl.SAMPLES)>1});
        scene.add(part,paths.group);
        const row = (id, count, move='cut') => ({
          id, positions:Array(count).fill([-20,0,1,20,0,1]).flat(),
          motions:[{move,segments:count}],
        });
        const pixel = () => {
          renderer.render(scene,camera);
          const rgba = new Uint8Array(4);
          gl.readPixels(32,32,1,1,gl.RGBA,gl.UNSIGNED_BYTE,rgba);
          return [...rgba].slice(0,3);
        };
        for (const color of [0x435064,0xd49056]) {
          part.material.color.setHex(color);
          paths.set([]);
          const plain = pixel();
          // Overlap can be local: e.g. multiple passes from separate
          // operations, each sparse enough to get the full pen weight.
          paths.set(Array.from({length:12}, (_,i) => row(String(i),1)));
          const stacked = pixel();
          paths.quiet(true);
          const picking = pixel();
          paths.quiet(false);
          paths.set([row('finish',12)]);
          const few = pixel();
          paths.set([row('finish',500),row('second',200)]);
          const dense = pixel();
          const repeat = pixel();
          paths.group.rotation.z = Math.PI/2;
          const turned = pixel();
          paths.group.rotation.z = 0;
          part.position.z = 2;
          const occluded = pixel();
          part.position.z = 0;
          paths.set([row('bridge',1,'link')]);
          const link = pixel();
          paths.travel.value = false;
          const hidden = pixel();
          paths.set([row('entry',1,'ramp')]);
          const ramp = pixel();
          paths.travel.value = true;
          samples.push({plain,stacked,picking,few,dense,repeat,turned,occluded,link,hidden,ramp});
        }
        paths.set([]);
        part.material.dispose();
        part.geometry.dispose();
        renderer.dispose();
      }
      return samples;
    });
    for (const {plain,few,dense,repeat,turned,occluded,link,hidden,ramp} of results) {
      assert.notDeepEqual(dense,plain);
      for (const other of [few,repeat,turned]) assert.deepEqual(other,dense);
      assert.deepEqual(occluded,plain);
      assert.notDeepEqual(link,plain);
      assert.deepEqual(hidden,plain);
      assert.notDeepEqual(ramp,plain);
    }
    // A dark face and warm stock must still read differently under a dense path.
    for (const [a,b] of [[results[0],results[1]],[results[2],results[3]]]) {
      assert.ok(Math.abs(a.dense[0]-b.dense[0]) > 50);
      const contrast = Math.abs(a.plain[0]-b.plain[0]);
      // Allow one byte of rounding at each end of the colour comparison.
      assert.ok(Math.abs(a.stacked[0]-b.stacked[0]) >= contrast*.25-2);
      assert.ok(Math.abs(a.picking[0]-b.picking[0]) >= contrast*.5-2);
      assert.notDeepEqual(a.stacked,a.plain);
      assert.notDeepEqual(a.picking,a.plain);
    }
  });
