import assert from 'node:assert/strict';
import test from 'node:test';
import { withBlankJob, withImportedJob } from './blank.mjs';
import { applyPreview, jobWhen, previewStarted } from './preview.mjs';

const url = process.env.CHIPWISE_WB_URL;
const enabled = {skip:!url && 'set CHIPWISE_WB_URL', timeout:90000};

test('typed shop inventory, independent job copy and guarded deletes',enabled,
  () => withImportedJob('../../../fixtures/step-units/cube-mm.step', async ({page,jobId,job}) => {
    const errors=[];
    const shots=process.env.CHIPWISE_TOOL_SCREENSHOTS;
    const capture=async name => { if(shots) await page.screenshot({path:shots+'/'+name+'.png'}); };
    page.on('pageerror',error => errors.push(error.message));
    const suffix=jobId.slice(0,8);
    const head='Depositor '+suffix, cutter='Cutter '+suffix;
    const shop=page.getByRole('dialog',{name:'Shop',exact:true});
    const main=shop.locator('.tl-main');
    const button=name => main.getByRole('button',{name,exact:true});
    const input=name => main.getByLabel(name,{exact:true});
    const row=name => shop.getByRole('option',{name:new RegExp(name)});
    const select=async name => {
      await row(name).first().click();
      await main.getByRole('heading',{name,exact:true}).waitFor();
    };
    const read=async () => (await (await page.request.get(new URL('/api/shop',url).href)).json()).tools;
    async function open() {
      await page.getByRole('button',{name:'Shop',exact:true}).click();
      await shop.getByRole('tab',{name:/Tools/}).click();
    }
    async function create(kind) {
      await shop.getByRole('button',{name:'New tool',exact:true}).click();
      await main.getByRole('button',{name:new RegExp('^'+kind)}).click();
    }
    async function save(name) {
      await button('Save tool').click();
      await main.getByRole('heading',{name,exact:true}).waitFor();
    }
    async function remove() {
      await button('Delete tool').click();
      await button('Delete from shop').click();
      await button('Delete from shop').waitFor({state:'detached'});
    }
    await page.goto(`${url}#job=${jobId}`);
    const before=await (await page.request.get(job)).json();
    await open();
    await shop.getByRole('button',{name:'New tool',exact:true}).click();
    assert.equal(await main.getByRole('button',{name:/Custom form mill/}).isDisabled(),true);
    await capture('tool-types');
    await main.getByRole('button',{name:/Laser powder/}).click();
    assert.equal(await button('Save tool').isDisabled(),true);
    await capture('tool-editor');
    await main.getByRole('button',{name:/Go to required input, Nozzle diameter/}).click();
    assert.ok(await input('Nozzle diameter').evaluate(el => el===document.activeElement));
    await input('Name').fill(head);
    await input('Folder').fill('Depositing '+suffix);
    await input('Spot diameter').fill('2.35');
    await input('Nozzle diameter').fill('6');
    await input('Standoff').fill('10');
    await input('Powder flow').fill('12');
    await input('Power').fill('450');
    await button('Add preset').click();
    await input('Preset name').fill('Alternate');
    await input('Power').nth(1).fill('470');
    await save(head);
    assert.equal(await button('Add to this job').count(),0);
    const first=(await read()).find(r=>r.name===head);
    assert.equal(first.type,'laser_powder');
    assert.equal(first.presets[0].values.power,470);
    assert.equal(first.recipe.power,450);
    assert.equal(first.projection,undefined);
    await button('Duplicate').click();
    await input('Name').fill('Copy '+suffix);
    await save('Copy '+suffix);
    await remove();
    await page.reload();
    await open();
    await shop.getByLabel('Library folder').selectOption({label:'Depositing '+suffix});
    await select(head);
    await button('Edit tool').click();
    assert.equal(await input('Power').nth(1).inputValue(),'470');
    await input('Power').first().fill('490');
    await save(head);
    const second=(await read()).find(r=>r.name===head);
    assert.deepEqual(second.presets,first.presets);
    assert.equal(second.recipe.power,490);
    const stale=await page.request.delete(new URL('/api/shop/tools/'+first.id+'?version='+first.version,url).href);
    assert.equal(stale.status(),409);
    await remove();

    await create('Flat end mill');
    for (const [label,value] of Object.entries({Name:cutter,Diameter:6,Flutes:3,'Flute length':12,
      'Shank diameter':6,Stickout:20,'Overall length':45,'Holder diameter':19,'Holder length':30,
      Spindle:6250,Cutting:525})) await input(label).fill(String(value));
    await save(cutter);
    await capture('tool-library');
    const record=(await read()).find(r=>r.name===cutter);
    assert.equal(record.projection.recipe.feed,525);
    assert.equal((await (await page.request.get(job)).json()).rev,before.rev);
    await button('Add to this job').click();
    const result=await jobWhen(page,url,jobId,s=>s.toolLibrary?.some(t=>t.shopToolId===record.id),50);
    const copy=result.toolLibrary.find(t=>t.shopToolId===record.id);
    assert.notEqual(copy.id,record.id);
    assert.equal(copy.recipe.rpm,6250);
    await shop.getByLabel('Library folder').selectOption('mine');
    await select(cutter);
    await remove();
    const preserved=await (await page.request.get(job)).json();
    assert.equal(preserved.rev,result.rev);
    assert.equal(preserved.toolLibrary.find(t=>t.id===copy.id).recipe.feed,525);
    assert.deepEqual(errors,[]);
  }));

