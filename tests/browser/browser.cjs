const assert = require('node:assert/strict');
const path = require('node:path');
const { randomUUID } = require('node:crypto');
const { readFile } = require('node:fs/promises');
const { themeScreens } = require('./browser-theme.cjs');

async function assertLayout(page, width, height, containers, targets = '') {
  await page.setViewportSize({width,height});
  const problems = await page.evaluate(({containers,targets}) => {
    const failures = [];
    const root = document.documentElement;
    if (root.scrollWidth > innerWidth) failures.push(`document width ${root.scrollWidth}`);
    for (const el of document.querySelectorAll(containers)) {
      if (el.scrollWidth > el.clientWidth + 1) failures.push(`${el.className || el.id} scrolls sideways (${el.scrollWidth}/${el.clientWidth})`);
    }
    if (targets) for (const el of document.querySelectorAll(targets)) {
      const r = el.getBoundingClientRect();
      if (!r.height) continue;
      if (r.width < 43.9 || r.height < 43.9) failures.push(`${el.textContent || el.id} target ${r.width}×${r.height}`);
      if (r.left < 0 || r.right > innerWidth + 1) failures.push(`${el.textContent || el.id} leaves the screen`);
    }
    return failures;
  }, {containers,targets});
  assert.deepEqual(problems, [], `${width}×${height} (${containers}): ${problems.join('; ')}`);
}

async function assertGlobalPane(page,label) {
  const path = page.getByRole('navigation',{name:'Breadcrumb'});
  await path.getByText(label,{exact:true}).waitFor();
  assert.equal(await path.locator('.workspace-crumbs').innerText(),label);
  assert.equal(await page.locator('#workspace > .sidebar').count(),0);
  const settings = page.locator('.command-bar').getByRole('link',{name:'Settings',exact:true});
  assert.equal(await page.getByRole('link',{name:'Settings',exact:true}).count(),1);
  assert.equal(await settings.getAttribute('aria-current'),label === 'Settings' ? 'page' : null);
  const bounds = await page.locator('#workspace > .pane').evaluate(el => {
    const rail = document.querySelector('#workspace > .workspace-rail').getBoundingClientRect();
    const panel = el.getBoundingClientRect();
    const gear = document.querySelector('.command-settings').getBoundingClientRect();
    return {left:panel.left,right:panel.right,top:panel.top,railBottom:rail.bottom,width:innerWidth,gearEnd:gear.right};
  });
  assert(Math.abs(bounds.left)<=1 && Math.abs(bounds.top-bounds.railBottom)<=1 && Math.abs(bounds.right-bounds.width)<=1 && bounds.width-bounds.gearEnd<=36,JSON.stringify(bounds));
}

function editorText(editor) {
  return editor.evaluate(el => el.textContent ? el.innerText : '');
}

async function editorPaste(editor, text) {
  await editor.clear();
  await editor.evaluate((el, text) => {
    el.focus();
    const clipboardData = new DataTransfer();
    clipboardData.setData('text/plain', text);
    el.dispatchEvent(new ClipboardEvent('paste', {bubbles:true, cancelable:true, clipboardData}));
  }, text);
}

async function exerciseChromiumComposition(editor, cdp, menu) {
  await editor.focus();
  const events = await editor.evaluateHandle(el => {
    const events = [];
    for (const type of ['compositionstart', 'keydown', 'compositionend']) {
      el.addEventListener(type, event => {
        events.push([type, event.isTrusted, type === 'keydown' ? event.isComposing : event.data]);
      }, {once:true});
    }
    return events;
  });
  try {
    await cdp.send('Input.imeSetComposition', {text:'/',selectionStart:1,selectionEnd:1});
    await editor.press('Enter');
    assert.equal(await menu.count(), 0, 'IME Enter must not select or submit');
    assert.equal(await editorText(editor), '/', 'IME Enter must not insert a paragraph');
    await cdp.send('Input.imeSetComposition', {text:'中文',selectionStart:2,selectionEnd:2});
    await cdp.send('Input.insertText', {text:'中文'});
    const observed = await events.jsonValue();
    assert.deepEqual(observed.slice(0, 2), [['compositionstart',true,''],['keydown',true,true]]);
    // CDP commits the text in Chromium; Chromium need not mark the end event trusted.
    assert.equal(observed[2]?.[0], 'compositionend');
    assert.equal(observed[2]?.[2], '中文');
  } finally {
    await events.dispose();
  }
  assert.equal(await editorText(editor), '中文');
  assert.equal(await menu.count(), 0);
}

