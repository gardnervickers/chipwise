import { once } from 'node:events';
import { chromium } from 'playwright';
import { mockServer } from './mock-server.mjs';

export async function openWorkbench() {
  const native = Boolean(process.env.CHIPWISE_WEB_URL);
  const server = native ? null : mockServer();
  if (server) {
    server.listen(0,'127.0.0.1');
    await once(server,'listening');
  }
  const url = process.env.CHIPWISE_WEB_URL || `http://127.0.0.1:${server.address().port}/`;
  const cdp = process.env.CHIPWISE_CHROMIUM_CDP;
  const singleProcess = process.env.CHROMIUM_SINGLE_PROCESS === '1';
  const software = process.env.CHIPWISE_PLAYBACK_GPU === '0';
  const launch = {
    headless:true,executablePath:process.env.CHROMIUM_PATH,
    args:['--disable-crashpad-for-testing','--enable-unsafe-swiftshader',
      ...(singleProcess ? ['--single-process','--use-gl=angle','--use-angle=swiftshader-webgl','--disable-gpu-sandbox'] :
        software ? ['--use-angle=swiftshader'] :
        process.platform === 'darwin' ? ['--use-angle=metal','--enable-gpu'] : [])],
  };
  const closeServer = async () => {
    if (server) await new Promise((resolve) => server.close(resolve));
  };
  try {
    const browser = cdp ? await chromium.connectOverCDP(cdp) : await chromium.launch(launch);
    return {browser,url,native,async close() {
      try { await browser.close(); } finally { await closeServer(); }
    }};
  } catch (error) {
    await closeServer();
    throw error;
  }
}

export async function withWorkbench(run) {
  const workbench = await openWorkbench();
  try { await run(workbench); } finally { await workbench.close(); }
}

export function waitForSettledReadiness(page, options = {}) {
  return page.waitForFunction(async () => {
    const state = document.querySelector('#readiness')?.dataset.state;
    if (state === 'ready' || state === 'incomplete') return true;
    if (state !== 'blocked') return false;
    // A current blocker can appear before verification settles.
    const {jobId} = JSON.parse(sessionStorage.getItem('chipwise.cam.open-job.v1') || '{}');
    if (!jobId) return false;
    const response = await fetch('/api/jobs/' + encodeURIComponent(jobId));
    if (!response.ok) return false;
    const job = await response.json();
    return !job.planning && (job.programEmpty || job.verification?.current ||
      job.verification?.error || job.planRevision === null);
  },undefined,{polling:100,...options});
}

export async function viewportMenu(page,id) {
  const menu = page.locator('#view-'+id);
  if (!await menu.evaluate((details) => details.open)) await menu.locator('summary').click();
  return menu;
}
