const assert = require('node:assert/strict');
const { createRequire } = require('node:module');
const { mkdir, readFile } = require('node:fs/promises');
const path = require('node:path');
const { test } = require('node:test');

// UI transitions only, with synthetic receipts. The joined Hosted fixtures cover the server.
const root = path.join(__dirname, '..', '..');
const fromWeb = createRequire(path.join(root, 'web', 'package.json'));
const fromVite = createRequire(fromWeb.resolve('vite/package.json'));
const { build } = fromVite('esbuild');
const { chromium } = require(process.env.PLAYWRIGHT_DIR || 'playwright');
const origin = 'https://knowledge.example.test';
const policy = "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self' blob:; media-src 'self' blob:; base-uri 'none'; frame-ancestors 'none'; form-action 'none'";

const fixture = build({
  absWorkingDir: root,
  entryPoints: ['web/tests/fixtures/knowledge-ui.tsx'],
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
        body: '<!doctype html><html lang="en"><meta name="viewport" content="width=device-width,initial-scale=1"><link rel="stylesheet" href="/knowledge-ui.css"><div id="root"></div><script defer src="/knowledge-ui.js"></script></html>',
      });
    }
  });
  return { page, context };
}

const calls = (page, type) =>
  page.evaluate((type) => window.knowledgeFixture.calls.filter((call) => call.type === type), type);

const rejectNextQuotaRequest = (page, type, code = 'limit') =>
  page.evaluate((error) => { window.knowledgeFixture.nextQuotaError = error; }, { type, code });

async function shot(page, name) {
  if (!process.env.SHOTS) return;
  await mkdir(process.env.SHOTS, { recursive: true });
  await page.screenshot({ path: path.join(process.env.SHOTS, `${name}.png`), fullPage: true });
}

async function openReadme(page) {
  await page.goto(origin);
  await openReadmeFromLibraries(page);
}

async function openReadmeFromLibraries(page) {
  await page.getByRole('button', { name: 'Open library', exact: true }).click();
  await page.getByRole('button', { name: 'work/', exact: true }).click();
  await page.getByRole('button', { name: 'README.md', exact: true }).click();
  await page.getByRole('button', { name: 'Edit', exact: true }).click();
  await page.locator('#knowledge-text').waitFor();
}

