import assert from 'node:assert/strict';
import { viewportMenu, withWorkbench } from './browser.mjs';

const row = (page,id) => page.locator('#tree-'+id);
const stockTime = (page) => page.evaluate(() => window.workbench.viewport.volumeMesh.material.uniforms.playhead.value);
const scrub = (page,time) => page.locator('#program-position').evaluate((el,t) => {
  el.value = t;
  el.dispatchEvent(new Event('input',{bubbles:true}));
},time);

async function openFixture(page,url,jobId,noVolume) {
  await page.route('**/app.js',async (route) => {
    const response = await route.fetch();
    await route.fulfill({response,body:await response.text()+'\nwindow.workbench = {s,viewport};'});
  });
  await page.route('**/api/jobs/'+jobId,async (route) => {
    const response = await route.fetch();
    const job = await response.json();
    const ops = job.setups[0].ops;
    Object.assign(ops[0],{kind:'parallel',planFaces:[],targets:{faces:['F1','F2']}});
    Object.assign(ops[1],{n:4,kind:'contour',toolNumber:1});
    ops.splice(1,0,{...ops[0],id:'refused',n:2,name:'Refused cut',status:'refused',reason:'No entry',time:0},
      {...ops[0],id:'disabled',n:3,name:'Skipped cut',enabled:false,time:0});
    await route.fulfill({response,json:job});
  });
  await page.route('**/api/machines',async (route) => {
    const response = await route.fetch();
    await route.fulfill({response,json:(await response.json()).map((machine) => ({...machine,rotaryAxes:['B']}))});
  });
  await page.route('**/features?*',async (route) => {
    const response = await route.fetch();
    const features = await response.json();
    const adjacent = {
      F1:[{face:'F2',angleDeg:3}],F2:[{face:'F1',angleDeg:3},{face:'F3',angleDeg:30}],
      F3:[{face:'F2',angleDeg:30}],
    };
    await route.fulfill({response,json:features.map((f) => ({...f,adjacent:adjacent[f.id] || []}))});
  });
  await page.addInitScript(({jobId,noVolume}) => {
    sessionStorage.setItem('chipwise.cam.open-job.v1',JSON.stringify({jobId,step:'paths'}));
    if (noVolume) {
      const get = WebGL2RenderingContext.prototype.getParameter;
      WebGL2RenderingContext.prototype.getParameter = function(key) {
        return key === this.MAX_3D_TEXTURE_SIZE ? 1 : get.call(this,key);
      };
    }
  },{jobId,noVolume});
  await page.goto(url);
  await row(page,'op-1').click();
  await page.locator('#play:enabled').waitFor();
  await page.waitForFunction((noVolume) => {
    const {s,viewport} = window.workbench;
    return viewport.fitted && (noVolume ? s.simFallback : viewport.volumeResolution === 384);
  },noVolume);
}

