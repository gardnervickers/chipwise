import assert from 'node:assert/strict';
import { snapTab } from '../tabs.js';

export async function checkLiveTabs(context,url) {
  const page = await context.newPage();
  try {
    const created = await page.request.post(new URL('/api/jobs',url).href,{data:{sample:'bracket'}});
    assert.equal(created.status(),202);
    const {jobId} = await created.json();
    await page.addInitScript((jobId) => {
      sessionStorage.setItem('chipwise.cam.open-job.v1',JSON.stringify({jobId,step:'paths'}));
    },jobId);
    await page.goto(url);
    await page.locator('#step-paths[aria-current="step"]').waitFor();
    const path = new URL(`/api/jobs/${jobId}`,url).href;
    const snapshot = await (await page.request.get(path)).json();
    const op = snapshot.setups.flatMap(({ops}) => ops).find(({kind}) => kind === 'contour');
    assert.ok(op?.tabContour?.loops.length,'Outside profile has native contour geometry');
    await page.locator(`[id="tree-${op.id}"]`).click();
    await page.locator('#inspector .op-more > summary').click();
    let releaseTabs;
    const gate = new Promise((resolve) => { releaseTabs = resolve; });
    const pattern = '**/api/jobs/*/ops/*';
    await page.route(pattern,async (route) => { await gate; await route.continue(); });
    try {
      await page.getByRole('checkbox',{name:'Holding tabs',exact:true}).check();
      for (const id of ['tabCount','tabWidth','tabHeight','tabPlacement']) {
        assert.ok(await page.locator(`#param-${id}`).isVisible(),`${id} appears before the server can replan`);
      }
      assert.equal(JSON.parse(await page.locator('#scene').getAttribute('data-tab-preview')).length,4);
    } finally {
      releaseTabs();
      await page.unroute(pattern);
    }
    await page.locator('#readiness[data-state=ready], #readiness[data-state=blocked]').waitFor();
    await page.locator('#param-tabPlacement').selectOption('typed');
    const stopping = page.locator('#readiness[data-state=ready], #readiness[data-state=blocked]');
    await stopping.waitFor();
    const isOpEdit = (request) => request.method() === 'PATCH' && request.url() === `${path}/ops/${op.id}`;
    const [add] = await Promise.all([
      page.waitForRequest(isOpEdit),
      page.getByRole('button',{name:'+ Typed position',exact:true}).click(),
    ]);
    const [point] = add.postDataJSON().params.tabPositions;
    assert.notDeepEqual(point,[0,0]);
    const snapped = snapTab(op.tabContour,point);
    assert.ok(Math.hypot(snapped[0]-point[0],snapped[1]-point[1]) < 1e-7);
    await stopping.waitFor();
    const markers = async () => page.locator('#scene').getAttribute('data-tab-preview');
    const before = await markers();
    const x = page.getByRole('spinbutton',{name:'Tab 1 X (mm)'});
    const typedX = point[0] < 50 ? 500 : -500;
    await x.fill(String(typedX));
    assert.notEqual(await markers(),before,'Typing moves the snapped viewport marker before committing');
    const [typed] = await Promise.all([page.waitForRequest(isOpEdit),x.press('Enter')]);
    const expected = snapTab(op.tabContour,[typedX,point[1]]);
    const [actual] = typed.postDataJSON().params.tabPositions;
    assert.ok(Math.hypot(actual[0]-expected[0],actual[1]-expected[1]) < .03);
    await stopping.waitFor();
    const {rev} = await (await page.request.get(path)).json();
    const progress = await page.evaluate(({jobId,rev}) => new Promise((resolve,reject) => {
      const stream = new EventSource(`/api/jobs/${jobId}/events`);
      const seen = [];
      const timer = setTimeout(() => {
        stream.close();
        reject(new Error('Timed out waiting for verification events'));
      },5000);
      stream.onmessage = ({data}) => {
        const event = JSON.parse(data);
        if (event.rev !== rev) return;
        seen.push(event);
        if (event.type === 'verify' && event.pct === 100) {
          clearTimeout(timer);
          stream.close();
          resolve(seen);
        }
      };
    }),{jobId,rev});
    assert.ok(progress.some((event) => event.type === 'plan-operation' && event.op === op.id && event.name === op.name));
    assert.ok(progress.some((event) => event.type === 'verify' && event.pct > 0 && event.pct < 100));
  } finally {
    await page.close();
  }
}