test('files open as documents, with a persistent tree and browser history', async (t) => {
  const { page } = await browserPage(t, { viewport: { width: 1280, height: 860 } });
  await page.goto(origin);
  await page.getByRole('button', { name: 'Open library', exact: true }).click();
  const tree = page.getByRole('region', { name: 'Files' });
  await tree.getByText('work/').click();
  const directory = await tree.elementHandle();
  await tree.getByText('README.md').click();
  const first = page.getByRole('heading', { name: 'Release work', exact: true });
  await first.waitFor();
  assert.ok(await directory.evaluate((node) => node.isConnected), 'opening a file replaced the directory');
  await shot(page, 'knowledge-reader-1280');
  const url = page.url();
  assert.match(url, /#knowledge\/file\/[^/]+\/work%2FREADME.md$/);
  assert.equal(await page.locator('#knowledge-text').count(), 0);
  assert.deepEqual(await calls(page, 'knowledge_log'), []);
  await tree.getByText('archive/').click();
  const archived = tree.locator('li').filter({ hasText: 'archive/' }).getByText('README.md');
  await archived.waitFor();
  const listings = await calls(page, 'knowledge_list');
  assert.deepEqual(listings.map(({fields}) => fields.path), ['', 'work', 'archive']);
  await page.setViewportSize({ width: 1280, height: 320 });
  const sidebar = page.locator('.knowledge-sidebar');
  await archived.evaluate((node) => node.scrollIntoView({ block: 'center' }));
  const offset = await sidebar.evaluate((node) => node.scrollTop);
  assert.ok(offset > 0);
  await archived.click();
  const second = page.getByRole('heading', { name: '2025 notes' });
  await second.waitFor();
  assert.equal(await sidebar.evaluate((node) => node.scrollTop), offset);
  assert.equal(await tree.getByRole('button', { expanded: true }).count(), 2);
  await page.goBack();
  await first.waitFor();
  assert.equal(page.url(), url);
  await page.goForward();
  await second.waitFor();
  assert.ok(await directory.evaluate((node) => node.isConnected));
  assert.deepEqual(await calls(page, 'knowledge_list'), listings, 'switching files reloaded the directory');
  await page.setViewportSize({ width: 1280, height: 860 });
  await tree.getByText('work/').click();
  await page.goBack();
  await first.waitFor();
  await tree.locator('li').filter({ hasText: 'work/' }).locator('[aria-current="page"]').waitFor();
  await page.goForward();
  await second.waitFor();
  await page.reload();
  await second.waitFor();
  await page.getByRole('button', { name: 'History', exact: true }).click();
  await page.getByRole('dialog').getByText('Add release gate').waitFor();
  await page.keyboard.press('Escape');
  await page.getByRole('button', { name: 'Edit', exact: true }).click();
  await tree.waitFor();
  await page.locator('#knowledge-text').fill('temporary edit');
  await page.getByRole('button', { name: 'Cancel', exact: true }).click();
  await second.waitFor();
  await page.setViewportSize({ width: 390, height: 844 });
  await tree.waitFor({state:'hidden'});
  await shot(page, 'knowledge-reader-mobile');
  await page.getByRole('button', { name: '← File tree' }).click();
  await tree.waitFor();
  await archived.waitFor();
  await shot(page, 'knowledge-file-tree-mobile');
  await page.goBack();
  await second.waitFor();
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
});

test('the document panel fills the workspace and centers the reading column', async (t) => {
  const { page } = await browserPage(t);
  await page.goto(origin);
  await page.getByRole('button', { name: 'Open library', exact: true }).click();
  const tree = page.getByRole('region', { name: 'Files' });
  await tree.getByText('work/').click();
  await tree.getByText('README.md').click();
  const reader = page.locator('.knowledge-reader');
  await reader.waitFor();
  for (const [width, colorScheme] of [[761, 'light'], [1280, 'light'], [1963, 'dark'], [2560, 'dark'], [390, 'light']]) {
    await page.setViewportSize({ width, height: 900 });
    await page.emulateMedia({ colorScheme });
    const layout = await reader.evaluate((article) => {
      const area = article.closest('.pane-scroll');
      const bounds = area.getBoundingClientRect();
      const nav = document.querySelector('.knowledge-sidebar').getBoundingClientRect();
      const style = getComputedStyle(area);
      const text = article.getBoundingClientRect();
      return {
        nav: nav.width, left: bounds.left, right: innerWidth - bounds.right, bottom: innerHeight - bounds.bottom,
        available: area.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight),
        centerOffset: text.left + text.width / 2 - (bounds.left + area.clientLeft + area.clientWidth / 2),
        textWidth: text.width, border: style.borderTopWidth,
        panel: style.backgroundColor, background: getComputedStyle(article.closest('.knowledge-workspace')).backgroundColor,
        overflow: document.documentElement.scrollWidth > innerWidth || area.scrollWidth > area.clientWidth,
      };
    });
    const expected = width <= 760 ? 0 : Math.min(320, Math.max(256, width * 0.16));
    assert.ok(Math.abs(layout.nav - expected) <= 1, `unexpected sidebar width at ${width}`);
    assert.ok(layout.left >= layout.nav && layout.left - layout.nav <= 24, `sidebar must be on the left at ${width}`);
    assert.ok(layout.right <= 24 && layout.bottom <= 24);
    assert.ok(Math.abs(layout.textWidth - Math.min(959, layout.available)) < 1, `reading width at ${width}`);
    assert.ok(Math.abs(layout.centerOffset) < 1, `reading column off center at ${width}`);
    assert.equal(layout.border, '1px');
    assert.notEqual(layout.panel, layout.background);
    assert.equal(layout.overflow, false);
    await shot(page, `knowledge-layout-${width}-${colorScheme}`);
  }
  await page.setViewportSize({ width: 1963, height: 900 });
  await page.getByRole('button', { name: 'Edit', exact: true }).click();
  assert.ok(await page.locator('#knowledge-text').evaluate((field) => field.clientWidth > 959));
});

