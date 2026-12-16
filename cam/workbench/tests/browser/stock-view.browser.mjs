import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import test from 'node:test';

const require = createRequire(new URL('../../../lab/package.json', import.meta.url));

// Render the actual shader against an opaque part. The camera looks at the
// same patch before and after a cut, with uncut stock behind the part.
test('orbiting a paused replay preserves thin stock, thickness colour and occlusion',
  {timeout:30000}, async () => {
    const { chromium } = require('playwright');
    const browser = await chromium.launch({executablePath:process.env.CHROMIUM_PATH,
      args:['--enable-unsafe-swiftshader', '--use-angle=swiftshader']});
    try {
      const page = await browser.newPage();
      const modules = new Map();
      for (const path of ['view/volume.js', 'sim.js', 'vendor/three.module.min.js']) {
        modules.set('/'+path, await readFile(new URL('../../'+path, import.meta.url)));
      }
      await page.route('**/*', (route) => {
        const path = new URL(route.request().url()).pathname;
        if (path === '/') return route.fulfill({contentType:'text/html', body:
          '<script type="importmap">{"imports":{"three":"/vendor/three.module.min.js"}}</script>'});
        return route.fulfill({contentType:'text/javascript', body:modules.get(path)});
      });
      await page.goto('http://workbench.test/');
      const results = await page.evaluate(async () => {
        const T = await import('three');
        const {StockVolume} = await import('./view/volume.js');
        const {decodeVolume} = await import('./sim.js');
        const renderer = new T.WebGLRenderer();
        renderer.setSize(65,65);
        const gl = renderer.getContext();
        const cameras = [new T.PerspectiveCamera(18,1,.5,100), new T.OrthographicCamera(-3,3,3,-3,.5,100)];
        const samples = [];
        for (const thin of [false,true]) {
          const scene = new T.Scene();
          const setup = new T.Group();
          if (thin) setup.rotation.set(.7,1.2,.4);
          scene.add(setup);
          const meta = {dims:[16,16,8],min:[-6,-8,0],max:[6,8,8],timeScale:1};
          const n = 16*16;
          const data = new ArrayBuffer(4*n*8);
          const removal = new Uint16Array(data,0,n*8);
          const classes = new Uint8Array(data,3*n*8);
          removal.fill(65535,0,3*n); // buried stock and two model layers
          classes.fill(2,n,3*n);
          // A strip only two rows wide makes the orthographic ray direction
          // observable. Aiming parallel rays at the grid origin misses it.
          removal.fill(1,3*n+7*16,3*n+9*16);
          classes.fill(thin ? 6 : 0,3*n,4*n);
          const volume = new StockVolume(renderer);
          await volume.upload(meta,decodeVolume(meta,data));
          volume.timeline = {count:1,t0:[0],t1:[1],total:1};
          // The thinner layer is closer to the part than one step of
          // the shader's final bisection.
          const top = thin ? 3.997 : 3.3;
          const part = new T.Mesh(new T.BoxGeometry(12,16,top-1),new T.MeshBasicMaterial({color:0x888888}));
          part.position.z = (1+top)/2;
          setup.add(part,volume.mesh);
          const face = new T.Vector3(0,0,top), normal = new T.Vector3(0,0,1);
          const center = setup.localToWorld(face.clone());
          for (const heat of [false,true]) {
            volume.setHeat(heat);
            for (const camera of cameras) for (const degrees of [0,30,55,68]) {
              const a = degrees*Math.PI/180;
              camera.position.copy(setup.localToWorld(new T.Vector3(15*Math.sin(a),0,top+15*Math.cos(a))));
              camera.lookAt(center);
              const pixel = (t) => {
                volume.setTime(t);
                renderer.render(scene,camera);
                const rgba = new Uint8Array(4);
                gl.readPixels(32,32,1,1,gl.RGBA,gl.UNSIGNED_BYTE,rgba);
                return [...rgba].slice(0,3);
              };
              const before = pixel(0), left = volume.thicknessAt(face,normal);
              // Changing the buried CAD surface must not reveal a future cut.
              part.material.color.setHex(0xff00ff);
              const buried = pixel(0);
              part.material.color.setHex(0x888888);
              const after = pixel(1), cleared = volume.thicknessAt(face,normal);
              samples.push({thin,heat,type:camera.type,degrees,before,buried,after,top,left,cleared});
            }
          }
          volume.dispose();
          part.geometry.dispose();
          part.material.dispose();
        }
        renderer.dispose();
        return samples;
      });
      for (const sample of results) {
        const {thin,heat,before,after} = sample;
        const ref = results.find(s => s.thin === thin && s.heat === heat).before;
        const label = JSON.stringify(sample);
        assert.ok(Math.max(...before)-Math.min(...before) > 25, label);
        assert.ok(before.every((v,i) => Math.abs(v-ref[i]) <= 2), label);
        assert.deepEqual(sample.buried,before,label);
        assert.ok(after.every(v => Math.abs(v-136) <= 1), label);
        assert.ok(Math.abs(sample.left-(4-sample.top)) < 1e-9, label);
        assert.equal(sample.cleared,0,label);
      }
    } finally { await browser.close(); }
  });