async function checkSelection(page) {
  const [rough,finish] = await page.evaluate(() => window.workbench.s.timeline.ops);
  const selected = row(page,'setup-setup-1');
  await selected.click();
  assert.equal(await page.locator('.op-bands span').count(),2);
  assert.equal(await stockTime(page),0);
  await scrub(page,finish.t1-.1);
  await page.locator('#play').click();
  await page.getByRole('button',{name:'Replay',exact:true}).waitFor();
  assert.equal(await stockTime(page),finish.t1);
  assert.equal(await selected.getAttribute('aria-selected'),'true');
  await scrub(page,finish.t0);
  const removalVolume = () => page.evaluate(() => window.workbench.viewport.volumeMesh.material.uniforms.removal.value.uuid);
  const setupVolume = await removalVolume();
  const setupMoment = await stockTime(page);
  assert.equal(setupMoment,finish.t0);
  await page.locator('#play').click();
  await page.locator('#tree-op-2.running').waitFor();
  assert.equal(await selected.getAttribute('aria-selected'),'true');
  await row(page,'op-2').click();
  assert.equal(await removalVolume(),setupVolume);
  assert.equal(await stockTime(page),setupMoment);
  assert.deepEqual(await page.evaluate(() => {
    const {s,viewport} = window.workbench;
    return [s.playing,viewport.layers.Tool.visible,...new Set(viewport.pathMaterials.filter((m) => m.visible).map((m) => m.userData.op))];
  }),[false,false,'op-2']);
  assert.equal(await page.locator('.op-bands span').count(),1);
  assert.deepEqual(await page.locator('.sim-marker').evaluateAll((nodes) => nodes.map((el) => el.dataset.value)),['2']);
  const findings = page.locator('#inspector [data-action="problem"]');
  assert.deepEqual(await findings.evaluateAll((nodes) => nodes.map((el) => el.dataset.value)),['2']);
  assert.match(await findings.textContent(),/0:25/);
  const slider = page.locator('#program-position');
  assert.equal(Number(await slider.inputValue()),0);
  assert.equal(Number(await slider.getAttribute('max')),finish.t1-finish.t0);
  assert.match(await page.locator('#stock-caption').textContent(),/2[–-]3 not cut/);

  for (const [id,label] of [['refused','No path'],['disabled','Off']]) {
    await row(page,id).click();
    assert.equal(await row(page,id).locator('.time').textContent(),'—');
    assert.equal(await page.locator('#play').isDisabled(),true);
    assert.match(await page.locator('#dock').innerText(),new RegExp(label));
    assert.equal(await stockTime(page),rough.t1);
    assert.equal(await page.locator('.op-bands span').count(),0);
  }

  await row(page,'op-1').click();
  const camera = () => page.evaluate(() => {
    const {viewport} = window.workbench;
    viewport.draw();
    return [viewport.camera.matrixWorld.toArray(),viewport.camera.projectionMatrix.toArray()];
  });
  const frame = await camera();
  const inspector = page.locator('#inspector');
  const markup = await inspector.innerHTML();
  const bounds = await inspector.boundingBox();
  await scrub(page,rough.t1-rough.t0-.1);
  await slider.press('Space');
  await page.getByRole('button',{name:'Replay',exact:true}).waitFor();
  assert.equal(await stockTime(page),rough.t1);
  assert.equal(await page.evaluate(() => window.workbench.viewport.layers.Tool.visible),true);
  assert.deepEqual(await camera(),frame);
  assert.deepEqual(await inspector.boundingBox(),bounds);
  assert.equal(await inspector.innerHTML(),markup);
  await page.getByRole('button',{name:'Replay',exact:true}).click();
  await page.waitForFunction(() => {
    const {s} = window.workbench;
    return s.playing && s.playhead.time > 0 && s.playhead.time < s.timeline.ops[0].t1;
  });
  await page.locator('#view').press('Escape');
  assert.equal(await stockTime(page),rough.t0);
  assert.equal(await page.locator('#tool-position').textContent(),'');
  await page.locator('#view').press('ArrowRight');
  assert.ok(await stockTime(page) > rough.t0);
  await row(page,'op-1').click();
  await row(page,'op-1').press('ArrowRight');
  assert.equal(await stockTime(page),rough.t0);
  await page.locator('#play').click();
  await page.locator('#view').press('Space');

  for (const width of [1000,760]) {
    await page.setViewportSize({width,height:850});
    for (const id of ['play','program-position','timeline-position']) {
      const visible = await page.locator('#'+id).boundingBox();
      assert.ok(visible && visible.x >= 0 && visible.x+visible.width <= width,id+' fits at '+width);
    }
    assert.equal(await page.locator('#tool-position').isVisible(),false);
    if (width === 760) {
      const boxes = await Promise.all(['view','dock','tree','inspector'].map((id) => page.locator('#'+id).boundingBox()));
      boxes.slice(1).forEach((box,i) => assert.ok(box.y >= boxes[i].y+boxes[i].height-1));
    }
  }
  await page.setViewportSize({width:1360,height:900});
}