test('same-named pages keep separate drafts without carrying editor state across files', async (t) => {
  const { page } = await browserPage(t, { viewport: { width: 1100, height: 820 }, colorScheme: 'dark' });
  await openReadme(page);
  const tree = page.getByRole('region', { name: 'Files' });
  const editor = page.locator('#knowledge-text');
  const edit = page.getByRole('button', { name: 'Edit', exact: true });
  await editor.fill('# Work draft');
  await tree.getByText('archive/').click();
  await tree.locator('li').filter({ hasText: 'archive/' }).getByText('README.md').click();
  await page.getByRole('heading', { name: '2025 notes' }).waitFor();
  assert.equal(await editor.count(), 0);
  await shot(page, 'knowledge-reader-dark');
  await edit.click();
  await editor.fill('# Archive draft');
  await page.goBack();
  await page.getByRole('heading', { name: 'Work draft' }).waitFor();
  await edit.click();
  assert.equal(await editor.inputValue(), '# Work draft');
  await page.goForward();
  await page.getByRole('heading', { name: 'Archive draft' }).waitFor();
  assert.deepEqual(await calls(page, 'knowledge_save'), []);
});

test('libraries separate Global, the bound Agent library and unbound ones', async (t) => {
  for (const colorScheme of ['light', 'dark']) {
    const { page } = await browserPage(t, { viewport: { width: 390, height: 844 }, colorScheme });
    await page.goto(origin);
    await page.getByText('Global library', { exact: true }).waitFor();
    await page.getByText('Current agent library', { exact: true }).waitFor();
    await page.getByText('Unbound agent libraries', { exact: true }).waitFor();
    // The empty bound library offers a new text, an import and its clone address.
    await page.getByRole('button', { name: 'New text', exact: true }).waitFor();
    await page.getByText('ssh://git@git.example.test:2222/00000000-0000-4000-8000-0000000000a2.git').waitFor();
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
    await shot(page, `knowledge-libraries-390-${colorScheme}`);
  }
});

test('search shows distinct timeout and rate limits and preserves the query for retry', async (t) => {
  const { page } = await browserPage(t, { viewport: { width: 1280, height: 860 } });
  await page.goto(origin);
  await page.getByRole('button', { name: 'Open library', exact: true }).click();
  const search = page.getByRole('region', { name: 'Search', exact: true });
  const query = search.getByRole('searchbox', { name: 'Search words' });
  await page.getByRole('button', { name: 'work/', exact: true }).waitFor();
  await shot(page, 'knowledge-browse-1280');
  const submit = search.getByRole('button', { name: 'Search', exact: true });
  await query.fill('release');
  for (const [code, message] of [
    ['limit', 'The search took too long. Use more specific words.'],
    ['rate_limited', 'Too many searches. Wait a moment and try again.'],
  ]) {
    await rejectNextQuotaRequest(page, 'knowledge_search', code);
    await submit.click();
    await search.getByRole('alert').filter({ hasText: message }).waitFor();
    assert.equal(await query.inputValue(), 'release');
    assert.equal(await search.getByRole('status').count(), 0);
  }
  await submit.click();
  await search.getByRole('status').filter({ hasText: '2 results' }).waitFor();
  assert.equal(await search.getByRole('alert').count(), 0);
  assert.deepEqual((await calls(page, 'knowledge_search')).map((call) => call.fields.query), [
    'release', 'release', 'release',
  ]);
});

test('a save rejected by a limit is not published and its draft survives reopening', async (t) => {
  const { page } = await browserPage(t, { viewport: { width: 1280, height: 860 } });
  await openReadme(page);
  await page.getByText('Published · commit 1111111', { exact: true }).waitFor();
  const draft = '# Release work\n\nKeep this draft.\n';
  const editor = page.locator('#knowledge-text');
  await editor.fill(draft);
  await rejectNextQuotaRequest(page, 'knowledge_save');
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await page.getByRole('alert').filter({ hasText: 'Workspace limit exceeded Nothing was published.' }).waitFor();
  await shot(page, 'knowledge-save-limit-1280');
  await page.getByText('Unpublished', { exact: true }).waitFor();
  assert.equal(await page.getByText('Published · commit 2222222', { exact: true }).count(), 0);
  assert.equal(await page.getByRole('button', { name: 'Retry save' }).count(), 0);
  assert.equal(await editor.inputValue(), draft);
  assert.equal((await calls(page, 'knowledge_save')).length, 1);

  await page.getByRole('button', { name: '← All libraries', exact: true }).click();
  await openReadmeFromLibraries(page);
  assert.equal(await editor.inputValue(), draft);
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await page.getByText('Published · commit 2222222', { exact: true }).waitFor();
  const [rejected, saved] = await calls(page, 'knowledge_save');
  assert.notEqual(saved.fields.request, rejected.fields.request);
  assert.deepEqual(saved.fields.changes, rejected.fields.changes);
});

