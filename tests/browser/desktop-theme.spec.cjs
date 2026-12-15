'use strict';
const {test,expect}=require('@playwright/test');
const {openOverview}=require('./desktop-renderer.cjs');
test('desktop shell follows system colors without losing settings, controls or readable shared dialogs',async({page,browserName},info)=>{
  const verify=await openOverview(page,browserName);
  await page.locator('[data-tab=accounts]').click();
  await page.evaluate(()=>{
    window.originalMain=document.querySelector('main');document.getElementById('webhook-name').value='unsaved-theme-draft';
    const probe=document.createElement('article');probe.id='theme-probe';probe.innerHTML='<p class="account-muted">Shared account text</p><button>Action</button><button class="primary">Primary</button><input value="Editable"><input disabled value="Disabled"><select><option>Option</option></select><pre>Runtime log</pre><div class="error">Failure detail</div><div class="feedback">Saved feedback</div>';
    const clients=document.createElement('section');
    clients.className='ui-scope';
    clients.innerHTML=`<ul class="client-list ui-card squircle">
      <li class="client-row"><span class="client-row-status is-jade">Ready</span></li>
      <li class="client-row"><span class="client-row-status is-amber">Waiting</span></li>
      <li class="client-row"><span class="client-row-status is-error">Failed</span></li>
    </ul>`;
    probe.append(clients);
    document.getElementById('clients-page').prepend(probe);
    const dialog=document.createElement('dialog');dialog.className='account-reset-dialog';dialog.id='theme-dialog';dialog.innerHTML='<h2>Account settings</h2><p class="account-muted">Confirm the selected account.</p><button>Cancel</button>';document.body.append(dialog);
  });
  const light=await page.locator('html').evaluate(node=>getComputedStyle(node).backgroundColor);
  await page.emulateMedia({colorScheme:'dark'});
  await expect.poll(()=>page.locator('html').evaluate(node=>getComputedStyle(node).colorScheme)).toBe('dark');
  expect(await page.locator('html').evaluate(node=>getComputedStyle(node).backgroundColor)).not.toBe(light);
  await expect(page.locator('#theme-probe .client-row-status')).toHaveCount(3);
  await page.locator('#theme-probe .ui-card').evaluate(card=>Promise.all(card.getAnimations().map(animation=>animation.finished)));
  const checks=await page.locator('#theme-probe').evaluate(probe=>{
    const luminance=color=>{const c=color.match(/[\d.]+/g).slice(0,3).map(Number).map(n=>n/255).map(n=>n<=.04045?n/12.92:((n+.055)/1.055)**2.4);return .2126*c[0]+.7152*c[1]+.0722*c[2];};
    return [...probe.querySelectorAll('p,button,input,select,pre,.error,.feedback,.client-row-status')].map(node=>{
      let background=node;while(getComputedStyle(background).backgroundColor==='rgba(0, 0, 0, 0)')background=background.parentElement;
      const a=luminance(getComputedStyle(node).color),b=luminance(getComputedStyle(background).backgroundColor);
      return {tag:node.tagName,classes:node.className,contrast:(Math.max(a,b)+.05)/(Math.min(a,b)+.05)};
    });
  });
  for(const check of checks)expect(check.contrast,JSON.stringify(check)).toBeGreaterThanOrEqual(4.5);
  await expect(page.locator('#webhook-name')).toHaveValue('unsaved-theme-draft');
  expect(await page.evaluate(()=>originalMain===document.querySelector('main'))).toBe(true);
  await page.screenshot({path:info.outputPath('desktop-dark.png')});
  await page.evaluate(()=>document.getElementById('theme-dialog').showModal());
  await expect(page.locator('#theme-dialog')).toBeVisible();
  expect(await page.locator('#theme-dialog').evaluate(node=>getComputedStyle(node).backgroundColor)).toBe('rgb(34, 39, 49)');
  await page.screenshot({path:info.outputPath('desktop-dialog-dark.png')});
  await page.emulateMedia({colorScheme:'light'});
  await expect.poll(()=>page.locator('html').evaluate(node=>getComputedStyle(node).colorScheme)).toBe('light');
  await expect(page.locator('#webhook-name')).toHaveValue('unsaved-theme-draft');
  await expect(page.locator('#theme-dialog')).toBeVisible();
  await verify();
});


test('credential migration notice stays readable and the action remains reachable at narrow widths',async({page,browserName},info)=>{
  const verify=await openOverview(page,browserName);
  await page.locator('[data-tab=network]').click();
  await page.evaluate(()=>{
    overviewFixture.snapshot.credentialMigrations=['fixture'];
    overviewFixture.push();
  });
  for(const language of ['zh','en'])for(const theme of ['light','dark']){
    await page.locator('[data-set-language='+language+']').click();
    await page.emulateMedia({colorScheme:theme});
    await expect(page.locator('html')).toHaveCSS('color-scheme',theme);
    await expect(page.locator('#migrate-all-credentials')).toBeVisible();
    await expect(page.locator('#migrate-all-credentials')).toBeEnabled();
    const layout=await page.locator('#credential-migration').evaluate(notice=>{
      const button=notice.querySelector('button').getBoundingClientRect(),box=notice.getBoundingClientRect();
      return {overflow:notice.scrollWidth>notice.clientWidth,buttonInside:button.left>=box.left&&button.right<=box.right&&button.bottom<=box.bottom};
    });
    expect(layout).toEqual({overflow:false,buttonInside:true});
    await page.screenshot({path:info.outputPath('migration-'+language+'-'+theme+'.png')});
  }
  await verify();
});

test('desktop selection controls keep focus and keyboard operation without an outer frame',async({page,browserName},info)=>{
  const verify=await openOverview(page,browserName);
  await page.evaluate(()=>{
    const area=document.createElement('section');area.className='network-page';area.id='choice-probe';
    area.innerHTML='<select aria-label="Choice"><option value="a">Option A</option><option value="b">Option B</option></select><button type="button" aria-haspopup="dialog">Choose connection</button><dialog><button type="button">Confirm choice</button></dialog>';
    document.querySelector('main').prepend(area);const trigger=area.querySelector('button'),dialog=area.querySelector('dialog');
    trigger.onclick=()=>dialog.showModal();dialog.querySelector('button').onclick=()=>dialog.close();
  });
  for(const theme of ['light','dark']){
    await page.emulateMedia({colorScheme:theme});const select=page.locator('#choice-probe select'),trigger=page.locator('#choice-probe>button');
    await select.focus();await page.keyboard.press('ArrowDown');await expect(select).toBeFocused();
    expect(await select.evaluate(node=>getComputedStyle(node).outlineStyle)).toBe('none');expect(await select.evaluate(node=>getComputedStyle(node).boxShadow)).toBe('none');
    await page.keyboard.press(process.platform==='darwin'&&info.project.name.startsWith('webkit')?'Alt+Tab':'Tab');await expect(trigger).toBeFocused();await page.keyboard.press('Enter');await expect(page.locator('#choice-probe dialog')).toBeVisible();
    await page.keyboard.press('Enter');await expect(trigger).toBeFocused();expect(await trigger.evaluate(node=>getComputedStyle(node).outlineStyle)).toBe('none');
    await page.keyboard.press('Enter');await page.keyboard.press('Escape');await expect(trigger).toBeFocused();
  }
  await verify();
});