async function checkAxisPicking(page,point) {
  const before = await page.evaluate(() => window.workbench.s.job.rev);
  const requests = [];
  await page.route('**/axis-preview',async (route) => {
    const body = route.request().postDataJSON();
    assert.equal(route.request().headers()['if-match'],String(before));
    requests.push(body);
    const refused = body.face && !body.flip;
    const axis = body.face ? [refused ? -1 : 1,0,0] : [0,0,1];
    await route.fulfill({json:{rev:before,axis,nearestAxis:refused ? [0,0,1] : axis,
      errorDeg:refused ? 90 : 0,inTravel:!refused,previousAngles:{B:0},angles:{B:refused ? 0 : 90},
      orientation:body.face ? {kind:'tool_axis',axis} : body.orientation}});
  });
  await page.locator('[data-action="open-panel"][data-value="axis"]').click();
  await page.getByRole('radio',{name:'Face normal',exact:true}).click();
  await page.getByText('Pick a face for the tool axis',{exact:true}).waitFor();
  await page.mouse.click(point.x,point.y);
  const inspector = page.locator('#inspector');
  await inspector.getByText('Nearest rotary B',{exact:true}).waitFor();
  assert.equal(await inspector.getByRole('button',{name:'Apply and plan'}).isEnabled(),false);
  await inspector.getByRole('button',{name:'Flip',exact:true}).click();
  await inspector.locator('[data-action="apply-panel"]:enabled').waitFor();
  assert.deepEqual(requests.slice(-2),[{face:'F1',flip:false},{face:'F1',flip:true}]);
  await inspector.getByRole('radio',{name:'Angles',exact:true}).click();
  assert.equal(await inspector.locator('#index-B').inputValue(),'90');
  await inspector.locator('#index-B').fill('42');
  await inspector.locator('[data-action="apply-panel"]:enabled').waitFor();
  assert.deepEqual(requests.at(-1),{orientation:{kind:'rotary',b:42}});
  await inspector.getByRole('button',{name:'Cancel',exact:true}).click();
  assert.equal(await page.evaluate(() => window.workbench.s.job.rev),before);
  await page.unroute('**/axis-preview');
}