async function pressAfterCompositionEnd(editor, boundary) {
  // Exercise event ordering in Chromium; this is not a native Safari IME.
  await editor.evaluate((el, boundary) => {
    el.dispatchEvent(new CompositionEvent('compositionstart', {bubbles:true}));
    el.dispatchEvent(new CompositionEvent('compositionend', {bubbles:true}));
    const enter = () => new KeyboardEvent('keydown', {key:'Enter', ctrlKey:boundary === 'Control', bubbles:true, cancelable:true});
    if (boundary === 'confirm') {
      let submitted = false;
      const onSubmit = () => { submitted = true; };
      const form = el.closest('form');
      form.addEventListener('submit', onSubmit);
      try {
        const before = el.innerHTML;
        if (el.dispatchEvent(enter())) throw new Error('Confirming Enter was not prevented');
        if (submitted || el.innerHTML !== before) throw new Error('Confirming Enter submitted or changed the draft');
      } finally {
        form.removeEventListener('submit', onSubmit);
      }
    } else if (boundary === 'pointerup') {
      el.dispatchEvent(new PointerEvent('pointerup', {bubbles:true}));
    } else if (boundary === 'keyup') {
      el.dispatchEvent(new KeyboardEvent('keyup', {key:'Enter', bubbles:true}));
    } else if (boundary === 'blur') {
      el.blur();
      el.focus();
    }
    el.dispatchEvent(enter());
  }, boundary);
}

async function exerciseSlashMenu(page, form, mobile, { post, pages }, hash) {
  const editor = form.getByRole('textbox');
  const menu = form.getByRole('listbox', {name:'Gateway suggestions'});
  const status = menu.getByRole('option', {name:'/status',exact:true});
  const skill = menu.getByRole('option', {name:'/sandbox-skill',exact:true});
  const snapshot = () => hash ? pages({type:'history', chat:hash.slice(1)}) : pages({type:'threads', include_archived:true});
  const before = await snapshot();
  await post('slash-catalog', {catalog:{commands:mobile ? ['status', 'stop'] : ['status', 'stop', 'sync'], skills:mobile ? ['sandbox-skill'] : ['sandbox-skill', 'sandbox-skill-extension']}});
  const cdp = await page.context().newCDPSession(page);
  try {
    if (mobile) {
      await page.setViewportSize({width:375,height:760});
      await cdp.send('Emulation.setTouchEmulationEnabled', {enabled:true});
    }
    await form.locator('[role=textbox][contenteditable=true]').waitFor();
    await editor.pressSequentially('/');
    await status.waitFor();
    assert.equal(await menu.getByRole('option', {name:/^\/(approve|deny)$/}).count(), 0);
    await editor.pressSequentially('s');
    assert.equal(await menu.getByRole('group', {name:'Commands'}).getByRole('option').count(), mobile ? 2 : 3);
    await menu.getByRole('group', {name:'Skills'}).getByRole('option', {name:'/sandbox-skill',exact:true}).waitFor();
    if (!mobile) {
      await editor.press('ArrowUp');
      assert.equal(await menu.getByRole('option').last().getAttribute('aria-selected'), 'true');
      await editor.press('ArrowDown');
      assert.equal(await menu.getByRole('option').first().getAttribute('aria-selected'), 'true');
      const statusIndex = (await menu.getByRole('option').allTextContents()).indexOf('/status');
      assert(statusIndex >= 0);
      for (let i=0; i<statusIndex; i++) await editor.press('ArrowDown');
      assert.equal(await status.getAttribute('aria-selected'), 'true');
      assert.equal(await editor.getAttribute('aria-activedescendant'), await status.getAttribute('id'));
    }
    const shot = mobile ? 'slash-reply-375.png' : 'slash-new-thread-1100.png';
    await assertLayout(page, mobile ? 375 : 1100, mobile ? 760 : 800, '.composer-slash-menu');
    if (process.env.SHOTS) await page.screenshot({path:path.join(process.env.SHOTS, shot)});
    await themeScreens(page, 'slash-menu', [
      ['.composer-slash-menu legend'], ['.composer-slash-menu [role="option"]'],
      ['.composer-slash-menu [aria-selected="true"]'],
    ]);
    if (mobile) {
      await assertLayout(page, 375, 420, '#compose, .composer-slash-menu');
      await page.setViewportSize({width:375,height:760});
      await editor.pressSequentially('and');
      assert.equal(await menu.getByRole('option').count(), 1);
      const tap = await skill.boundingBox();
      assert(tap && tap.height >= 44, JSON.stringify(tap));
      const touchPoints = [{x:tap.x+tap.width/2, y:tap.y+tap.height/2}];
      await cdp.send('Input.dispatchTouchEvent', {type:'touchStart',touchPoints});
      await cdp.send('Input.dispatchTouchEvent', {type:'touchEnd',touchPoints:[]});
      await menu.waitFor({state:'hidden'});
      assert.equal(await editorText(editor), '/sandbox-skill');
      await page.getByRole('link', {name:'Back to General'}).click();
      await page.locator(`.category-threads a[href="${hash}"]`).click();
      await editor.waitFor();
      assert.equal(await editorText(editor), '/sandbox-skill');
      assert.equal(await menu.count(), 0, 'restoring a draft must not reopen the slash menu');
    } else {
      await editor.press('Enter');
      await menu.waitFor({state:'hidden'});
      assert.equal(await editorText(editor), '/status');
      await editor.clear();
      await editor.pressSequentially('/sandbox-skill');
      const longer = menu.getByRole('option', {name:'/sandbox-skill-extension',exact:true});
      await longer.waitFor();
      assert.equal(await menu.getByRole('option').first().textContent(), '/sandbox-skill');
      assert.equal(await skill.getAttribute('aria-selected'), 'true');
      await editor.press('ArrowDown');
      assert.equal(await longer.getAttribute('aria-selected'), 'true');
      await editor.press('ArrowUp');
      assert.equal(await skill.getAttribute('aria-selected'), 'true');
      await editor.press('Enter');
      assert.equal(await editorText(editor), '/sandbox-skill');
      await editor.clear();
      await editor.pressSequentially('/sand');
      await skill.click();
      assert.equal(await editorText(editor), '/sandbox-skill');
      await editor.clear();
      await editor.pressSequentially('/s');
      await status.waitFor();
      await editor.press('Escape');
      assert.equal(await menu.count(), 0);
      assert.equal(await editorText(editor), '/s');
      await editor.clear();
      await exerciseChromiumComposition(editor, cdp, menu);
      await editorPaste(editor, '/s');
      assert.equal(await menu.count(), 0, 'pasting a slash must not open the menu');
      await editor.clear();
      await editor.pressSequentially('body /s');
      assert.equal(await menu.count(), 0);
      await editor.clear();
      const formats = form.getByRole('button', {name:'Show formatting'});
      await formats.click();
      const toolbar = form.getByRole('toolbar', {name:'Formatting'});
      await toolbar.getByRole('button', {name:'Code block',exact:true}).click();
      await editor.pressSequentially('/s');
      assert.equal(await editor.locator('pre').innerText(), '/s');
      assert.equal(await menu.count(), 0);
      await toolbar.getByRole('button', {name:'Code block',exact:true}).click();
      await form.getByRole('button', {name:'Hide formatting'}).click();
      await toolbar.waitFor({state:'detached'});
    }
    assert.deepEqual(await snapshot(), before, 'accepting, dismissing and composing must not submit');
    await editor.clear();
  } finally {
    await cdp.send('Emulation.setTouchEmulationEnabled', {enabled:false});
    await cdp.detach();
    await page.setViewportSize({width:1100,height:800});
  }
}