test('an explicit save sends one request; a lost receipt retries the same request ID', async (t) => {
  const { page } = await browserPage(t, { viewport: { width: 1280, height: 860 } });
  await openReadme(page);
  await page.getByText('Published · commit 1111111').waitFor();
  await page.locator('#knowledge-text').fill('# Release work\n\nNew gate.\n');
  await page.getByText('Unpublished', { exact: true }).waitFor();
  assert.deepEqual(await calls(page, 'knowledge_save'), []);
  await page.evaluate(() => {
    window.knowledgeFixture.dropSave = true;
  });
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await page.getByRole('button', { name: 'Retry save' }).click();
  await page.getByText('Published · commit 2222222').waitFor();
  const saves = await calls(page, 'knowledge_save');
  assert.equal(saves.length, 2);
  assert.equal(saves[0].fields.request, saves[1].fields.request);
  assert.deepEqual(saves[0].fields, saves[1].fields);
  assert.equal(saves[0].fields.base, '1111111111111111111111111111111111111111');
  assert.deepEqual(saves[0].fields.changes, [
    { op: 'write', path: 'work/README.md', content: { type: 'inline', text: '# Release work\n\nNew gate.\n' } },
  ]);
  await shot(page, 'knowledge-editor-published');
});

test('a second edit starts from the published merge, not the submitted draft', async (t) => {
  const { page } = await browserPage(t, { viewport: { width: 1280, height: 860 } });
  await openReadme(page);
  const editor = page.locator('#knowledge-text');
  const draft = '# My edit\n\nOriginal paragraph.\n';
  const merged = `${draft}\nPeer edit.\n`;
  await editor.fill(draft);
  await page.evaluate(() => {
    window.knowledgeFixture.readback = new Promise((resolve) => { window.releaseMerge = resolve; });
  });
  const save = page.getByRole('button', { name: 'Save', exact: true });
  await save.click();
  await page.waitForFunction(() => window.knowledgeFixture.calls.filter(c => c.type === 'knowledge_read').length === 2);
  const [, read] = await calls(page, 'knowledge_read');
  assert.equal(read.fields.commit, '2'.repeat(40));
  assert.equal(await page.getByRole('button', { name: 'Edit', exact: true }).count(), 0);
  await page.evaluate((text) => window.releaseMerge(text), merged);
  await page.locator('.knowledge-reader').getByText('Peer edit.').waitFor();
  await shot(page, 'knowledge-merged-1280');
  const cached = await page.evaluate(({ library, path }) => new Promise((resolve, reject) => {
    const db = indexedDB.open('rothcold-workspace-offline');
    db.onerror = () => reject(db.error);
    db.onsuccess = () => {
      const get = db.result.transaction('cache').objectStore('cache').get(['fixture', 'fixture-device', `file:${library}:${path}`]);
      get.onsuccess = () => resolve(get.result);
      db.result.close();
    };
  }), read.fields);
  assert.equal(cached.file.commit, read.fields.commit);
  assert.equal(cached.text, merged);
  await page.getByRole('button', { name: 'Edit', exact: true }).click();
  assert.equal(await editor.inputValue(), merged);
  assert.ok(await save.isDisabled());
  await editor.fill(`${await editor.inputValue()}Follow-up.`);
  await save.click();
  await page.waitForFunction(() => window.knowledgeFixture.calls.filter(c => c.type === 'knowledge_save').length === 2);
  const [, second] = await calls(page, 'knowledge_save');
  assert.equal(second.fields.base, read.fields.commit);
  assert.equal(second.fields.changes[0].content.text, `${merged}Follow-up.`);
});

test('a failed read after a confirmed save can retry only the read', async (t) => {
  const { page } = await browserPage(t, { viewport: { width: 390, height: 844 }, colorScheme: 'dark' });
  await openReadme(page);
  await page.locator('#knowledge-text').fill('My draft');
  await page.evaluate(() => { window.knowledgeFixture.readback = Promise.resolve('Merged document'); });
  await rejectNextQuotaRequest(page, 'knowledge_read');
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  const retry = page.getByRole('button', { name: 'Retry read' });
  await retry.waitFor({ timeout: 5000 });
  assert.equal(await page.getByRole('button', { name: /^(Retry save|Edit|Save)$/ }).count(), 0);
  assert.equal(await page.locator('.knowledge-reader').count(), 0);
  await shot(page, 'knowledge-retry-read-390');
  await retry.click();
  await page.locator('.knowledge-reader').getByText('Merged document').waitFor();
  assert.equal((await calls(page, 'knowledge_save')).length, 1);
  assert.deepEqual((await calls(page, 'knowledge_read')).map(c => c.fields.commit), [undefined, '2'.repeat(40), '2'.repeat(40)]);
});

