// Edit the limits of an unsplit eccentric STEP face. Read the proposal
// independently from the saved document, then reopen that document.
import assert from 'node:assert/strict';
import { writeFile } from 'node:fs/promises';
import test from 'node:test';
import { withBlankJob } from './blank.mjs';
import { applyPreview, assertBaseUntouched, discardPreview, documentOf, expectOk, jobWhen, previewStarted } from './preview.mjs';

const url = process.env.CHIPWISE_WB_URL;

test('Rotary finish keeps directed contact angles through discard and reopen', {
  skip:!url && 'set CHIPWISE_WB_URL', timeout:120000,
}, async () => {
  await withBlankJob('../../../fixtures/coupons/rot-eccentric.step', async ({page, jobId, edit}) => {
    page.setDefaultTimeout(12000);
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    const op = job => job.setups[0]?.ops?.[0];
    try {
      await edit([
        {action:'settings',body:{machine:{profileId:'xyza-table'},workholding:'none',
          stock:{mode:'cylinder',axis:'x',diameter:12.4,ends:0.5}}},
        {action:'setupEdit',target:'top',body:{threeAxis:false,fixture:'none',rotaryAxis:{point:[0,0,0],direction:[1,0,0]},origin:{custom:[0,0,0]}}},
        {action:'add',body:{kind:'rotary_finish',setup:'top',toolId:'bm3',name:'Eccentric land',
          targets:{faces:['face-3']},params:{bandStart:5,bandEnd:-5,stepover:0.4,linking:'zigzag'}}},
      ]);
      const base = await jobWhen(page,url,jobId,j => op(j)?.name === 'Eccentric land',120);
      const original = await documentOf(page,url,jobId);
      assert.equal(base.setups[0].threeAxis,false);
      assert.deepEqual(op(base).targets.faces,['face-3']);
      const editor = page.locator('.op-editor');
      const field = name => editor.getByLabel(name,{exact:true});
      const open = async () => {
        await page.getByRole('button',{name:/Eccentric land/}).dblclick();
        await editor.getByRole('tab',{name:'Passes',exact:true}).click();
      };
      const enter = async (name,value) => {
        await field(name).fill(String(value));
        await field(name).press('Enter');
      };
      const author = async () => {
        await page.reload();
        await open();
        assert.equal(await field('Start angle').count(),0);
        await field('Extent').selectOption('sector');
        await enter('Start angle',350);
        await enter('End angle',10);
        const preview = await previewStarted(page);
        const proposal = op(await jobWhen(page,url,preview.jobId,j =>
          op(j)?.params.sectorStart?.value === 350 && op(j)?.params.sectorEnd?.value === 10,100));
        assert.equal(proposal.status,'generated',proposal.reason);
        assert.equal(proposal.params.rotaryExtent.value,'sector');
        return preview;
      };
      const initial = await author();
      await assertBaseUntouched(page,url,initial,original);
      await discardPreview(page,url,initial);
      assert.deepEqual(await documentOf(page,url,jobId),original);

      const preview = await author();
      await enter('End angle',-10);
      const refused = op(await jobWhen(page,url,preview.jobId,j => op(j)?.params.sectorEnd?.value === -10,60));
      assert.notEqual(refused.status,'generated');
      assert.match(refused.reason,/coincide/i);
      await field('Sector direction').selectOption('decreasing');
      await enter('Start angle',10);
      const corrected = op(await jobWhen(page,url,preview.jobId,j =>
        op(j)?.params.sectorStart?.value === 10 && op(j)?.params.sectorSense?.value === 'decreasing',100));
      assert.equal(corrected.status,'generated',corrected.reason);
      await applyPreview(page,url,preview);
      const saved = await documentOf(page,url,jobId);
      const params = saved.ops[op(base).id].params;
      assert.deepEqual([params.rotaryExtent,params.sectorStart,params.sectorEnd,params.sectorSense],
        ['sector',10,-10,'decreasing']);
      const copy = await (await expectOk(await page.request.post(new URL('/api/jobs',url).href,{data:{saved}}))).json();
      const reopened = op(await jobWhen(page,url,copy.jobId,j => op(j)?.params.sectorSense?.value === 'decreasing',100));
      assert.equal(reopened.status,'generated',reopened.reason);
      assert.deepEqual(reopened.targets.faces,op(base).targets.faces);
      await page.goto('about:blank');
      await page.goto(new URL('/#job='+copy.jobId,url).href);
      await open();
      assert.equal(await field('Extent').inputValue(),'sector');
      assert.equal(Number(await field('Start angle').inputValue()),10);
      assert.equal(Number(await field('End angle').inputValue()),-10);
      assert.equal(await field('Sector direction').inputValue(),'decreasing');
      if (process.env.CHIPWISE_SECTOR_CAPTURE) {
        await page.screenshot({path:process.env.CHIPWISE_SECTOR_CAPTURE+'.png'});
        await writeFile(process.env.CHIPWISE_SECTOR_CAPTURE+'.chipwise',JSON.stringify(saved));
      }
      await field('Extent').selectOption('full_turn');
      await field('End angle').waitFor({state:'hidden'});
      await discardPreview(page,url,await previewStarted(page));
      assert.deepEqual(errors,[]);
    } catch (error) {
      console.log((await page.locator('body').innerText()).slice(-2100));
      throw error;
    }
  });
});