async function assertIdentityAvatars(page, selector) {
  const avatars = page.locator(selector);
  for (const [role, width] of [['owner',64],['hermes',80]]) {
    const avatar = avatars.locator(`.${role}-avatar`).first();
    const image = avatar.locator('img');
    await image.waitFor();
    const actual = await image.evaluate(async img => {
      await img.decode();
      const clip = getComputedStyle(img.parentElement);
      return {width:img.naturalWidth, source:img.src.startsWith('blob:'), fit:getComputedStyle(img).objectFit, radius:clip.borderRadius, mask:clip.clipPath, overflow:clip.overflow};
    });
    assert.equal(actual.width,width,`wrong ${role} image`);
    assert(actual.source && actual.fit === 'cover' && actual.overflow === 'hidden');
    if (role === 'owner') assert(actual.radius === '25%' && actual.mask === 'none',JSON.stringify(actual));
    else assert(actual.mask.startsWith('polygon(') && actual.mask.split(',').length === 6,JSON.stringify(actual));
  }
}

async function profilesAttachmentsAndMoves(page, origin, fixture) {
  const newThread = page.locator('#create');
  const reply = page.locator('#compose');
  const { image, wave, post, complete, pages } = fixture;
  const sourceId = (await fixture.nativeCall({ type:'create_category', name:'Research' })).id;
  const destinationId = (await fixture.nativeCall({ type:'create_category', name:'Archive' })).id;
  for (let i=0; i<14; i++) {
    const id = randomUUID();
    await fixture.nativeCall({type:'start_thread',channel:sourceId,message:{id,text:`Research history ${i+1}`}});
    await complete(id, `Research indexed ${i+1}`);
  }
  await page.reload();
  await page.getByRole('heading', {name:'General',exact:true}).waitFor();
  const video = path.join(__dirname, '..', 'fixtures', 'video.webm');
  const markup = Buffer.from('<!doctype html><h1>Download only</h1>');
  const tray = page.getByRole('list', {name:'Pending attachments'});
  const sent = page.getByRole('list', {name:'Message attachments'});
  async function shot(name, containers, mobileHeight = 800) {
    for (const width of [1100, 375]) {
      await assertLayout(page, width, width === 375 ? mobileHeight : 800, containers);
      if (process.env.SHOTS) await themeScreens(page, name, [['h1']]);
    }
    await page.setViewportSize({width:1100, height:800});
  }
  async function ready(locator) {
    await locator.locator('img').waitFor();
    await locator.locator('video').waitFor();
    await locator.locator('audio').waitFor();
    await page.waitForFunction(selector => {
      const parent = document.querySelector(selector);
      return parent?.querySelector('img')?.naturalWidth > 0 && parent?.querySelector('video')?.videoWidth > 0 &&
        parent?.querySelector('audio')?.duration > 0;
    }, await locator.getAttribute('class').then(name => `.${name.split(' ').at(-1)}`));
    assert.deepEqual(await locator.locator('.attachment-badge').allTextContents(), ['Image', 'Video', 'Audio', 'File']);
  }
  await newThread.getByRole('button', {name:'Attach files'}).waitFor();
  await newThread.locator('input[type=file]').setInputFiles([image, video, wave]);
  await tray.getByText('Audio', {exact:true}).waitFor();
  await newThread.locator('input[type=file]').setInputFiles({name:'memo.html', mimeType:'text/html', buffer:markup});
  await tray.getByText('File', {exact:true}).waitFor();
  await ready(tray);
  assert((await tray.locator('img').getAttribute('src')).startsWith('blob:'));
  await shot('profile-attachments-composer', '.pane-scroll, #create, .pending-attachments');
  await newThread.getByRole('button', {name:'Start thread'}).click();
  await page.getByRole('heading', {name:'sample.png', exact:true}).waitFor();
  await ready(sent);
  await page.getByText('Queued. Waiting to send to Hermes.', {exact:true}).waitFor();
  assert.equal(await page.locator('.user-turn .speaker-name').innerText(), 'You');
  const thread = page.url();

  const img = sent.locator('img');
  const media = await img.getAttribute('src');
  assert.match(media, /^blob:/);
  for (const [name, data] of [['sample.png', await readFile(image)], ['sample.wav', await readFile(wave)], ['video.webm', await readFile(video)]]) {
    const pending = page.waitForEvent('download');
    await sent.getByRole('button', {name:`Download ${name}`}).click();
    const saved = await pending;
    assert.equal(saved.suggestedFilename(), name);
    assert.deepEqual(await readFile(await saved.path()), data);
  }
  assert.equal(await sent.getByText('memo.html', {exact:true}).locator('xpath=ancestor::li').locator('img, iframe, video, audio, object').count(), 0);
  await sent.getByRole('button', {name:'Preview sample.png'}).click();
  const dialog = page.getByRole('dialog', {name:'sample.png'});
  await dialog.waitFor();
  await dialog.locator('img').waitFor();
  await page.waitForFunction(() => document.querySelector('.image-dialog[data-open] img')?.naturalWidth > 0);
  await shot('profile-attachments-lightbox', '.image-dialog');
  await page.keyboard.press('Escape');
  await dialog.waitFor({state:'hidden'});
  const downloaded = page.waitForEvent('download');
  await sent.getByRole('button', {name:'Download memo.html'}).click();
  const download = await downloaded;
  assert.equal(download.suggestedFilename(), 'memo.html');
  assert.deepEqual(await readFile(await download.path()), markup);
  const audio = sent.locator('audio');
  assert(await audio.evaluate(async el => { el.muted = true; await el.play(); const ok = !el.paused; el.pause(); return ok; }));

  await reply.getByRole('textbox').fill('Draft follows the thread');
  await reply.locator('input[type=file]').setInputFiles([image, wave]);
  await tray.getByText('Audio', {exact:true}).waitFor();
  await tray.getByRole('button', {name:'Remove sample.wav'}).click();
  await tray.getByRole('button', {name:'Remove sample.wav'}).waitFor({state:'detached'});
  const move = page.getByRole('button', {name:'Move thread'});
  const controls = page.getByRole('button', {name:'Thread controls'});
  await controls.click();
  await move.click();
  const destination = page.getByLabel('Move to category');
  await destination.waitFor();
  assert(await page.getByRole('button', {name:'Move', exact:true}).isDisabled());
  await destination.press('Escape');
  await destination.waitFor({state:'detached'});
  assert(await move.evaluate(el => el === document.activeElement));
  await move.click();
  await destination.click();
  await page.getByRole('option', {name:'Research', exact:true}).click();
  // The closing menu keeps its desktop coordinates until hidden.
  await page.locator('.select-positioner').waitFor({state:'hidden'});
  await shot('thread-move-offline', '.pane-head, #turns, #compose');
  await page.getByRole('button', {name:'Move', exact:true}).click();
  await page.getByRole('link', {name:'Back to Research'}).waitFor();
  assert.equal(page.url(), thread);
  const crumb = page.getByRole('navigation',{name:'Breadcrumb'});
  assert.deepEqual(await crumb.locator('.workspace-crumbs > *').allTextContents(),['Research','/','sample.png']);
  assert.equal(await editorText(reply.getByRole('textbox')), 'Draft follows the thread');
  await tray.getByText('sample.png', {exact:true}).waitFor();
  await tray.getByRole('button', {name:'Remove sample.png'}).click();
  const original = new URL(thread).hash.slice(1);
  await post('connect', {});
  await complete(original, 'The attachments reached the gateway.', 'Fixture commentary');
  await page.getByText('The attachments reached the gateway.', {exact:true}).waitFor();
  const ownerPortrait = path.join(__dirname, '..', 'fixtures', 'owner-avatar.png');
  const agentPortrait = path.join(__dirname, '..', 'fixtures', 'agent-avatar.png');
  const backendAvatar = await fixture.avatar(await readFile(agentPortrait));
  await post('profile', {backend:'hermes',kind:'hermes',name:'Passive fixture Hermes',avatar:backendAvatar.id});
  await page.getByRole('link', {name:'Settings',exact:true}).click();
  const owner = page.getByLabel('Owner name', {exact:true});
  const agent = page.getByLabel('Agent name', {exact:true});
  const ownerPicker = page.locator('.profile-identity').first().locator('input[type=file]:enabled');
  const agentPicker = page.locator('.profile-identity').last().locator('input[type=file]:enabled');
  await owner.fill('Mara');
  await page.getByRole('button', {name:'Save Owner name'}).click();
  await ownerPicker.setInputFiles(image);
  await page.getByRole('button', {name:'Remove Owner avatar'}).waitFor();
  await page.getByRole('button', {name:'Remove Owner avatar'}).click();
  await page.getByRole('button', {name:'Remove Owner avatar'}).waitFor({state:'detached'});
  await ownerPicker.setInputFiles(ownerPortrait);
  await page.getByRole('button', {name:'Remove Owner avatar'}).waitFor();
  await agent.fill('Custom agent');
  await page.getByRole('button', {name:'Save Agent name'}).click();
  const agentAvatar = page.locator('.profile-identity').last().locator('.avatar img');
  await agentAvatar.waitFor();
  const passive = await agentAvatar.getAttribute('src');
  await agentPicker.setInputFiles(image);
  await page.waitForFunction(old => {
    const avatar = document.querySelector('.profile-identity:last-of-type .avatar img');
    return !!avatar?.naturalWidth && avatar.getAttribute('src') !== old;
  }, passive);
  await page.getByLabel('Backend profile').click();
  await page.getByRole('option', {name:/\(hermes\)$/}).click();
  await page.getByRole('button', {name:'Sync from backend'}).click();
  await fixture.eventually(async () => {
    const sync = await post('claim', {backend:'hermes'});
    if (!sync?.sync_profile) return false;
    await post('profile', {backend:'hermes',kind:'hermes',name:'Refreshed Workspace Hermes',avatar:backendAvatar.id,sync_id:sync.sync_id});
    return true;
  });
  await page.getByText('Updated from the backend.', {exact:true}).waitFor();
  assert.equal(await agent.inputValue(), 'Refreshed Workspace Hermes');
  assert.equal(await owner.inputValue(), 'Mara');
  await assertIdentityAvatars(page, '.settings-profile');
  await shot('settings-profile', '.pane-scroll, .settings-profile');
  const sourceCategory = `${origin}/#channel/${sourceId}`;
  const threadHash = new URL(thread).hash;
  const categoryRow = page.locator(`.category-threads a[href="${threadHash}"]`);
  const categoryFeed = page.locator('.pane-scroll[data-category]');
  await page.goto(sourceCategory);
  await categoryRow.waitFor();
  await orbitalDirectory(page, sourceId);
  await page.setViewportSize({width:1100,height:800});
  const sourceScroll = await categoryFeed.evaluate(el => { el.scrollTop = 24; return el.scrollTop; });
  assert(sourceScroll > 0);
  await categoryRow.click();
  await page.locator('.assistant-turn .speaker').getByText('Refreshed Workspace Hermes', {exact:true}).first().waitFor();
  await page.getByText('Mara', {exact:true}).waitFor();
  await page.locator('.user-turn .avatar img').waitFor();
  await page.locator('.assistant-turn .avatar img').first().waitFor();
  await page.getByText('Activity (1 update)', {exact:true}).click();
  await page.getByText('Refreshed Workspace Hermes · update', {exact:true}).waitFor();
  await page.locator('.interim-label .avatar img').waitFor();
  await assertIdentityAvatars(page, '#turns');
  // A second device edits the identity while this conversation remains open.
  await fixture.nativeCall({type:'update_profile', agent:{name:'Atlas', avatar:{type:'clear'}}});
  await page.locator('.assistant-turn .speaker-name').getByText('Atlas',{exact:true}).first().waitFor({timeout:10500});
  await page.locator('.assistant-turn .hermes-avatar img').first().waitFor({state:'detached'});
  assert.equal(await page.locator('.assistant-turn .hermes-avatar').first().evaluate(el => getComputedStyle(el).clipPath.split(',').length),6);
  await fixture.nativeCall({type:'update_profile', owner:{name:'Mara on iPhone'}, agent:{avatar:{type:'set',id:backendAvatar.id}}});
  await page.locator('.assistant-turn .speaker-name').getByText('Atlas',{exact:true}).first().waitFor({timeout:10500});
  await page.locator('.user-turn .speaker-name').getByText('Mara on iPhone',{exact:true}).first().waitFor();
  await page.getByText('Atlas · update',{exact:true}).waitFor();
  await assertIdentityAvatars(page, '#turns');
  await page.locator('#turns').evaluate(el => { el.scrollTop = 0; });
  await shot('profile-attachments-timeline', '#turns, .sent-attachments', 970);
  assert.equal(await editorText(reply.getByRole('textbox')), 'Draft follows the thread');
  await controls.click();
  await move.click();
  await destination.click();
  await page.getByRole('option', {name:'Archive', exact:true}).click();
  await page.locator('.select-positioner').waitFor({state:'hidden'});
  await shot('thread-move-online', '.pane-head, #turns, #compose');
  await page.getByRole('button', {name:'Move', exact:true}).click();
  await page.getByRole('link', {name:'Back to Archive'}).waitFor();
  assert.equal(page.url(), thread);
  await page.goBack();
  const sourceHeading = page.getByRole('heading', {name:'Research', exact:true});
  await sourceHeading.waitFor();
  assert.equal(page.url(), sourceCategory);
  assert.equal(await categoryFeed.evaluate(el => el.scrollTop), sourceScroll);
  assert(await sourceHeading.evaluate(el => el === document.activeElement));
  assert.equal(await categoryRow.count(), 0);
  await page.goForward();
  await page.getByRole('link', {name:'Back to Archive'}).waitFor();
  await page.locator('.workspace-rail a[href="#inbox"]').first().click();
  await page.locator(`.inbox-pane .items a[href="${threadHash}"]`).getByText(/Archive/).waitFor();
  await page.goto(`${origin}/#channel/${destinationId}`);
  await categoryRow.waitFor();
  await categoryRow.click();
  await reply.getByRole('textbox').fill('');
  await reply.locator('input[type=file]').setInputFiles(wave);
  await tray.getByText('Audio', {exact:true}).waitFor();
  await reply.getByRole('textbox').press('Enter');
  await page.locator('.turn').nth(1).getByText('sample.wav', {exact:true}).waitFor();
  const appended = (await pages({type:'history',chat:original})).find((item) => !item.text && item.id !== original);
  assert(appended && appended.attachments.length === 1);
  await complete(appended.id, 'The attachments reached the gateway.', undefined, original);
  await page.getByText('The attachments reached the gateway.', {exact:true}).nth(1).waitFor();
  assert.equal(await page.locator('.turn').last().locator('.push-tag').count(), 0);

}

