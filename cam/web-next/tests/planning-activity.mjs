import assert from 'node:assert/strict';
import { withWorkbench } from './browser.mjs';

await withWorkbench(async ({browser,url,native}) => {
  assert.equal(native,false,'Planning activity fixtures run on the mock server.');
  const page = await browser.newPage();
  await page.goto(url);
  await page.getByRole('button',{name:'Try a sample: Bracket'}).click();
  await page.locator('#step-paths[aria-current="step"]').waitFor();
  const first = page.locator('#tree-op-1');
  const second = page.locator('#tree-op-2');
  const marker = '.op-replanned';
  await first.locator(marker).waitFor();
  await second.locator(marker).waitFor();
  assert.equal(await first.locator(marker).getAttribute('title'),'Replanned in 12.4 ms');
  assert.equal(await first.getAttribute('aria-description'),'Replanned in 12.4 ms');

  await second.click();
  const feed = page.locator('#param-feed');
  await feed.fill('1600');
  await Promise.all([
    page.waitForResponse(response => response.request().method() === 'PATCH' &&
      new URL(response.url()).pathname.endsWith('/ops/op-2')),
    feed.press('Enter'),
  ]);
  await page.waitForFunction(() => {
    const markers = document.querySelectorAll('.op-replanned');
    return markers.length === 1 && markers[0].closest('button')?.id === 'tree-op-2';
  });
  assert.equal(await first.locator(marker).count(),0);
  assert.equal(await second.locator(marker).getAttribute('title'),'Replanned in 12.4 ms');
  await page.close();
});

console.log('Workbench planning activity passed');
