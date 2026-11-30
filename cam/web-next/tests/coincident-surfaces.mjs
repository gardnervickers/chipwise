import assert from 'node:assert/strict';
import { mkdir } from 'node:fs/promises';
import { resolve } from 'node:path';

const button = (page,name) => page.getByRole('button',{name,exact:true});
const colourModes = ['Operation','Plain','Deviation'];

function equallyDrawn(a,b) {
  return a.every((channel,i) => Math.abs(channel-b[i]) <= 3);
}

function hue([r,g,b,a]) {
  if (a < 250) return 'transparent';
  if (b-r > 52 && b-g > 28) return 'blue';
  if (g-r > 32 && g-b > 12) return 'green';
  if (r-g > 36 && r-b > 36) return 'red';
  return 'neutral';
}

function rates({composite,stock,part}) {
  const ratio = (match) => composite.filter(match).length/composite.length;
  const center = Math.floor(composite.length/2);
  return {
    samples:composite.length,
    stockAgreement:ratio((pixel,i) => equallyDrawn(pixel,stock[i])),
    partAgreement:ratio((pixel,i) => equallyDrawn(pixel,part[i])),
    differentReferences:ratio((_,i) => !equallyDrawn(stock[i],part[i])),
    nominalPartCoverage:ratio((_,i) => part[i][3] >= 250),
    stockBlue:ratio((_,i) => hue(stock[i]) === 'blue'),
    blue:ratio((pixel) => hue(pixel) === 'blue'),
    green:ratio((pixel) => hue(pixel) === 'green'),
    red:ratio((pixel) => hue(pixel) === 'red'),
    neutral:ratio((pixel) => hue(pixel) === 'neutral'),
    example:{composite:composite[center],stock:stock[center],part:part[center]},
  };
}

async function sampleFrames(page,regions) {
  return page.evaluate(async (regions) => {
    const {Vector3} = await import('three');
    const {viewport} = window.playbackWorkbench;
    const {renderer,camera,partFrame,layers} = viewport;
    const gl = renderer.getContext();
    const shown = layers.Part.visible;
    const volumeShown = layers.Volume.visible;
    viewport.draw();
    const width = gl.drawingBufferWidth, height = gl.drawingBufferHeight;
    const samplePoints = {};
    const allPoints = [];
    for (const [name,{origin,u,v}] of Object.entries(regions)) {
      const unique = new Map();
      for (let row = 0; row < 14; row++) for (let col = 0; col < 20; col++) {
        const position = origin.map((value,axis) => value+(col+.5)*u[axis]/20+(row+.5)*v[axis]/14);
        const point = new Vector3(...position).applyMatrix4(partFrame.matrix).project(camera);
        const pixel = [Math.floor((point.x+1)*width/2),Math.floor((point.y+1)*height/2)];
        if (pixel[0] >= 0 && pixel[0] < width && pixel[1] >= 0 && pixel[1] < height) unique.set(pixel.join(','),pixel);
      }
      samplePoints[name] = [...unique.values()];
      allPoints.push(...samplePoints[name]);
    }
    if (!allPoints.length) throw new Error('No coincident-stock sample points project into the viewport');
    const minX = Math.min(...allPoints.map(([x]) => x)), maxX = Math.max(...allPoints.map(([x]) => x));
    const minY = Math.min(...allPoints.map(([,y]) => y)), maxY = Math.max(...allPoints.map(([,y]) => y));
    const columns = maxX-minX+1, rows = maxY-minY+1;
    const pixels = new Uint8Array(4*columns*rows);
    const output = Object.fromEntries(Object.keys(regions).map((name) => [name,{}]));
    function capture(label,showPart,showVolume) {
      layers.Part.visible = showPart;
      layers.Volume.visible = showVolume;
      viewport.draw();
      // Read from this draw before yielding back to the browser, which can clear the default framebuffer.
      gl.readPixels(minX,minY,columns,rows,gl.RGBA,gl.UNSIGNED_BYTE,pixels);
      for (const [name,points] of Object.entries(samplePoints)) {
        output[name][label] = points.map(([x,y]) => {
          const index = 4*((y-minY)*columns+x-minX);
          return Array.from(pixels.subarray(index,index+4));
        });
      }
    }
    try {
      capture('composite',shown,volumeShown);
      capture('stock',false,true);
      capture('part',true,false);
    } finally {
      layers.Part.visible = shown;
      layers.Volume.visible = volumeShown;
      viewport.render();
    }
    return {partShown:shown,volumeShown,surfaces:output};
  },regions);
}

export async function checkCoincidentSurfaces(page,regions,screens) {
  await page.waitForFunction(() => {
    const {viewport} = window.playbackWorkbench;
    return viewport.layers.Part.children.length && viewport.fitted;
  });
  await page.locator('#view-display > summary').click();
  await page.locator('#view-display [data-action="sim-layer"][data-value="tool"]').click();
  await page.locator('#view-display > summary').click();
  const settings = page.locator('#verification-settings');
  await settings.locator('summary').click();
  const modes = settings.getByRole('radiogroup',{name:'Colour stock by'});
  await mkdir(screens,{recursive:true});
  const failures = [];
  const partMatrices = [];
  for (const view of ['machine','part']) {
    await button(page,view === 'machine' ? 'Machine view' : 'Part view').click();
    partMatrices.push(await page.evaluate(() => window.playbackWorkbench.viewport.partFrame.matrix.toArray()));
    for (const mode of colourModes) {
      await modes.getByRole('radio',{name:mode,exact:true}).click();
      const {partShown,volumeShown,surfaces} = await sampleFrames(page,regions);
      const stats = Object.fromEntries(Object.entries(surfaces).map(([name,pixels]) => [name,rates(pixels)]));
      const problems = [];
      const expect = (condition,message) => {
        if (!condition) problems.push(message);
      };
      expect(partShown && volumeShown,'The normal simulation view should show both part and volume');
      for (const surface of ['wall','floor']) {
        const sample = stats[surface];
        expect(sample.samples >= 32,`${surface} should cover enough pixels`);
        expect(sample.differentReferences >= .75,`${surface} should distinguish the nominal mesh from stock`);
        expect(sample.stockAgreement >= .95,`Coincident part pixels should leave the ${surface} stock colour intact`);
      }
      if (mode === 'Operation') {
        expect(stats.wall.stockBlue >= .80 && stats.wall.blue >= .80,
          'The roughing operation should dominate its wall near later-op voxels');
        expect(stats.fringe.green >= .60,'An actually finished patch should retain its later operation colour');
      }
      if (mode === 'Plain') {
        expect(stats.wall.neutral >= .90 && stats.floor.neutral >= .90,'Plain stock should display without operation colours');
      }
      if (mode === 'Deviation') {
        expect(stats.floor.green >= .90,'Near-part stock should keep its deviation colour');
        expect(stats.gouge.red >= .90,'The gouge witness should retain its red deviation colour');
      } else {
        expect(stats.gouge.nominalPartCoverage >= .90 && stats.gouge.differentReferences >= .90,
          'Gouge samples should intersect nominal part exposed above different stock');
        expect(stats.gouge.partAgreement >= .90,'The nominal part should remain visible through the gouge');
      }
      if (problems.length) failures.push({view,mode,problems,stats});
      await page.screenshot({path:resolve(screens,`coincident-${view}-${mode.toLowerCase()}.png`)});
    }
  }
  assert.notDeepEqual(partMatrices[0],partMatrices[1],'Coincident surfaces should exercise different rotary reference frames');
  assert.deepEqual(failures,[],'Stock and nominal-part pixels across volume modes');
}