const scrim = ['background-color','25384d40','05090eb8'];

async function orbitalDirectory(page, category) {
  const plot = page.locator('.directory-plot');
  const pins = plot.getByRole('link');
  await pins.nth(2).waitFor();
  assert.deepEqual(await pins.evaluateAll(links => links.map(link => link.hash)), await page.locator('.category-threads a').evaluateAll(links => links.slice(0,3).map(link => link.hash)));
  assert.deepEqual(await plot.locator('.plot-label').evaluateAll(labels => labels.map(label => label.firstChild.textContent)), ['01','02','03']);
  for (const [width,height] of [[1240,840],[390,844],[740,320]]) {
    await assertLayout(page,width,height,'.category-pane, .pane-scroll, #create','.plot-waypoint, #create .composer-submit');
    const desktop = width > 760;
    await themeScreens(page, 'orbital-directory', [
      ['.category-pane h1'], ['.plot-caption'], ['.plot-label'], ['.thread-row-title'], ['.thread-detail'],
      ['#create','border-top-color','parent'], ['#create .composer-editor .is-editor-empty','color','self','::before'],
      ...(desktop ? [['.search-trigger'], ['.search-trigger .icon'], ['.search-trigger','border-top-color','parent'], ['.rail-count']] : []),
    ], [
      ['.command-bar','background-color','ffffff','1c2228'], ['.command-bar','border-bottom-color','d1d8df','38424b'],
      ['.category-pane h1','color','181d23','f0f3f6'], ['.directory-plot','background-color','eaf3f9','132630'],
      ['.plot-caption','color','52617a','bddce8'], ['.plot-route','stroke','7589a4','54b8d8'],
      ['.plot-grid','stroke','d2e2eb','213946'], ['.plot-orbits','stroke','aac3d2','355362'],
      ['.plot-waypoint[data-unread=true] .plot-pin','background-color','0060ad','efbe72'],
      ...(desktop ? [['.sidebar','background-color','eff2f5','232a31'], ['.search-trigger','background-color','ffffff','252d35'],
        ['.search-trigger','border-top-color','77818b','748591'], ['.search-trigger','color','333c46','d2d8de'],
        ['.search-trigger .icon','color','005497','82deff'], ['.rail-count','background-color','005faf','66daff']] : []),
    ]);
  }
  await page.setViewportSize({width:1240,height:840});
  const first = pins.first();
  const hash = await first.getAttribute('href');
  await first.click();
  await page.waitForURL(`**/${hash}`);
  await page.locator('#compose').waitFor();
  assert.equal(await plot.count(), 0, 'No plot belongs in the conversation');
  await page.goBack();
  await page.waitForURL(`**/#channel/${category}`);
  await page.waitForFunction(() => document.activeElement?.matches('.plot-waypoint'));
}

