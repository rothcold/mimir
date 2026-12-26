const assert = require('node:assert/strict');
const { createRequire } = require('node:module');
const { readFile } = require('node:fs/promises');
const path = require('node:path');
const { test } = require('node:test');

// UI transitions only, with synthetic receipts. The joined Hosted fixtures cover the server.
const root = path.join(__dirname, '..', '..');
const fromWeb = createRequire(path.join(root, 'web', 'package.json'));
const fromVite = createRequire(fromWeb.resolve('vite/package.json'));
const { build } = fromVite('esbuild');
const { chromium } = require(process.env.PLAYWRIGHT_DIR || 'playwright');
const origin = 'https://multi-agent.example.test';
const policy = "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self' blob:; media-src 'self' blob:; base-uri 'none'; frame-ancestors 'none'; form-action 'none'";

const fixture = build({
  absWorkingDir: root,
  // The synthetic Noise link supports business commands, not file transfers.
  // Stage only the upload receipt; the real composer still owns the pending file.
  stdin: {
    resolveDir: root,
    contents: `
      import './web/tests/fixtures/multi-agent-ui.tsx';
      import { WorkspaceClient } from './web/src/lib/workspace/client.ts';
      WorkspaceClient.prototype.upload = async file => ({
        id: 'staged', kind: 'file', filename: file.name, size: file.size,
      });
    `,
  },
  entryNames: 'multi-agent-ui',
  alias: { '#noise-codec': path.join(root, '.tools/web-codec/noise-codec.mjs') },
  bundle: true,
  jsx: 'automatic',
  external: ['/brand/*'],
  outdir: 'out',
  write: false,
});

async function browserPage(t, options) {
  const { outputFiles } = await fixture;
  const browser = await chromium.launch({ executablePath: process.env.CHROMIUM });
  t.after(() => browser.close());
  const context = await browser.newContext(options);
  const page = await context.newPage();
  page.setDefaultTimeout(4400);
  const errors = [];
  page.on('pageerror', (error) => errors.push(error));
  t.after(() => assert.deepEqual(errors, []));
  await page.route(`${origin}/**`, async (route) => {
    const name = new URL(route.request().url()).pathname;
    const file = outputFiles.find((file) => path.basename(file.path) === path.basename(name));
    if (file) {
      await route.fulfill({ contentType: name.endsWith('.js') ? 'text/javascript' : 'text/css', body: Buffer.from(file.contents) });
    } else if (['/brand/icon-dark.svg', '/brand/icon-light.svg'].includes(name)) {
      await route.fulfill({ contentType: 'image/svg+xml', body: await readFile(path.join(root, 'web/public', name)) });
    } else {
      await route.fulfill({
        contentType: 'text/html',
        headers: { 'content-security-policy': policy },
        body: '<!doctype html><html lang="en"><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/multi-agent-ui.css"><div id="root"></div><script defer src="/multi-agent-ui.js"></script></html>',
      });
    }
  });
  return { page, context };
}

const calls = (page, op) => page.evaluate((op) => window.fixture.calls.filter(c => c.op === op), op);
async function open(t, hash, options) {
  const { page } = await browserPage(t,options);
  await page.goto(`${origin}/#${hash}`);
  return page;
}
async function route(page, hash) { await page.evaluate(hash => { location.hash = hash; }, hash); }
async function healthy(page) { assert.deepEqual(await page.evaluate(() => window.fixture.errors), []); }
const button = (page,name) => page.getByRole('button',{ name, exact: true });