test('text that does not fit one Noise record is staged first', async (t) => {
  const { page } = await browserPage(t, { viewport: { width: 1280, height: 860 } });
  await openReadme(page);
  // More UTF-8 bytes than one record holds, but fewer UTF-16 units. Keep the lines few and long:
  // fill uses Chromium's insertText, which edits once per line, so 6000 lines take about 30 s.
  const text = `${'发布规范'.repeat(100)}\n`.repeat(60);
  await page.locator('#knowledge-text').fill(text);
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await page.getByText('Published · commit 2222222').waitFor();
  const [upload] = await calls(page, 'knowledge_upload');
  assert.equal(upload.fields.purpose, 'text');
  assert.equal(upload.fields.size, Buffer.byteLength(text));
  const [save] = await calls(page, 'knowledge_save');
  assert.equal(save.fields.changes[0].content.type, 'staged');
});

test('Settings 10 rejects private keys in the browser and adds a public key', async (t) => {
  const { page } = await browserPage(t, { viewport: { width: 390, height: 844 } });
  await page.goto(`${origin}/?view=keys`);
  const input = page.getByLabel('Public key', { exact: true });
  await input.fill('-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAA\n');
  await page.getByText('This is a private key. Upload only the .pub public key.').waitFor();
  assert.equal(await input.inputValue(), '');
  await page.locator('#git-key-file').setInputFiles({
    name: 'id_ed25519',
    mimeType: 'text/plain',
    buffer: Buffer.from('-----BEGIN OPENSSH PRIVATE KEY-----\n'),
  });
  await page.getByText('This is a private key. Upload only the .pub public key.').waitFor();
  assert.deepEqual(await calls(page, 'knowledge_add_key'), []);
  const key = 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA desk@example.invalid';
  await input.fill(key);
  await page.getByRole('button', { name: 'Add key', exact: true }).click();
  await page.getByText('2 of 10').waitFor();
  const [added] = await calls(page, 'knowledge_add_key');
  assert.equal(added.fields.public_key, key);
  assert.match(added.fields.request, /^[0-9a-f-]{36}$/);
  await shot(page, 'knowledge-git-keys-390');
});

test('Settings 10 reports a public key limit without adding the rejected key', async (t) => {
  const { page } = await browserPage(t, { viewport: { width: 390, height: 844 } });
  await page.goto(`${origin}/?view=keys`);
  const input = page.getByLabel('Public key', { exact: true });
  const key = 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA quota@example.invalid';
  await page.getByText('1 of 10', { exact: true }).waitFor();
  await input.fill(key);
  await rejectNextQuotaRequest(page, 'knowledge_add_key');
  await page.getByRole('button', { name: 'Add key', exact: true }).click();
  await page.getByRole('alert').filter({ hasText: 'You can add up to 10 keys. Remove one first.' }).waitFor();
  assert.equal(await page.locator('#git-public-key').inputValue(), key);
  await shot(page, 'knowledge-key-limit-390');
  assert.equal(await page.getByText('1 of 10', { exact: true }).isVisible(), true);
  assert.equal(await page.getByText('quota@example.invalid', { exact: true }).count(), 0);
  const [rejected] = await calls(page, 'knowledge_add_key');
  assert.equal(rejected.fields.public_key, key);
});

test('pairing requires a library choice and confirms replacing a bound one', async (t) => {
  const { page } = await browserPage(t, { viewport: { width: 1280, height: 900 } });
  await page.goto(`${origin}/?view=pair`);
  const allow = page.getByRole('button', { name: 'Replace and connect', exact: true });
  await allow.waitFor();
  assert.equal(await allow.isDisabled(), true);
  await page.getByRole('radio', { name: /Link an existing Agent library/ }).click();
  await page.getByRole('radio', { name: /Hermes · atlas-test/ }).click();
  await page.getByText('This library is bound to the current agent.', { exact: false }).waitFor();
  await page.getByRole('button', { name: 'Replace binding and connect', exact: true }).click();
  const [decide] = await calls(page, 'agent_pair_decide');
  assert.deepEqual(decide.fields.library, {
    type: 'existing',
    id: '00000000-0000-4000-8000-0000000000a2',
    replace: true,
  });
});

