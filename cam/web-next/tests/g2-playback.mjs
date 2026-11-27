import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';

export async function checkPlaybackEnd(page) {
  const details = page.locator('#playback-details');
  if (!await details.evaluate((element) => element.open)) await details.locator('summary').click();
  const finish = details.getByRole('button',{name:'Finish detail',exact:true});
  await finish.click();
  assert.equal(await finish.getAttribute('aria-pressed'),'true');
  await details.getByText(/sampled stock removal/i).waitFor();

  const scrubber = page.getByRole('slider',{name:'Program position'});
  await scrubber.press('End');
  await page.waitForFunction(() => {
    const slider = document.querySelector('#program-position');
    const move = document.querySelector('#move-number');
    return slider.valueAsNumber === Number(slider.max) && move.value === move.max;
  });
  await page.waitForFunction(() => {
    const [current,end] = document.querySelector('#now-at dd').textContent.split(' / ');
    return current === end && document.querySelector('#stock-seek-state').hidden;
  },null,{timeout:45_000});
  await scrubber.press('Home');
  await page.waitForFunction(() => document.querySelector('#program-position').valueAsNumber === 0);
  await finish.click();
  assert.equal(await finish.getAttribute('aria-pressed'),'false');
}

export async function checkVerifiedStockLegend(page) {
  const {jobId} = await page.evaluate(() => JSON.parse(sessionStorage.getItem('chipwise.cam.open-job.v1')));
  const response = await page.request.get(new URL(`/api/jobs/${encodeURIComponent(jobId)}/verify`,page.url()).href);
  assert.ok(response.ok());
  const {deviationTolerance} = await response.json();
  assert.ok(deviationTolerance > 0,'the server reports the deviation mesh tolerance');
  const legend = page.getByRole('list',{name:'Verified stock colours'});
  await legend.waitFor();
  assert.deepEqual(await legend.getByRole('listitem').allTextContents(),[
    `Stock remaining within ±${deviationTolerance} mm`,
    `Leftover above +${deviationTolerance} mm`,
    `Gouge below −${deviationTolerance} mm`,
  ]);
  await page.getByRole('slider',{name:'Program position'}).press('Home');
  await legend.waitFor({state:'hidden'});
  await page.getByRole('button',{name:'Show verified stock',exact:true}).click();
  await legend.waitFor();
}

export async function checkSetupSheetHtml(page, mock = false) {
  const [file] = await Promise.all([
    page.waitForEvent('download'),
    page.getByRole('link',{name:'Download setup sheet (HTML)',exact:true}).click(),
  ]);
  assert.equal(file.suggestedFilename(),'bracket-setup-sheet.html');
  assert.equal(await file.failure(),null);
  const html = await readFile(await file.path(),'utf8');
  assert.match(html,/<!doctype html>/i);
  assert.match(html,mock ? /mock setup sheet/i : /bracket/i);
}