async function navigation(page, origin, hash, fixture) {
  const heading = page.getByRole('heading', {name:'Mobile composer coverage',exact:true});
  const assertThreadOnly = async () => {
    await heading.waitFor();
    assert.equal(await page.locator('.category-pane').count(), 0);
    assert.equal(await page.locator('#create').count(), 0);
    assert.equal(await page.locator('#compose').count(), 1);
  };
  await page.goto(`${origin}/#channel/general`);
  const row = page.locator(`.category-threads a[href="${hash}"]`);
  await row.click();
  await assertThreadOnly();
  await page.goBack();
  await row.waitFor();
  await page.waitForFunction(hash => document.activeElement?.closest('.category-threads') && document.activeElement.getAttribute('href') === hash, hash);

  await page.getByRole('button', {name:'Find threads or categories'}).click();
  const search = page.getByRole('dialog', {name:'Find threads or categories'});
  const filter = search.getByRole('textbox');
  await filter.fill('General');
  await filter.press('ArrowDown');
  assert(await search.getByRole('link',{name:'General Category',exact:true}).evaluate(el => el === document.activeElement));
  await filter.fill('Mobile composer coverage');
  const match = search.getByRole('link', {name:/Mobile composer coverage/});
  await match.waitFor();
  for (const width of [1100,390]) {
    await assertLayout(page,width,800,'.search-panel, .search-results','.search-field input, .search-panel button, .search-results a');
    await themeScreens(page,'orbital-search', [['.search-panel .eyebrow'], ['.search-results a'], ['.search-results a small'], ['.search-field input','outline-color','parent']], [
      ['[data-slot=dialog-overlay]',...scrim], ['.search-panel','background-color','ffffff','1c2228'], ['.search-results a[data-first=true]','background-color','e0eefa','193c4c'],
    ]);
  }
  await filter.press('ArrowDown');
  assert(await match.evaluate(el => document.activeElement === el));
  await match.press('Enter');
  await assertThreadOnly();
  await page.setViewportSize({width:375,height:760});
  await page.getByRole('link', {name:'Back to General'}).click();
  await page.getByRole('button', {name:'Workspace',exact:true}).click();
  const drawer = page.getByRole('dialog', {name:'Workspace navigation'});
  await drawer.getByRole('button', {name:'Collapse General'}).click();
  assert.equal(await drawer.locator(`a[href="${hash}"]`).count(), 0);
  await drawer.getByRole('button', {name:'Expand General'}).click();
  await themeScreens(page, 'orbital-drawer', [['.nav-drawer .workspace-brand'], ['.nav-drawer .nav-heading'], ['.nav-drawer .archive-link']], [
    ['[data-slot=dialog-overlay]',...scrim], ['.nav-drawer .sidebar','background-color','eff2f5','232a31'], ['.nav-drawer .workspace-rail a[data-active=true]','background-color','e0eefa','193c4c'],
  ]);
  await drawer.locator(`a[href="${hash}"]`).click();
  await drawer.waitFor({state:'hidden'});
  await assertThreadOnly();
  await assertLayout(page, 375, 760, '.conversation, #compose, #turns');
  const reply = page.locator('#compose').getByRole('textbox');
  await reply.fill('Draft stays visible beside the short conversation viewport');
  for (const [width,height] of [[1240,840],[740,320],[844,390],[390,844]]) {
    await assertLayout(page,width,height,'.conversation, .pane-head, #compose, #turns','#compose .composer-submit');
    const [timeline,dock] = await Promise.all([page.locator('#turns').boundingBox(), page.locator('#compose').boundingBox()]);
    assert(timeline.height >= 55 && dock.y + dock.height <= height, JSON.stringify({timeline,dock}));
    await themeScreens(page,'orbital-thread', [['.conversation h1'], ['.message'], ['.markdown'], ['.code-block code'], ['.turn-index'], ['.composer-submit']], [
      ['.conversation','background-color','f7f8fa','13171c'], ['.message','color','333c46','d2d8de'],
      ['.code-block','background-color','ecf0f4','0e1318'], ['.code-block code','color','26384a','c8e1f1'],
      ['.composer-submit','background-color','005faf','66daff'], ['.composer-submit','color','f7faff','052332'],
    ]);
  }
  assert.equal(await editorText(reply), 'Draft stays visible beside the short conversation viewport');
  await reply.clear();
  const pushId = randomUUID();
  await page.goto(`${origin}/#inbox`);
  await fixture.post('push', {id:pushId,chat:hash.slice(1),text:'Read after opening the thread from Inbox.'});
  const notice = page.locator(`.inbox-pane a[href="${hash}"]`).filter({hasText:'Read after opening the thread from Inbox.'});
  await notice.waitFor();
  for (const width of [1100,390]) {
    await assertLayout(page,width,800,'.inbox-pane, .pane-scroll');
    await page.mouse.move(0, 0);
    await themeScreens(page,'orbital-inbox', [['.inbox-thread-title'], ['.inbox-preview'], ['.items [data-unread=true] .inbox-count']], [
      ['.inbox-pane .items a[data-unread=true]','background-color','005497','82deff','::before'],
    ]);
  }
  assert.equal((await fixture.pages({type:'inbox'})).find(item => item.request === pushId).unread, true);
  await notice.click();
  await assertThreadOnly();
  await fixture.eventually(async () => (await fixture.pages({type:'inbox'})).find(item => item.request === pushId)?.unread === false);

  await page.getByRole('button', {name:'Thread controls'}).click();
  const controls = page.getByRole('dialog', {name:'Thread controls'});
  const obscured = randomUUID();
  await fixture.post('push', {id:obscured,chat:hash.slice(1),text:'Do not read behind thread controls.'});
  const delivered = page.locator('.markdown').getByText('Do not read behind thread controls.', {exact:true});
  await delivered.waitFor();
  await controls.getByRole('button',{name:'Mark thread read'}).waitFor();
  await themeScreens(page,'orbital-controls', [['.thread-controls h2'], ['.thread-action']], [
    ['[data-slot=dialog-overlay]',...scrim], ['.thread-controls','background-color','ffffff','1c2228'],
  ]);
  assert.equal((await fixture.pages({type:'inbox'})).find(item => item.request === obscured)?.unread, true);
  await controls.getByRole('button',{name:'Mark thread read'}).click();
  await fixture.eventually(async () => (await fixture.pages({type:'inbox'})).find(item => item.request === obscured)?.unread === false);
  await page.keyboard.press('Escape');
  await controls.waitFor({state:'hidden'});
  assert(await page.locator(`[data-turn="${pushId}"] .reply-unread`).isVisible(), 'explicit read keeps the entry marker');
  assert.equal(await page.locator(`[data-turn="${obscured}"] .reply-unread`).count(), 0, 'delivery during the visit gets no entry marker');
}