test('an import preview confirms once or cancels without a write', async (t) => {
  const { page } = await browserPage(t, { viewport: { width: 1280, height: 860 } });
  await page.goto(origin);
  await page.getByRole('button', { name: 'Import', exact: true }).click();
  await page.locator('#knowledge-zip').setInputFiles({ name: 'notes.zip', mimeType: 'application/zip', buffer: Buffer.from('PK') });
  await page.getByText('2 text files').waitFor();
  await page.getByText('Link target not found').waitFor();
  await page.getByText('Binary file').waitFor();
  await page.getByRole('button', { name: 'Show more entries' }).click();
  await page.getByText('Executable mode').waitFor();
  await page.getByRole('button', { name: 'Confirm import' }).click();
  await page.getByText('Imported as one commit').waitFor();
  const confirms = await calls(page, 'knowledge_import_confirm');
  assert.equal(confirms.length, 1);
  assert.equal(confirms[0].fields.preview, 'preview-1');
  assert.deepEqual(await calls(page, 'knowledge_import_cancel'), []);
});

test('an import limit does not report success or discard the reviewed preview', async (t) => {
  const { page } = await browserPage(t, { viewport: { width: 1280, height: 860 } });
  await page.goto(origin);
  await page.getByRole('button', { name: 'Import', exact: true }).click();
  await page.locator('#knowledge-zip').setInputFiles({ name: 'notes.zip', mimeType: 'application/zip', buffer: Buffer.from('PK') });
  const confirm = page.getByRole('button', { name: 'Confirm import' });
  await confirm.waitFor();
  await rejectNextQuotaRequest(page, 'knowledge_import_confirm');
  await confirm.click();
  await page.getByRole('alert').filter({ hasText: 'Workspace limit exceeded' }).waitFor();
  assert.equal(await page.getByText('Imported as one commit').count(), 0);
  assert.equal(await page.getByText('2 text files').isVisible(), true);
  const [rejected] = await calls(page, 'knowledge_import_confirm');
  assert.equal(rejected.fields.preview, 'preview-1');

  await confirm.click();
  await page.getByText('Imported as one commit').waitFor();
  const [, confirmed] = await calls(page, 'knowledge_import_confirm');
  assert.equal(confirmed.fields.preview, rejected.fields.preview);
  assert.notEqual(confirmed.fields.request, rejected.fields.request);
});

const debugLines = (line5, line10) => {
  const lines = Array.from({ length: 18 }, (_, index) => `Line ${index + 1}`);
  lines[4] = line5;
  lines[9] = line10;
  return `${lines.join('\n')}\n`;
};
const c2 = '2222222222222222222222222222222222222222';