test('the operation drawer assigns one compatible snapshot in a preview',enabled,
  () => withBlankJob('../../../fixtures/step-units/cube-mm.step',async ({page,jobId,edit}) => {
    await page.goto('about:blank');
    const key='drawer-'+jobId.slice(0,8);
    const path=new URL('/api/shop/tools/'+key,url).href;
    const created=await page.request.post(path,{data:{
      name:key,type:'end_mill',diameter:6,flute_length:15,flutes:3,stickout:21,shank_diameter:6,
      holder_diameter:16,holder_length:30,overall_length:50,recipe:{feed:510},
    }});
    assert.ok(created.ok(),await created.text());
    const saved=(await created.json()).tools.find(r=>r.id===key);
    await edit([{action:'add',body:{kind:'facing',setup:'top',name:'Facing shelf',toolId:'em6'}}]);
    const original=await jobWhen(page,url,jobId,j=>j.setups[0].ops.length===1);
    await page.goto(`${url}#job=${jobId}`);
    await page.getByRole('button',{name:/Facing shelf/}).dblclick();
    await page.locator('.toolpick').click();
    const drawer=page.getByRole('dialog',{name:'Tool library'});
    await drawer.getByLabel('Search tools').fill(key);
    await drawer.getByRole('option',{name:new RegExp(key)}).click();
    await drawer.getByRole('button',{name:'Add and use '+key,exact:true}).click();
    const preview=await previewStarted(page);
    await drawer.waitFor({state:'hidden'});
    const current=await jobWhen(page,url,preview.jobId,j=>j.toolLibrary.some(t=>t.shopToolId===key),50);
    const local=current.toolLibrary.find(t=>t.shopToolId===key);
    assert.equal(current.setups[0].ops[0].toolId,local.id);
    assert.equal(local.recipe.feed,510);
    const base=await jobWhen(page,url,jobId);
    assert.equal(base.rev,original.rev);
    assert.equal(base.toolLibrary.some(t=>t.shopToolId===key),false);
    const applied=await applyPreview(page,url,preview);
    assert.equal(applied.setups[0].ops[0].toolId,local.id);
    const removed=await page.request.delete(path+'?version='+saved.version);
    assert.equal(removed.status(),200);
  }));
