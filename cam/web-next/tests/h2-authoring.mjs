import assert from 'node:assert/strict';

export async function checkH2Authoring(page) {
  const button = (name) => page.getByRole('button',{name,exact:true});
  const dialog = (name) => page.getByRole('dialog',{name,exact:true});

  await button('Tool library…').click();
  const library = dialog('Tool library');
  await library.getByText('Tool changer capacity · 12 pockets',{exact:true}).waitFor();
  const renumber = library.getByRole('button',{name:/^Renumber/}).first();
  await renumber.click();
  const pocket = dialog('Edit tool').getByRole('spinbutton',{name:'Pocket / T number'});
  assert.ok(Number(await pocket.inputValue()) > 12);
  assert.equal(await dialog('Edit tool').locator('#pocket-warning').isVisible(),true);
  await pocket.fill('1');
  assert.equal(await dialog('Edit tool').locator('#pocket-warning').isVisible(),false);
  await dialog('Edit tool').getByRole('checkbox',{name:/Swap numbers .*\(T1\)/}).waitFor();
  await button('Cancel').click();

  await button('Tool library…').click();
  await library.getByRole('button',{name:'Add tool…',exact:true}).click();
  const tool = dialog('Add tool');
  for (const label of ['Diameter','Flute length','Overall length','Holder diameter','Holder length']) {
    assert.equal(await tool.getByRole('spinbutton',{name:`${label} (mm)`,exact:true}).isVisible(),true);
  }
  await tool.getByRole('combobox',{name:'Cutter type'}).selectOption('bull_mill');
  await tool.getByRole('spinbutton',{name:'Corner radius (mm)'}).waitFor();
  await button('Cancel').click();

  await button('Tool library…').click();
  await dialog('Tool library').locator('[data-action="edit-tool"]').first().click();
  const edit = dialog('Edit tool');
  const name = await edit.getByRole('textbox',{name:'Tool name'}).inputValue();
  assert.ok(name);
  assert.ok(Number(await edit.getByRole('spinbutton',{name:'Diameter (mm)',exact:true}).inputValue()) > 0);
  await button('Cancel').click();

  await button('Tool library…').click();
  await dialog('Tool library').locator('[data-action="duplicate-tool"]').first().click();
  assert.equal(await dialog('Duplicate tool').getByRole('textbox',{name:'Tool name'}).inputValue(),`${name} copy`);
  await button('Cancel').click();

  await button('+ Add operation…').first().click();
  const deburr = dialog('Add operation').getByRole('group',{name:'Chamfer / deburr'});
  for (const name of ['All outer top edges','All hole edges','Outer top and hole edges']) {
    assert.equal(await deburr.getByRole('button',{name,exact:true}).isVisible(),true);
  }
  assert.equal(await deburr.getByRole('checkbox',{name:'Suggest deburr chamfers on all edges'}).isVisible(),true);
  await deburr.getByRole('button',{name:'Pick edges…',exact:true}).click();
  const targets = dialog('Pick targets for Chamfer / deburr');
  const edge = targets.getByRole('checkbox',{name:/Hole Ø.*edge @Z/}).first();
  await edge.check();
  if (await targets.getByRole('button',{name:'Pick in 3D…'}).isEnabled()) {
    await targets.getByRole('button',{name:'Pick in 3D…'}).click();
    await page.locator('#scene.geometry-picking').waitFor();
    assert.match(await page.locator('.ctxbar [role="status"]').textContent(),/Pick edges · 1 selected/);
    await button('Checklist…').click();
    assert.equal(await edge.isChecked(),true);
  }
  await targets.getByRole('button',{name:'Cancel',exact:true}).click();
}