test('region choices are merged by the server; publish needs a reviewed preview of every changed file', async (t) => {
  const { page } = await browserPage(t, { viewport: { width: 1280, height: 900 } });
  await page.goto(origin);
  await page.getByRole('button', { name: 'Pending (3)', exact: true }).click();
  await page.getByRole('button', { name: 'Resolve', exact: true }).click();
  // One exact region for line 5; the Agent's clean change on line 10 is not a region.
  await page.getByText('Conflict 1 of 1 · line 5').waitFor();
  await page.getByRole('button', { name: 'Use current published', exact: true }).click();
  await page.getByRole('button', { name: 'Save chosen regions', exact: true }).click();
  await page.getByText('Resolved: chosen regions').waitFor();
  const resolves = await calls(page, 'knowledge_resolve_file');
  assert.deepEqual(resolves.map((call) => call.fields), [
    { id: 'conflict-1', path: 'notes/debug.md', current: c2, resolution: { type: 'regions', choices: ['current'] } },
  ]);
  // The result is the server's text: line 5 from main and the Agent's line 10 kept.
  const result = page.getByLabel('Result · edit by hand');
  await page.waitForFunction(
    (expected) => document.getElementById('knowledge-manual-notes/debug.md')?.value === expected,
    debugLines('Cache key: v1 in staging', 'Owner: platform team'),
  );
  assert.match(await result.inputValue(), /^Owner: platform team$/m);
  assert.deepEqual(await calls(page, 'knowledge_upload'), []);
  await shot(page, 'knowledge-conflict-regions');

  await page.getByRole('button', { name: /notes\/cache\.md/ }).click();
  await page.getByRole('button', { name: 'Keep modified file', exact: true }).click();
  await page.getByText('Conflicting files · 2 of 2 resolved').waitFor();
  const publish = page.getByRole('button', { name: 'Publish', exact: true });
  assert.equal(await publish.isDisabled(), true);
  assert.deepEqual(await calls(page, 'knowledge_conflict_preview'), []);

  await page.getByRole('button', { name: 'Review final result', exact: true }).click();
  await page.getByText('Final result · 3 changed files').waitFor();
  const [changes] = await calls(page, 'knowledge_changes');
  assert.deepEqual(changes.fields, {
    library: '00000000-0000-4000-8000-0000000000a3',
    base: c2,
    head: '5555555555555555555555555555555555555555',
  });
  // b.md had no conflict: only the Agent changed it, and the server merged it.
  const merged = page.getByRole('button', { name: /b\.md/ }).filter({ hasText: 'Merged automatically' });
  await merged.waitFor();
  await merged.click();
  await page.getByText('Agent notes, revised by the Agent').waitFor();
  const diffs = await calls(page, 'knowledge_diff');
  assert.deepEqual(diffs.at(-1).fields, {
    library: '00000000-0000-4000-8000-0000000000a3',
    base: c2,
    head: '5555555555555555555555555555555555555555',
    path: 'b.md',
  });
  await shot(page, 'knowledge-conflict-final-review');

  // Another device changed a draft: the server refuses the old preview.
  await page.evaluate(() => {
    window.knowledgeFixture.failPublish = true;
  });
  await publish.click();
  await page.getByText('Nothing was published. Review the new result, then publish again.').waitFor();
  const again = page.getByRole('button', { name: 'Publish new result', exact: true });
  await again.waitFor();
  assert.equal((await calls(page, 'knowledge_conflict_preview')).length, 2);
  let publishes = await calls(page, 'knowledge_publish_resolution');
  assert.equal(publishes.length, 1);
  assert.equal(publishes[0].fields.current, c2);
  assert.equal(publishes[0].fields.preview, '5555555555555555555555555555555555555555');
  await page.getByText('Final result · 3 changed files').waitFor();

  await again.click();
  await page.getByText('Published. main @ 4444444.').waitFor();
  publishes = await calls(page, 'knowledge_publish_resolution');
  assert.equal(publishes.length, 2);
  assert.equal(publishes[1].fields.preview, '6666666666666666666666666666666666666666');
  assert.notEqual(publishes[1].fields.request, publishes[0].fields.request);
});

test('a choice made before main moved is refused; the file reloads against the new main', async (t) => {
  const c7 = '7777777777777777777777777777777777777777';
  const { page } = await browserPage(t, { viewport: { width: 1280, height: 900 } });
  await page.goto(origin);
  await page.getByRole('button', { name: 'Pending (3)', exact: true }).click();
  await page.getByRole('button', { name: 'Resolve', exact: true }).click();
  await page.getByText('Current published · 2222222').waitFor();
  await page.getByRole('button', { name: 'Use current published', exact: true }).click();
  // Another device publishes to main while the file is open.
  await page.evaluate((commit) => {
    window.knowledgeFixture.current = commit;
  }, c7);
  await page.getByRole('button', { name: 'Save chosen regions', exact: true }).click();
  await page.getByText('The library changed before this file was saved. Nothing was saved; review the file again.').waitFor();
  await page.getByText('Current published · 7777777').waitFor();
  await page.getByText('Cache key: v2 in staging', { exact: true }).waitFor();
  await page.getByText('Conflicting files · 0 of 2 resolved').waitFor();
  // The reloaded file starts without a choice.
  assert.equal(await page.getByRole('button', { name: 'Save chosen regions', exact: true }).isDisabled(), true);
  await shot(page, 'knowledge-conflict-file-stale');

  await page.getByRole('button', { name: 'Use current published', exact: true }).click();
  await page.getByRole('button', { name: 'Save chosen regions', exact: true }).click();
  await page.getByText('Resolved: chosen regions').waitFor();
  const resolves = await calls(page, 'knowledge_resolve_file');
  assert.deepEqual(resolves.map((call) => call.fields.current), [c2, c7]);
  assert.equal(await page.getByText('Nothing was saved; review the file again.', { exact: false }).count(), 0);
});

