const assert = require('node:assert/strict');
const { createRequire } = require('node:module');
const { mkdir, readFile } = require('node:fs/promises');
const path = require('node:path');
const { test } = require('node:test');

const root = path.join(__dirname, '..', '..');
const fromWeb = createRequire(path.join(root, 'web', 'package.json'));
const fromVite = createRequire(fromWeb.resolve('vite/package.json'));
const { build } = fromVite('esbuild');
const { chromium } = require(process.env.PLAYWRIGHT_DIR || 'playwright');
const origin = 'https://pairing.example.test';
const policy = "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self' blob:; media-src 'self' blob:; base-uri 'none'; frame-ancestors 'none'; form-action 'none'";

const fixture = build({
  absWorkingDir: root,
  entryPoints: ['web/tests/fixtures/agent-pairing-ui.tsx'],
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
        body: '<!doctype html><html lang="en"><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/agent-pairing-ui.css"><div id="root"></div><script defer src="/agent-pairing-ui.js"></script></html>',
      });
    }
  });
  return { page, context };
}

const calls = (page) => page.evaluate(() => window.pairingFixture.calls);

test('Settings launcher opens an in-place Hermes dialog and reviews a typed code', async (t) => {
  const { page, context } = await browserPage(t, { viewport: { width: 390, height: 844 } });
  await context.grantPermissions(['clipboard-read', 'clipboard-write'], { origin });
  await page.goto(origin);
  const launcher = page.getByRole('button', { name: 'Connect Hermes', exact: true });
  await launcher.waitFor();
  assert.equal(await page.getByRole('link').count(), 0);
  await launcher.click();
  const dialog = page.getByRole('dialog');
  await dialog.waitFor();
  await page.getByRole('heading', { name: 'Send this to your Hermes' }).waitFor();
  assert.equal(await dialog.evaluate((el) => el.hasAttribute("data-open")), true);
  if (process.env.SHOTS) {
    await mkdir(process.env.SHOTS, { recursive: true });
    for (const [size, width] of [['desktop', 1280], ['mobile', 375]]) {
      await page.setViewportSize({ width, height: 820 });
      for (const colorScheme of ['light', 'dark']) {
        await page.emulateMedia({ colorScheme });
        await page.keyboard.press('Escape');
        await dialog.waitFor({ state: 'hidden' });
        await page.screenshot({ path: path.join(process.env.SHOTS, `launcher-${size}-${colorScheme}.png`) });
        await launcher.click();
        const field = dialog.getByLabel('Hermes connection code');
        await field.waitFor();
        assert.equal(await field.inputValue(), '');
        const box = await dialog.boundingBox();
        assert.ok(box.x >= 0 && box.x + box.width <= width && box.y >= 0 && box.y + box.height <= 820);
        await page.screenshot({ path: path.join(process.env.SHOTS, `modal-${size}-${colorScheme}.png`) });
      }
    }
  }
  const sections = await dialog.locator('h2').allInnerTexts();
  assert.deepEqual(sections.slice(0, 3), [
    '1. Install Hermes Plugin',
    '2. Send this to your Hermes',
    '3. Hermes connection code',
  ]);
  await dialog.getByText('Install the Hermes plugin package for this environment.', { exact: true }).waitFor();
  const guide = dialog.getByRole('link', { name: 'Setup reference for your agent' });
  assert.equal(await guide.getAttribute('href'), 'https://pairing.example.test/connect.md');
  const message = await page.locator('#hermes-connect-message').innerText();
  assert.equal(message, '/rothcold-connect');
  await page.getByRole('button', { name: 'Copy command' }).click();
  assert.equal(await page.evaluate(() => navigator.clipboard.readText()), '/rothcold-connect');
  const entry = page.getByLabel('Hermes connection code');
  await entry.fill('BAD!');
  await page.getByRole('button', { name: 'Connect', exact: true }).click();
  await page.getByRole('status').filter({ hasText: 'Enter the 8-character code' }).waitFor();
  assert.equal((await calls(page)).length, 0);
  await entry.fill('ABCD2345');
  await page.getByRole('button', { name: 'Connect', exact: true }).click();
  await page.getByRole('button', { name: 'Replace and connect' }).waitFor();
  assert.deepEqual((await calls(page)).map((call) => call.name), ['agent_pair_preview']);
  assert.match(await dialog.innerText(), /Fixture owner/);
  assert.ok(await dialog.evaluate((el) => el.scrollWidth <= document.documentElement.clientWidth));
  await page.keyboard.press('Escape');
  await dialog.waitFor({state:'hidden'});
  await launcher.click();
  await page.getByRole('dialog').waitFor();
  await page.getByRole('button', { name: 'Replace and connect' }).waitFor();
  assert.equal((await calls(page)).filter((call) => call.name === 'agent_pair_preview').length, 1);
  await page.getByRole('button', { name: 'Close' }).click();
  await page.waitForFunction(() => document.activeElement?.textContent.trim() === 'Connect Hermes');
});

