import assert from 'node:assert/strict';
import { withWorkbench } from './browser.mjs';

await withWorkbench(async ({browser,url}) => {
  const page = await browser.newPage();
  try {
    await page.goto(url);
    const {inside,above,behind,removed} = await page.evaluate(async () => {
      const {Viewport} = await import('./viewport.js');
      const {decodeVolume} = await import('./simulation.js');
      const {Vector3} = await import('three');
      const host = document.createElement('div');
      host.style.cssText = 'width:240px;height:240px;position:fixed;top:0;left:0';
      document.body.append(host);
      const view = new Viewport(host);
      const metadata = {dims:[8,8,8],min:[-8,-8,-8],max:[8,8,8],timeScale:1};
      const bytes = new ArrayBuffer(8**3*4);
      const codes = new Uint16Array(bytes,0,8**3).fill(65535);
      // A buried move whose voxels disappear at t=1, with a permanent roof above.
      codes.fill(1,(4*8+2)*8,(4*8+3)*8);
      view.setSimulation({ops:[],tools:[]},'top');
      await view.uploadVolume('top',192,metadata,decodeVolume(metadata,bytes));
      view.useVolume(192);
      view.toolpaths([{id:'op',moves:[[-3,.5],[0,10],[4,-10]].map(([y,z]) =>
        ({kind:'cut',from:[-6,y,z],xyz:[6,y,z]}))}]);
      view.visibility({Toolpaths:true},'op',{sim:true,toolpaths:true,simulation:{stock:true}});
      view.span = 24;
      view.cameraView('Top');
      const gl = view.renderer.getContext();
      function maxChange(y) {
        // Cover the pixels either side of the projected line, including antialiasing.
        function strip(showPaths) {
          view.layers.Toolpaths.visible = showPaths;
          view.draw();
          const point = new Vector3(0,y,0).project(view.camera);
          const x = Math.floor((point.x+1)*gl.drawingBufferWidth/2);
          const row = Math.floor((point.y+1)*gl.drawingBufferHeight/2);
          const pixels = new Uint8Array(16*5*4);
          gl.readPixels(x-8,row-2,16,5,gl.RGBA,gl.UNSIGNED_BYTE,pixels);
          return pixels;
        }
        const off = strip(false), on = strip(true);
        return Math.max(...on.map((v,i) => Math.abs(v-off[i])));
      }
      const inside = maxChange(-3), above = maxChange(0), behind = maxChange(4);
      view.volumeMesh.material.uniforms.playhead.value = 1;
      return {inside,above,behind,removed:maxChange(-3)};
    });
    assert.ok(inside > 3 && above > inside*1.5,`Buried line should be faint. Inside ${inside}, above ${above}.`);
    assert.equal(behind,0,'A line in air behind the stock stays occluded.');
    assert.equal(removed,0,'A cut-away voxel behind a solid roof no longer qualifies for the buried pass.');
    console.log('Chipwise CAM path through stock passed');
  } finally {
    await page.close();
  }
});