async function checkPicking(page,noVolume) {
  await row(page,'op-1').click();
  await page.locator('#view-camera > summary').click();
  await page.getByRole('button',{name:'Top',exact:true}).click();
  // The pocket floor is 8.1 mm below the stock at this ray.
  const sample = () => page.evaluate(async () => {
    const {Vector3} = await import('three');
    const {viewport} = window.workbench;
    viewport.draw();
    const {renderer,camera} = viewport;
    const point = new Vector3(1,1,-8.1).project(camera);
    const rect = renderer.domElement.getBoundingClientRect();
    const gl = renderer.getContext();
    const pixel = new Uint8Array(4);
    gl.readPixels((1+point.x)*gl.drawingBufferWidth/2,(1+point.y)*gl.drawingBufferHeight/2,1,1,gl.RGBA,gl.UNSIGNED_BYTE,pixel);
    return {pixel:[...pixel],x:rect.x+(1+point.x)*rect.width/2,y:rect.y+(1-point.y)*rect.height/2};
  });
  const solid = await sample();
  const cancel = page.locator('#inspector').getByRole('button',{name:'Cancel',exact:true});
  for (const key of ['boundary','limits']) {
    await scrub(page,1);
    await page.locator(`[data-action="open-panel"][data-value="${key}"]`).click();
    assert.deepEqual(await page.evaluate(() => {
      const {s} = window.workbench;
      return [s.playing,s.playhead.time,s.pickingStock];
    }),[false,0,true]);
    if (key === 'boundary') {
      await page.locator('#boundary-mode').selectOption('rectangle');
      for (const offset of [2,-2]) {
        await page.locator('#boundary-offset').fill(String(offset));
        await page.locator('#boundary-offset').press('Tab');
        const outward = await page.evaluate(() => {
          const {Preview} = window.workbench.viewport.layers;
          const [outline,arrow] = Preview.children[0].children;
          const points = outline.geometry.getAttribute('position');
          const cx = (points.getX(0)+points.getX(2))/2, cy = (points.getY(0)+points.getY(2))/2;
          const end = arrow.geometry.getAttribute('position');
          return Math.hypot(end.getX(1)-cx,end.getY(1)-cy) > Math.hypot(end.getX(0)-cx,end.getY(0)-cy);
        });
        assert.equal(outward,offset > 0);
      }
    } else {
      await page.locator('[data-action="add-zone"]').click();
      await page.locator('#zone-face-choices > summary').click();
      await page.locator('[data-action="zone-face"][data-value="F1"]').click();
      assert.equal(await page.evaluate(() => {
        const {Preview} = window.workbench.viewport.layers;
        return Preview.children[0].children.some((mesh) => mesh.isMesh && mesh.material.color.getHex() === 0xcd4833);
      }),true);
    }
    await cancel.click();
    assert.equal(await page.evaluate(() => window.workbench.viewport.layers.Preview.children.length),0);
  }
  await page.locator('#play').click();
  const faces = page.locator('[data-action="open-panel"][data-value="faces"]');
  await faces.getByText('Whole part (auto)',{exact:true}).waitFor();
  await faces.click();
  await page.locator('#scene.geometry-picking').waitFor();
  assert.deepEqual(await page.evaluate(() => {
    const {s,viewport} = window.workbench;
    return [s.playing,s.playhead.time,viewport.layers.Part.visible,viewport.layers.Tool.visible];
  }),[false,0,true,false]);
  const editing = await sample();
  if (!noVolume) assert.notDeepEqual(editing.pixel,solid.pixel);
  await page.locator('[data-bind="panel-tangent"]').check();
  const angle = page.locator('[data-bind="panel-angle"]');
  await angle.fill('3');
  await angle.press('Tab');
  await page.locator('#view').press('1');
  await page.mouse.move(editing.x,editing.y);
  await page.waitForFunction(() => window.workbench.viewport.layers.Hover.children.length === 2);
  const preview = await page.evaluate(() => window.workbench.viewport.hoverKey.split(',').sort());
  assert.deepEqual(preview,['F1','F2']);
  await page.mouse.click(editing.x,editing.y);
  const picks = page.locator('#inspector [data-action="remove-pick"]');
  assert.deepEqual(await picks.evaluateAll((nodes) => nodes.map((node) => node.dataset.value).sort()),preview);
  await page.mouse.click(editing.x,editing.y);
  assert.equal(await picks.count(),0);
  await angle.fill('2');
  await angle.press('Tab');
  await page.mouse.move(editing.x,editing.y);
  await page.waitForFunction(() => window.workbench.viewport.layers.Hover.children.length === 1);
  await page.mouse.click(editing.x,editing.y);
  assert.deepEqual(await picks.evaluateAll((nodes) => nodes.map((node) => node.dataset.value)),['F1']);
  await cancel.click();
  await faces.getByText('Whole part (auto)',{exact:true}).waitFor();
  assert.deepEqual((await sample()).pixel,solid.pixel);
  if (!noVolume) await checkAxisPicking(page,editing);
  await row(page,'op-2').click();
  await page.locator('[data-action="open-panel"][data-value="compensation"]').click();
  await page.locator('[data-action="wear-mode"][data-value="wear"]').click();
  await page.locator('#inspector').getByText('D1',{exact:true}).waitFor();
  assert.equal(await page.evaluate(() => window.workbench.s.pickingStock),false);
  if (!noVolume) assert.equal(await page.evaluate(() => window.workbench.viewport.volumeMesh.material.uniforms.stockOpacity.value),1);
  await cancel.click();
  await row(page,'op-1').click();
  if (noVolume) {
    assert.deepEqual(await page.evaluate(() => {
      const {layers} = window.workbench.viewport;
      return [layers.Part.visible,layers.Volume.visible,layers.Toolpaths.visible];
    }),[true,false,true]);
    await page.locator('#play').click();
    await page.waitForFunction(() => window.workbench.s.playhead.time > 0 && window.workbench.viewport.layers.Tool.visible);
  }
}