test('a preview after main moved is refused; the expired region choice is asked for again', async (t) => {
  const c7 = '7777777777777777777777777777777777777777';
  const { page } = await browserPage(t, { viewport: { width: 1280, height: 900 } });
  await page.goto(origin);
  await page.getByRole('button', { name: 'Pending (3)', exact: true }).click();
  await page.getByRole('button', { name: 'Resolve', exact: true }).click();
  await page.getByRole('button', { name: 'Use current published', exact: true }).click();
  await page.getByRole('button', { name: 'Save chosen regions', exact: true }).click();
  await page.getByText('Resolved: chosen regions').waitFor();
  await page.getByRole('button', { name: /notes\/cache\.md/ }).click();
  await page.getByRole('button', { name: 'Keep modified file', exact: true }).click();
  await page.getByText('Conflicting files · 2 of 2 resolved').waitFor();
  // A Git push moves main before the owner reviews the result.
  await page.evaluate((commit) => {
    window.knowledgeFixture.current = commit;
  }, c7);
  await page.getByRole('button', { name: 'Review final result', exact: true }).click();
  await page.getByText('The library changed; review this file again').waitFor();
  // The whole-file choice stays; the region choice made on the older main is asked for again.
  await page.getByText('Conflicting files · 1 of 2 resolved').waitFor();
  await page.getByText('main moved to 7777777.', { exact: false }).waitFor();
  assert.equal(await page.getByRole('button', { name: 'Publish', exact: true }).isDisabled(), true);
  assert.equal((await calls(page, 'knowledge_changes')).length, 0);
});

test('an attachment uploads to the library and inserts a Markdown link at the cursor', async (t) => {
  const { page } = await browserPage(t, { viewport: { width: 1280, height: 860 } });
  await openReadme(page);
  const editor = page.locator('#knowledge-text');
  await editor.fill('Intro\n\nEnd\n');
  await editor.evaluate((area) => area.setSelectionRange(7, 7));
  const picker = page.getByLabel('Choose a file to attach');
  await picker.setInputFiles({ name: 'chart [v2]\\.png', mimeType: 'image/png', buffer: Buffer.from([0x89, 0x50, 0x4e, 0x47]) });
  const id = '00000000-0000-4000-8000-0000000000c1';
  const image = `![chart \\[v2\\]\\\\.png](mimir://attachment/${id})`;
  await page.waitForFunction((text) => document.getElementById('knowledge-text').value === text, `Intro\n\n${image}End\n`);
  // The cursor follows the inserted link, so the next attachment lands after it.
  await picker.setInputFiles({ name: 'report.pdf', mimeType: 'application/pdf', buffer: Buffer.from('%PDF-1.7') });
  const link = `[report.pdf](mimir://attachment/${id})`;
  await page.waitForFunction((text) => document.getElementById('knowledge-text').value === text, `Intro\n\n${image}${link}End\n`);
  const uploads = await calls(page, 'knowledge_upload');
  assert.deepEqual(uploads.map((call) => [call.fields.library, call.fields.purpose]), [
    ['00000000-0000-4000-8000-0000000000a1', 'attachment'],
    ['00000000-0000-4000-8000-0000000000a1', 'attachment'],
  ]);
  await page.getByText('Unpublished', { exact: true }).waitFor();
  assert.deepEqual(await calls(page, 'knowledge_save'), []);
  await shot(page, 'knowledge-editor-attachment');
});

test('a proposal to an empty global library shows every file as added and approves against ""', async (t) => {
  const { page } = await browserPage(t, { viewport: { width: 390, height: 844 } });
  await page.goto(origin);
  await page.getByRole('button', { name: 'Pending (3)', exact: true }).click();
  await page.getByRole('button', { name: 'Review', exact: true }).click();
  await page.getByText('No main yet (empty library)').waitFor();
  await page.getByText('Approving creates main from proposal 3333333', { exact: false }).waitFor();
  const [changes] = await calls(page, 'knowledge_changes');
  assert.equal(changes.fields.base, '');
  assert.equal(changes.fields.head, '3333333333333333333333333333333333333333');
  const added = page.getByLabel('Changed paths').getByText('Added', { exact: true });
  await added.first().waitFor();
  assert.equal(await added.count(), 2);
  assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
  await shot(page, 'knowledge-proposal-empty-390');
  await page.getByRole('button', { name: 'Approve', exact: true }).click();
  await page.getByText('Approved. main @ 3333333 now includes the proposal.').waitFor();
  const [decide] = await calls(page, 'knowledge_decide_proposal');
  assert.equal(decide.fields.current, '');
  assert.equal(decide.fields.decision, 'approve');
});