test('mobile consent reviews the exact account and code and does not advance without receipts', async (t) => {
  const { page } = await browserPage(t, { viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true });
  await page.clock.install();
  await page.goto(`${origin}/connect#pair=ABCD-2345`);
  const confirm = page.getByRole('button', { name: 'Replace and connect' });
  await confirm.waitFor();
  assert.equal(page.url(), `${origin}/connect`);
  assert.match(await page.locator('main').innerText(), /Hermes · Test laptop.*Fixture owner/);
  assert.match(await page.locator('main').innerText(), /ABCD-2345/);
  assert.ok(await page.locator('main').evaluate((el) => el.scrollWidth <= document.documentElement.clientWidth));
  assert.deepEqual((await calls(page)).map((call) => call.name), ['agent_pair_preview']);
  const appearances = [];
  for (const colorScheme of ['light', 'dark']) {
    await page.emulateMedia({ colorScheme });
    const warning = page.getByText('The current agent keeps working', { exact: false });
    const palette = await warning.evaluate((el) => {
      const { color, backgroundColor } = getComputedStyle(el);
      const luminance = (rgb) => rgb.match(/[\d.]+/g).slice(0, 3).reduce((value, channel, i) => {
        const c = Number(channel) / 255;
        return value + [0.2126, 0.7152, 0.0722][i] * (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
      }, 0);
      const samples = [luminance(color), luminance(backgroundColor)];
      return { color, backgroundColor, contrast: (Math.max(...samples) + 0.05) / (Math.min(...samples) + 0.05) };
    });
    assert.ok(palette.contrast >= 4.5, `${colorScheme} replacement warning contrast`);
    appearances.push(palette.color);
    if (process.env.SHOTS) {
      await mkdir(process.env.SHOTS, { recursive: true });
      await page.screenshot({ path: path.join(process.env.SHOTS, `pairing-mobile-${colorScheme}.png`) });
    }
  }
  assert.notEqual(...appearances);
  await confirm.focus();
  await page.keyboard.press('Enter');
  await page.getByRole('heading', { name: 'Allowed. Waiting for Hermes to connect…' }).waitFor();
  assert.equal(await page.getByRole('link', { name: 'Send your first task' }).count(), 0);
  assert.deepEqual((await calls(page))[1], {
    name: 'agent_pair_decide', fields: { user_code: 'ABCD-2345', generation: 'fixture-generation', decision: 'allow' },
  });
  await page.getByRole('button', { name: 'Cancel pairing' }).waitFor();
  await page.evaluate(() => { window.pairingFixture.status = 'connecting'; });
  await page.clock.runFor(5000);
  await page.getByRole('heading', { name: 'Hermes is connecting…' }).waitFor();
  assert.equal(await page.getByRole('button', { name: 'Cancel pairing' }).count(), 0);
  assert.equal(await page.getByRole('button', { name: /Check pairing result|Review pairing request/ }).count(), 0);
  assert.equal(await page.getByRole('link', { name: 'Send your first task' }).count(), 0);
  await page.getByRole('button', { name: 'Manage agent connection' }).waitFor();
  const progressReads = (await calls(page)).length;
  await page.clock.runFor(5000);
  assert.equal((await calls(page)).length, progressReads + 1, 'connecting keeps polling for readiness');
  await page.evaluate(() => { window.pairingFixture.status = 'connected'; });
  await page.clock.runFor(5000);
  await page.getByRole('heading', { name: 'Hermes connected' }).waitFor();
  assert.equal(await page.getByRole('link', { name: 'Send your first task' }).getAttribute('href'), '/#channel/general');
  assert.equal((await calls(page)).filter((call) => call.name === 'agent_pair_decide').length, 1);
});

test('the visible consent expires and removes the approval actions', async (t) => {
  const { page } = await browserPage(t);
  await page.clock.install();
  await page.goto(`${origin}/connect#pair=ABCD-9999`);
  const confirm = page.getByRole('button', { name: 'Replace and connect' });
  await confirm.waitFor();
  await page.clock.runFor(3000);
  await page.getByRole('heading', { name: 'Connection code expired' }).waitFor();
  assert.equal(await confirm.count(), 0);
  assert.deepEqual((await calls(page)).map((call) => call.name), ['agent_pair_preview']);
});

test('a spent code explains how to get a fresh one without approving either request', async (t) => {
  const { page } = await browserPage(t);
  await page.goto(`${origin}/connect#pair=ABCD-7777`);
  await page.getByText('For a new code, send /rothcold-connect in Hermes', { exact: false }).waitFor();
  if (process.env.SHOTS) {
    for (const width of [1100, 375]) {
      await page.setViewportSize({ width, height: 820 });
      await page.screenshot({ path: path.join(process.env.SHOTS, `spent-code-${width}.png`) });
    }
  }
  await page.getByRole('button', { name: 'Enter another code' }).click();
  await page.getByLabel('Hermes connection code').fill('ABCD2345');
  await page.getByRole('button', { name: 'Continue', exact: true }).click();
  await page.getByRole('button', { name: 'Replace and connect' }).waitFor();
  assert.deepEqual((await calls(page)).filter(call => call.name === 'agent_pair_preview').map(call => call.fields.user_code), ['ABCD-7777', 'ABCD-2345']);
  assert(!(await calls(page)).some(call => call.name === 'agent_pair_decide'));
});

test('an uncertain approval never retries and waiting alone does not confirm it', async (t) => {
  const { page } = await browserPage(t);
  await page.goto(`${origin}/connect#pair=ABCD-8888`);
  await page.getByRole('button', { name: 'Replace and connect' }).click();
  await page.getByRole('heading', { name: 'Connection not yet confirmed' }).waitFor();
  assert.equal(await page.getByRole('link', { name: 'Send your first task' }).count(), 0);
  assert.deepEqual((await calls(page)).map((call) => call.name), ['agent_pair_preview', 'agent_pair_decide', 'agent_pair_progress']);
  await page.getByRole('button', { name: 'Cancel pairing' }).click();
  await page.getByRole('heading', { name: 'Pairing cancelled' }).waitFor();
  assert.deepEqual((await calls(page)).at(-1), { name: 'agent_pair_cancel', fields: { user_code: 'ABCD-8888' } });
});

test('cancel racing activation checks the result without retrying and offers management', async (t) => {
  const { page } = await browserPage(t);
  await page.goto(`${origin}/connect#pair=ABCD-8888`);
  await page.getByRole('button', { name: 'Replace and connect' }).click();
  await page.getByRole('heading', { name: 'Connection not yet confirmed' }).waitFor();
  await page.evaluate(() => { window.pairingFixture.status = 'connecting'; });
  await page.getByRole('button', { name: 'Cancel pairing' }).click();
  await page.getByRole('heading', { name: 'Hermes is connecting…' }).waitFor();
  assert.equal(await page.getByRole('button', { name: 'Cancel pairing' }).count(), 0);
  assert.equal(await page.getByRole('button', { name: /Check pairing result|Review pairing request/ }).count(), 0);
  assert.deepEqual((await calls(page)).map((call) => call.name), [
    'agent_pair_preview', 'agent_pair_decide', 'agent_pair_progress', 'agent_pair_cancel', 'agent_pair_progress',
  ]);
  await page.getByRole('button', { name: 'Manage agent connection' }).click();
  await page.getByRole('heading', { name: 'Agent connection' }).waitFor();
  await page.getByText('Connected', { exact: true }).waitFor();
  assert.equal((await calls(page)).at(-1).name, 'agent_connection');
});

test('plain connect confirms disconnection of only the displayed connection generation', async (t) => {
  const { page } = await browserPage(t);
  await page.goto(`${origin}/connect`);
  await page.getByText('Connected', { exact: true }).waitFor();
  assert.deepEqual(await calls(page), [{ name: 'agent_connection', fields: {} }]);
  const disconnect = page.getByRole('button', { name: 'Disconnect', exact:true });
  await disconnect.click();
  const confirm = page.getByRole('button', { name: 'Confirm disconnect' });
  await confirm.waitFor();
  assert.equal((await calls(page)).length, 1, 'opening confirmation does not disconnect');
  await page.waitForFunction(() => document.activeElement?.textContent.trim() === 'Keep agent');
  await page.keyboard.press('Enter');
  assert.equal((await calls(page)).length, 1, 'keeping the agent does not disconnect');
  await disconnect.click();
  await confirm.click();
  await page.getByText('No agent is authorized for this workspace.', { exact: true }).waitFor();
  assert.deepEqual(await calls(page), [
    { name: 'agent_connection', fields: {} },
    { name: 'agent_disconnect', fields: { generation: 'fixture-grant' } },
    { name: 'agent_connection', fields: {} },
  ]);
});

test('Settings reflects the live instance, invalidates stale confirmation, and returns to setup after disconnect', async (t) => {
  const { page } = await browserPage(t);
  await page.clock.install();
  await page.goto(`${origin}/settings`);
  const disconnect = page.getByRole('button',{name:'Disconnect',exact:true});
  await page.getByText('Connected',{exact:true}).waitFor();
  await page.getByText('atlas-test',{exact:true}).waitFor();
  await page.getByText('2001:db8:1234:5678:9abc:def0:1234:5678',{exact:true}).waitFor();
  assert.equal(await page.getByRole('button',{name:'Connect Hermes',exact:true}).count(),0);
  await disconnect.click();
  await page.getByRole('button',{name:'Confirm disconnect'}).waitFor();
  await page.evaluate(() => {window.pairingFixture.generation='replacement';window.pairingFixture.presence='offline';});
  await page.clock.runFor(5100);
  await page.getByText('Offline',{exact:true}).waitFor();
  assert.equal(await page.getByRole('button',{name:'Confirm disconnect'}).count(),0);
  assert.equal((await calls(page)).filter(call=>call.name==='agent_disconnect').length,0);
  await disconnect.click();await page.getByRole('button',{name:'Confirm disconnect'}).click();
  await page.getByRole('button',{name:'Connect Hermes',exact:true}).waitFor();
  assert.deepEqual((await calls(page)).filter(call=>call.name==='agent_disconnect'),[{name:'agent_disconnect',fields:{generation:'replacement'}}]);
  assert.equal(await page.getByText('atlas-test',{exact:true}).count(),0);
});

test('typed code entry rejects malformed input and reviews pasted code before approval', async (t) => {
  const { page } = await browserPage(t);
  await page.goto(`${origin}/connect`);
  await page.getByRole('heading', { name: 'Agent connection' }).waitFor();
  const entry = page.getByLabel('Hermes connection code');
  const continueButton = page.getByRole('button', { name: 'Continue', exact: true });
  await entry.fill('ABCD-2345!!!!!!!!');
  await continueButton.click();
  await page.getByRole('status').filter({ hasText: 'Enter the 8-character code shown by Hermes.' }).waitFor();
  assert.deepEqual((await calls(page)).map((call) => call.name), ['agent_connection']);
  await entry.fill('ABCD2345');
  assert.equal(await entry.inputValue(), 'ABCD2345');
  if (process.env.SHOTS) {
    await mkdir(process.env.SHOTS, { recursive: true });
    for (const [size, width] of [['desktop', 1100], ['mobile', 375]]) {
      await page.setViewportSize({ width, height: 820 });
      for (const colorScheme of ['light', 'dark']) {
        await page.emulateMedia({ colorScheme });
        assert.ok(await entry.isVisible());
        await page.screenshot({ path: path.join(process.env.SHOTS, `typed-entry-${size}-${colorScheme}.png`) });
      }
    }
  }
  await continueButton.click();
  await page.getByRole('button', { name: 'Replace and connect' }).waitFor();
  assert.equal(new URL(page.url()).hash, '');
  assert.equal(new URL(page.url()).search, '');
  assert.equal(await page.evaluate(() => JSON.stringify(localStorage)), '{}');
  assert.deepEqual((await calls(page)).map((call) => call.name), ['agent_connection', 'agent_pair_preview']);
  assert.match(await page.locator('main').innerText(), /Hermes · Test laptop.*Fixture owner/);
  assert.match(await page.locator('main').innerText(), /ABCD-2345/);
});