async function checkApply(page) {
  const layersMenu = await viewportMenu(page,'layers');
  for (const name of ['Fixtures','Rapids']) {
    const layer = layersMenu.getByRole('button',{name,exact:true});
    if (await layer.getAttribute('aria-pressed') === 'false') await layer.click();
  }
  const pathColor = () => page.evaluate(() => window.workbench.viewport.layers.Toolpaths.children[0].material.color.getHex());
  const current = await pathColor();
  let resumePlan, resumeCheck;
  const plan = new Promise((resolve) => { resumePlan = resolve; });
  const check = new Promise((resolve) => { resumeCheck = resolve; });
  await page.route('**/ops/op-1',async (route) => { await plan; await route.continue(); });
  await page.route('**/verify',async (route) => { await check; await route.continue(); });
  await page.locator('#play').click();
  try {
    await page.locator('#param-rpm').fill('9000');
    await page.locator('#param-rpm').press('Enter');
    await page.locator('#play:disabled').waitFor();
    assert.match(await page.locator('#stock-caption').textContent(),/from before your change/i);
    assert.deepEqual(await page.evaluate(() => {
      const {s,viewport:{layers,volumeMesh}} = window.workbench;
      const material = volumeMesh.material;
      const {r,g,b} = layers.Toolpaths.children[0].material.color;
      return [s.playing,layers.Part.visible,layers.Volume.visible,layers.Fixtures.visible,layers.Toolpaths.visible,
        layers.Rapids.visible,layers.Tool.visible,material.uniforms.stockOpacity.value < 1,material.depthWrite,r === g && g === b];
    }),[false,true,true,true,true,true,false,true,false,true]);
    resumePlan();
    await page.waitForFunction(() => {
      const {s,viewport:{layers}} = window.workbench;
      return s.job.rev === 2 && !s.verified && layers.Toolpaths.visible && layers.Toolpaths.children.length &&
        !layers.Volume.visible && layers.Part.visible && layers.Fixtures.visible && layers.Rapids.visible;
    });
    assert.equal(await pathColor(),current);
    assert.equal(await page.locator('#play').isDisabled(),true);
    assert.match(await page.locator('#dock').innerText(),/Checking/);
  } finally {
    resumePlan();
    resumeCheck();
  }
  await page.locator('#play:enabled').waitFor();
  await page.waitForFunction(() => {
    const {volumeMesh,layers} = window.workbench.viewport;
    return layers.Volume.visible && volumeMesh.material.uniforms.stockOpacity.value === 1 && volumeMesh.material.depthWrite;
  });
  assert.equal(await stockTime(page),0);
  assert.equal(await page.evaluate(() => window.workbench.viewport.layers.Tool.visible),false);
}

await withWorkbench(async ({browser,url}) => {
  const context = await browser.newContext({viewport:{width:1360,height:900}});
  try {
    const created = await context.request.post(new URL('/api/jobs',url).href,{data:{sample:'bracket',simFixture:'pocket'}});
    assert.equal(created.status(),202);
    const {jobId} = await created.json();
    for (const noVolume of [false,true]) {
      const page = await context.newPage();
      await openFixture(page,url,jobId,noVolume);
      if (!noVolume) await checkSelection(page);
      await checkPicking(page,noVolume);
      if (!noVolume) await checkApply(page);
      await page.close();
    }
    console.log('Selection playback, stock picking and no-volume fallback passed');
  } finally {
    await context.close();
  }
});