test('multi_agent_v1: no implicit mentions or command broadcast, distinct participants and live approval', async t => {
  const page = await open(t, 't1');
  const editor = page.locator('#text[contenteditable=true]');
  await editor.fill('Check @all here');
  await editor.press('Enter');
  await page.getByText('Mention an agent or use @all to send.').waitFor();
  assert.equal((await calls(page,'send')).length,0);
  await editor.press('ArrowDown');
  await editor.press('Enter');
  assert.equal((await calls(page,'send')).length,0);
  await editor.press('Enter');
  await page.waitForFunction(() => window.fixture.calls.some(c => c.op==='send'));
  const [sent] = await calls(page,'send');
  assert.deepEqual(sent.intent,{kind:'mention',agents:['a1']});
  assert.equal(sent.revision,'9');
  await editor.pressSequentially('/');
  await page.locator('.ma-option').nth(1).waitFor();
  await page.locator('.ma-option').nth(1).click();
  assert.equal((await calls(page,'send')).length,1);
  await page.keyboard.type('options');
  await editor.press('Enter');
  await page.waitForFunction(() => window.fixture.calls.filter(c=>c.op==='send').length===2);
  const command = (await calls(page,'send'))[1];
  assert.equal(command.message.text,'/model options');
  assert.deepEqual(command.intent,{kind:'command',agent:'a2',generation:'1',name:'model'});
  await page.locator('.ma-work button').first().click();
  await button(page,'Allow once').click();
  await page.locator('.ma-work').waitFor({state:'detached'});
  assert.deepEqual(await calls(page,'decide'),[{op:'decide',delivery:'unfinished',request:'review',choice:'once'}]);
  await button(page,'Activity +').click();
  await page.getByText('Map checked').waitFor();
  await healthy(page);
});

test('multi_agent_v1: caret movement cancels mentions; IME and command reselection preserve multiline arguments', async t => {
  const page = await open(t,'t1');
  const editor = page.locator('#text[contenteditable=true]');
  await editor.pressSequentially('@bro');
  await page.locator('.ma-option').waitFor();
  await editor.press('ArrowLeft');
  await page.locator('.ma-menu').waitFor({state:'detached'});
  assert.equal(await button(page,'@brook ×').count(),0);
  await editor.fill('/model');
  await editor.press('Escape');
  await editor.press('End');
  await editor.press('Shift+Enter');
  await page.keyboard.type('arguments');
  await editor.press('Enter');
  await page.getByText('Choose a command and its agent from the / menu.').waitFor();
  await editor.evaluate(el => {
    el.dispatchEvent(new CompositionEvent('compositionstart',{bubbles:true}));
    el.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',isComposing:true,bubbles:true,cancelable:true}));
    el.dispatchEvent(new CompositionEvent('compositionend',{bubbles:true}));
    el.dispatchEvent(new KeyboardEvent('keydown',{key:'Enter',bubbles:true,cancelable:true}));
  });
  await page.locator('.ma-menu').waitFor({state:'detached'});
  await button(page,'Choose command').click();
  await page.locator('.ma-option').nth(1).click();
  await button(page,'@brook ×').waitFor();
  assert.equal((await calls(page,'send')).length,0);
  assert.match(await editor.innerText(),/^\/model\n+arguments$/);
  await button(page,'Send message').click();
  await page.waitForFunction(() => window.fixture.calls.some(c => c.op==='send'));
  const [sent] = await calls(page,'send');
  assert.match(sent.message.text,/^\/model\s+arguments$/);
  assert.deepEqual(sent.intent,{kind:'command',agent:'a2',generation:'1',name:'model'});
  await healthy(page);
});

test('multi_agent_v1: attachment and draft survive target-required and unsupported recipient; removal never rejoins silently', async t => {
  const page = await open(t,'t1');
  const editor = page.locator('#text[contenteditable=true]');
  await editor.fill('Read the report');
  await page.locator('#compose input[type=file]').setInputFiles({name:'report.txt',mimeType:'text/plain',buffer:Buffer.from('synthetic')});
  await page.getByText('report.txt',{exact:true}).waitFor();
  await button(page,'Send message').click();
  await page.getByText('Mention an agent or use @all to send.').waitFor();
  await editor.press('Escape');
  await button(page,'Mention an agent').click();
  await page.locator('.ma-option').filter({hasText:'@atlas'}).click();
  await button(page,'Send message').click();
  await page.getByText(/@atlas cannot receive files/).waitFor();
  assert.equal(await editor.innerText(),'Read the report');
  assert.equal((await calls(page,'send')).length,0);
  await button(page,'Remove report.txt').click();
  await button(page,'2 participants').click();
  const dialog=page.getByRole('dialog',{name:'Thread participants'});
  await button(dialog,'Remove').first().click();
  await button(dialog,'Remove participant').click();
  await button(page,'1 participant').waitFor();
  await button(page,'Send message').click();
  await page.getByText(/no longer a participant/).waitFor();
  assert.equal((await calls(page,'send')).length,0);
  await button(page,'Mention an agent').click();
  await page.locator('.ma-option').filter({hasText:'Join on send'}).click();
  await button(page,'Send message').click();
  await page.waitForFunction(() => window.fixture.calls.some(c => c.op==='send'));
  const [sent] = await calls(page,'send');
  assert.deepEqual(sent.intent,{kind:'mention',agents:['a1']});
  assert.equal(sent.message.text,'@atlas Read the report');
  assert.deepEqual(sent.message.attachments,[]);
  await healthy(page);
});