module.exports = async function workspaceBrowserRegressions(page, origin, fixture) {
  await page.goto(`${origin}/#inbox`);
  await assertGlobalPane(page, 'Inbox');
  await page.goto(`${origin}/#settings`);
  await assertGlobalPane(page, 'Settings');
  await page.goto(`${origin}/#channel/general`);
  await exerciseSlashMenu(page, page.locator('#create'), false, fixture);
  console.log('Desktop slash commands, keyboard, paste and Chrome IME passed');
  const failures = [];
  const check = async (name, test) => {
    try { await test(); console.log(`${name} passed`); }
    catch (error) { console.error(error); failures.push(name); }
  };
  await check('Archive, Inbox previews and generic browser alerts', () => require('./browser-archive.cjs')(page, origin, assertLayout, fixture));
  await page.setViewportSize({width:1100,height:800});
  await page.goto(`${origin}/#channel/general`);
  await check('Profile sync, byte-for-byte media, thread moves, and back focus', () => profilesAttachmentsAndMoves(page, origin, fixture));
  await page.goto(`${origin}/#channel/general`);
  const composer = page.locator('#create [contenteditable=true]');
  await composer.fill('Mobile composer coverage');
  await pressAfterCompositionEnd(composer, 'confirm');
  await page.getByRole('heading', {name:'Mobile composer coverage',exact:true}).waitFor();
  const hash = new URL(page.url()).hash;
  await fixture.complete(hash.slice(1), 'Mobile fixture delivered.\n\n```sh\ngit log -1 --oneline\n```');
  await exerciseSlashMenu(page, page.locator('#compose'), true, fixture, hash);
  await navigation(page, origin, hash, fixture);
  const box = page.locator('#compose [contenteditable=true]');
  const before = await fixture.pages({type:'history',chat:hash.slice(1)});
  await editorPaste(box, 'a'.repeat(8001));
  await page.locator('#compose').getByRole('alert').waitFor();
  assert.equal(await box.getAttribute('aria-invalid'), 'true');
  await box.press('Enter');
  assert.deepEqual(await fixture.pages({type:'history',chat:hash.slice(1)}), before);
  await box.fill('ab');
  await box.evaluate(el => window.getSelection().collapse(el.querySelector('p').firstChild, 1));
  await pressAfterCompositionEnd(box, 'Control');
  await page.keyboard.type('c');
  await box.press('Shift+Enter');
  await page.keyboard.type('d');
  assert.equal(await editorText(box), 'a\nc\ndb');
  await box.press('Enter');
  const saved = await fixture.eventually(async () => (await fixture.pages({type:'history',chat:hash.slice(1)})).find(row => row.state === 'queued'));
  assert.equal(saved.text, 'a  \nc  \ndb');
  await fixture.complete(saved.id, 'Composer line breaks delivered', undefined, hash.slice(1));
  for (const boundary of ['pointerup', 'keyup', 'blur', 'next task']) {
    const text = `Intentional Enter after ${boundary}`;
    await box.fill(text);
    if (boundary === 'next task') {
      await box.evaluate(el => {
        el.dispatchEvent(new CompositionEvent('compositionstart', {bubbles:true}));
        el.dispatchEvent(new CompositionEvent('compositionend', {bubbles:true}));
        return new Promise(resolve => setTimeout(resolve, 0));
      });
      await box.press('Enter');
    } else {
      await pressAfterCompositionEnd(box, boundary);
    }
    const reply = await fixture.eventually(async () => (await fixture.pages({type:'history',chat:hash.slice(1)})).find(row => row.text === text && row.state === 'queued'));
    await fixture.complete(reply.id, 'Intentional Enter delivered', undefined, hash.slice(1));
  }
  console.log('Mobile touch, drawer, search, Inbox receipts, composition-end Enter guards, and durable composer Markdown passed');
  assert.deepEqual(failures, [], 'Browser regression groups that failed');
};