test('multi_agent_v1: narrow DM private request, manual handoff and automatic navigation', async t => {
  const page=await open(t,'dm1',{ viewport:{width:390,height:760},hasTouch:true,colorScheme:'dark' });
  const editor=page.locator('#text[contenteditable=true]');
  await editor.fill('Private context');
  await button(page,'Mention an agent').tap();
  await page.locator('.ma-option').filter({hasText:'brook'}).tap();
  await button(page,'Send message').tap();
  await page.getByLabel('Title',{exact:true}).waitFor();
  assert.equal((await calls(page,'confirm_handoff')).length,0);
  assert.equal(await page.getByLabel('Your summary').inputValue(),'');
  assert.equal(await button(page,'Create thread').isDisabled(),true);
  await page.getByLabel('Title',{exact:true}).fill('Review');
  await page.getByLabel('Your summary').fill('Public notes');
  await button(page,'New category').tap();
  await page.getByLabel('New category',{exact:true}).fill('Maps');
  await button(page,'Change participants').tap();
  const picker = page.locator('#turns .ma-list');
  assert.equal(await picker.getByRole('button',{name:/@atlas/}).isDisabled(),true);
  await picker.getByRole('button',{name:/@brook/}).tap();
  assert.equal(await button(page,'Create thread').isDisabled(),true);
  await picker.getByRole('button',{name:/@brook/}).tap();
  await button(page,'Done').tap();
  await page.getByLabel('Your summary').fill('   ');
  assert.equal(await button(page,'Create thread').isDisabled(),true);
  await page.getByLabel('Your summary').fill('Public notes');
  await page.getByLabel('New category',{exact:true}).fill('x'.repeat(81));
  assert.equal(await button(page,'Create thread').isDisabled(),true);
  await page.getByLabel('New category',{exact:true}).fill('Maps');
  await button(page,'Create thread').tap();
  await page.waitForURL(`${origin}/#t1`);
  const [confirm] = await calls(page,'confirm_handoff');
  assert.deepEqual(confirm.draft,{title:'Review',category:{kind:'new',name:'Maps'},summary:'Public notes',members:['a1','a2']});
  await route(page,'dm1');
  await page.getByText('Thread created · Review').waitFor();
  assert.equal((await calls(page,'confirm_handoff')).length,1);
  await healthy(page);
});

test('multi_agent_v1: profile suggestion is unpublished until save; public code and pair progress',async t=>{
  const page=await open(t,'agents');
  await page.locator('a[href="#agents/a1"]').click();
  await button(page,'Edit').click();
  await button(page,'Use suggestion').click();
  assert.equal((await calls(page,'edit')).length,0);
  await button(page,'Save profile').click();
  await page.locator('.ma-dialog').waitFor({state:'detached'});
  assert.equal((await calls(page,'edit'))[0].suggestion,'bio1');
  await button(page,'Change backend').click();
  await page.getByLabel('Pairing code').fill('ABCD-WXYZ');
  await button(page,'Review connection').click();
  await page.getByText('ABCD-WXYZ',{exact:true}).waitFor();
  await button(page,'Approve connection').click();
  await page.getByText(/Connection activated/).waitFor();
  const [approval]=await calls(page,'pair_decide');
  assert.equal(approval.target,'a1');assert.equal(approval.generation,'2');assert.equal(approval.profile,null);
  await healthy(page);
});

test('multi_agent_v1: lost handoff confirmation checks identical draft exactly once without replay', async t => {
  const page = await open(t,'dm1');
  await page.locator('#text[contenteditable=true]').pressSequentially('@bro');
  await page.locator('.ma-option').filter({hasText:'brook'}).click();
  await button(page,'Send message').click();
  await page.getByLabel('Title',{exact:true}).fill('Verify');
  await page.getByLabel('Your summary').fill('Shared notes only');
  await button(page.locator('#turns'),'New category').click();
  await page.locator('#turns').getByLabel('New category',{exact:true}).fill('Review');
  await page.evaluate(()=>{ window.fixture.dropConfirmation=true; });
  await button(page,'Create thread').click();
  await page.waitForURL(`${origin}/#t1`);
  const requests=await calls(page,'confirm_handoff');
  assert.equal(requests.length,1);
  assert.deepEqual(await calls(page,'handoff_status'),[{...requests[0],op:'handoff_status'}]);
});

test('multi_agent_v1: participant drafts survive navigation, 320px menu, no automatic @all',async t=>{
  const page=await open(t,'channel/general',{viewport:{width:320,height:640},hasTouch:true});
  const editor=page.locator('#first-message[contenteditable=true]');
  await editor.fill('First draft');
  await page.getByRole('button',{name:/Participants · @atlas/}).tap();
  await page.getByRole('button',{name:/Brook/}).tap();
  await button(page,'Done').tap();
  await route(page,'inbox');
  await page.getByRole('heading',{name:'Notifications'}).waitFor();
  await route(page,'channel/general');
  await page.getByRole('button',{name:/Participants · @atlas, @brook/}).waitFor();
  assert.equal(await editor.innerText(),'First draft');
  await button(page,'Start thread').tap();
  await page.getByText('Mention an agent or use @all to send.').waitFor();
  assert.equal((await calls(page,'start')).length,0);
  const overflow=await page.evaluate(()=>['html','#workspace','.category-pane','#create','.ma-menu'].filter(q=>{const el=document.querySelector(q);return el.scrollWidth>el.clientWidth+1;}));
  assert.deepEqual(overflow,[]);
  await page.locator('.ma-option').filter({hasText:'@all'}).tap();
  await button(page,'Start thread').tap();
  await page.waitForURL(`${origin}/#t1`);
  const [start]=await calls(page,'start');
  assert.deepEqual(start.intent,{kind:'all'});
  assert.deepEqual(start.members,['a1','a2']);
  await healthy(page);
});

test('multi_agent_v1: remove checks only the selected queue; last participant leaves history read-only',async t=>{
  const page=await open(t,'t1');
  await button(page,'2 participants').click();
  const dialog=page.getByRole('dialog',{name:'Thread participants'});
  await button(dialog,'Remove').first().click();
  await button(dialog,'Remove participant').click();
  await button(page,'1 participant').click();
  await button(dialog,'Remove').click();
  await dialog.getByText(/last participant/).waitFor();
  await button(dialog,'Stop waiting').waitFor();
  assert.equal(await button(dialog,'Remove participant').isDisabled(),true);
  await button(dialog,'Stop waiting').click();
  const confirm=page.getByRole('dialog',{name:'Stop waiting'});
  await button(confirm,'Stop waiting').click();
  await button(dialog,'Remove participant').click();
  await button(page,'Add participants').waitFor();
  assert.deepEqual((await calls(page,'members')).map(c=>c.members),[['a2'],[]]);
  assert.deepEqual(await calls(page,'resolve'),[{op:'resolve',delivery:'unfinished',generation:'1',expected:'accepted'}]);
  assert.equal(await page.locator('#compose').count(),0);
  assert.equal(await page.locator('#turns .turn').count(),3);
  await healthy(page);
});

test('multi_agent_v1: all-conversation task gate does not block emergency revoke',async t=>{
  const page=await open(t,'agents/a2');
  await button(page,'Disconnect').click();
  const dialog=page.getByRole('dialog',{name:'Disconnect'});
  await button(dialog,'Stop waiting').waitFor();
  assert.equal(await button(dialog,'Disconnect').isDisabled(),true);
  assert.ok((await calls(page,'work')).some(c=>c.chat===null&&c.agent==='a2'));
  await button(dialog,'Cancel').click();
  await button(page,'Emergency revoke').click();
  const revoke=page.getByRole('dialog',{name:'Emergency revoke'});
  await button(revoke,'Emergency revoke').click();
  await revoke.waitFor({state:'detached'});
  assert.deepEqual(await calls(page,'manage'),[{op:'manage',agent:'a2',generation:'1',revision:'5',action:'revoke'}]);
  assert.equal((await calls(page,'resolve')).length,0);
  await healthy(page);
});
