const assert = require('node:assert/strict');
const path = require('node:path');

const canvas = {light:'rgb(247, 248, 250)', dark:'rgb(19, 23, 28)'};

async function assertTheme(page, choice, effective) {
  const appearance = await page.locator('html').evaluate(el => {
    const {backgroundColor, colorScheme} = getComputedStyle(el);
    return [el.dataset.theme, backgroundColor, colorScheme];
  });
  assert.deepEqual(appearance, [choice === 'system' ? undefined : choice, canvas[effective], choice === 'system' ? 'light dark' : choice]);
  const marks = await page.locator('.meridian-mark').evaluateAll(els => els.map(el => getComputedStyle(el).backgroundImage));
  for (const mark of marks) {
    const path = `/brand/icon-${effective}.svg`;
    const normalized = mark.replace(/\/assets\/[0-9a-f]{64}(?=\/brand\/)/, '');
    assert.equal(normalized, `url("${new URL(path, page.url())}")`);
  }
}

async function assertThemeFirstPaint(page, navigate, choice, effective) {
  let release;
  const app = new Promise(resolve => { release = resolve; });
  const holdApp = async route => { await app; await route.continue(); };
  await page.route('**/app.js', holdApp);
  try {
    const response = await navigate({waitUntil:'commit'});
    assert.match(response.headers()['content-security-policy'], /(?:^|;\s*)script-src 'self';/);
    await page.waitForFunction(() => performance.getEntriesByName('first-paint').length > 0);
    assert.equal(await page.locator('#root').textContent(), '', 'The application must not render before the paint check');
    await assertTheme(page, choice, effective);
  } finally {
    release();
    await page.waitForLoadState();
    await page.unroute('**/app.js', holdApp);
  }
}

async function assertContrast(page, checks) {
  const failures = await page.evaluate(checks => {
    function background(el) {
      for (let node = el; node; node = node.parentElement) {
        const color = getComputedStyle(node).backgroundColor;
        if (color !== 'rgba(0, 0, 0, 0)') return color;
      }
      throw new Error('Missing opaque background');
    }
    function luminance(color) {
      const channels = /^rgb\((\d+), (\d+), (\d+)\)$/.exec(color)?.slice(1);
      if (!channels) throw new Error(`Expected an opaque RGB color, got ${color}`);
      return channels.reduce((sum, channel, i) => {
        const s = Number(channel) / 255;
        return sum + [0.2126, 0.7152, 0.0722][i] * (s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4);
      }, 0);
    }
    return checks.flatMap(([selector, property = 'color', against = 'self', pseudo]) => {
      const el = [...document.querySelectorAll(selector)].find(el => el.getClientRects().length);
      if (!el) return [`${selector}: missing visible element`];
      const fg = getComputedStyle(el, pseudo).getPropertyValue(property);
      if (property === 'outline-color' && getComputedStyle(el).outlineStyle !== 'solid') return [`${selector}: missing focus outline`];
      const bg = background(against === 'parent' ? el.parentElement : el);
      const [low, high] = [luminance(fg), luminance(bg)].sort((a, b) => a - b);
      const ratio = (high + 0.05) / (low + 0.05);
      const threshold = property === 'color' ? 4.5 : 3;
      return ratio >= threshold ? [] : [`${selector} ${property}: ${fg} on ${bg} is ${ratio.toFixed(2)}:1 (< ${threshold}:1)`];
    });
  }, checks);
  assert.deepEqual(failures, []);
}

async function themeScreens(page, surface, checks, roles = []) {
  try {
    for (const theme of ['light','dark']) {
      await page.emulateMedia({colorScheme:theme});
      await assertTheme(page, 'system', theme);
      await assertContrast(page, checks);
      assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), `${surface} overflows horizontally`);
      for (const [selector, property, light, dark, pseudo] of roles) {
        const actual = await page.locator(selector).first().evaluate((el, [name, part]) => getComputedStyle(el, part).getPropertyValue(name), [property, pseudo]);
        const expected = (theme === 'light' ? light : dark).match(/../g).map(byte => Number.parseInt(byte, 16));
        if (expected.length === 4) expected[3] = Number((expected[3] / 255).toFixed(2));
        assert.equal(actual, `${expected.length === 4 ? 'rgba' : 'rgb'}(${expected.join(', ')})`, `${surface}: ${selector} ${property} in ${theme}`);
      }
      if (process.env.SHOTS) {
        const {width} = page.viewportSize();
        await page.screenshot({path:path.join(process.env.SHOTS, `theme-${theme}-${surface}-${width}.png`)});
      }
    }
  } finally {
    await page.emulateMedia({colorScheme:'dark'});
  }
}

async function checkAppearanceSettings(page, origin, connect = gate => gate.getByRole('button',{name:'Connect',exact:true}).click()) {
  const option = name => page.getByRole('radio', {name, exact:true});
  await option('System').waitFor();
  assert(await option('System').isChecked());
  const headings = page.locator('.settings-pane section[data-slot=card] > h2:first-child');
  const titles = await headings.allTextContents();
  assert.deepEqual(titles, ['01 / Connection', '02 / Appearance', '03 / Profile', '07 / Device sessions']);
  assert.equal(await headings.evaluateAll(nodes => new Set(nodes.map(el => getComputedStyle(el).font)).size), 1);
  assert.deepEqual(await page.locator('.settings-index button').allTextContents(), titles.map(s => s.replace(' / ', '')));
  await assertTheme(page, 'system', 'dark');
  await page.emulateMedia({colorScheme:'light'});
  await assertTheme(page, 'system', 'light');
  await option('System').focus();
  await page.keyboard.press('ArrowLeft');
  assert(await option('Dark').isChecked(), 'Radio keyboard selection wraps from System to Dark');
  await assertTheme(page, 'dark', 'dark');
  await page.emulateMedia({colorScheme:'dark'});
  await page.emulateMedia({colorScheme:'light'});
  await assertTheme(page, 'dark', 'dark');
  await assertThemeFirstPaint(page, options => page.reload(options), 'dark', 'dark');
  assert(await option('Dark').isChecked());
  await page.emulateMedia({colorScheme:'dark'});
  await option('Light').check();
  await assertTheme(page, 'light', 'light');
  await page.emulateMedia({colorScheme:'light'});
  await page.emulateMedia({colorScheme:'dark'});
  await assertTheme(page, 'light', 'light');
  await assertThemeFirstPaint(page, options => page.reload(options), 'light', 'light');
  assert(await option('Light').isChecked());

  const {origins} = await page.context().storageState();
  const {localStorage} = origins.find(entry => entry.origin === origin);
  const anonymous = await page.context().browser().newContext({
    viewport:{width:1100,height:800}, colorScheme:'dark', serviceWorkers:'block',
    storageState:{origins:[{origin,localStorage:localStorage.filter(item => item.name === 'rothcold-theme')}],cookies:[]},
  });
  try {
    const gate = await anonymous.newPage();
    await anonymous.route('**/*', route => new URL(route.request().url()).origin === origin ? route.continue() : route.abort());
    await assertThemeFirstPaint(gate, options => gate.goto(origin, options), 'light', 'light');
    await gate.getByRole('heading', {name:'Connect to a server'}).waitFor();
    await gate.evaluate(() => localStorage.removeItem('rothcold-theme'));
    await gate.reload();
    await gate.getByRole('heading', {name:'Connect to a server'}).waitFor();
    for (const width of [1100,375,740]) {
      await gate.setViewportSize({width,height:width === 740 ? 320 : 800});
      assert((await gate.getByRole('button',{name:'Connect',exact:true}).boundingBox()).y + 44 <= gate.viewportSize().height, 'Connect is visible without scrolling');
      await themeScreens(gate, 'connect', [
        ['#gate h1'], ['.plot-caption'], ['#gate .primary-action'], ['#gate .primary-action','border-top-color','parent'],
      ], [
        ['header','background-color','ffffff','1c2228'], ['header','border-bottom-color','d1d8df','38424b'],
        ['.survey-plate','background-color','eaf3f9','132630'],
        ['#gate .primary-action','background-color','005faf','66daff'],
      ]);
    }
    await gate.evaluate(() => localStorage.setItem('rothcold-theme', 'light'));
    await gate.reload();
    await gate.setViewportSize({width:1100,height:800});
    await connect(gate);
    await gate.getByLabel('Owner token').waitFor();
    await assertTheme(gate, 'light', 'light');
    await assertThemeFirstPaint(gate, options => gate.reload(options), 'light', 'light');
    await gate.getByLabel('Owner token').waitFor();
    await gate.evaluate(() => localStorage.removeItem('rothcold-theme'));
    await gate.emulateMedia({colorScheme:'light'});
    await assertThemeFirstPaint(gate, options => gate.reload(options), 'system', 'light');
    await gate.getByLabel('Owner token').waitFor();
    for (const width of [1100,375,740]) {
      await gate.setViewportSize({width,height:width === 740 ? 320 : 800});
      assert((await gate.getByRole('button',{name:'Open workspace'}).boundingBox()).y + 44 <= gate.viewportSize().height, 'Login is visible without scrolling');
      await themeScreens(gate, 'login', [['#gate h1'], ['#gate label'], ['#gate input','border-top-color','parent'], ['#gate .primary-action']]);
    }
  } finally {
    await anonymous.close();
  }

  await option('System').check();
  await assertTheme(page, 'system', 'dark');
  await page.emulateMedia({colorScheme:'light'});
  await assertTheme(page, 'system', 'light');
  await assertThemeFirstPaint(page, options => page.reload(options), 'system', 'light');
  assert(await option('System').isChecked());
  for (const width of [1100,375]) {
    await page.setViewportSize({width,height:800});
    await page.keyboard.press('Tab');
    await option('System').focus();
    await themeScreens(page, 'settings', [
      ['.command-settings'], ['.theme-picker legend'], ['[data-slot=radio-group-item][aria-checked=true]'],
      ['[data-slot=radio-group-item][aria-checked=true]','border-top-color','parent'], ['[data-slot=radio-group-item]:focus-visible','outline-color','parent'],
    ], [
      ['.settings-appearance','background-color','ffffff','1c2228'],
      ['[data-slot=radio-group-item][aria-checked=true]','background-color','e0eefa','193c4c'],
      ['[data-slot=radio-group-item]:focus-visible','outline-color','005497','82deff'],
    ]);
  }
  await page.setViewportSize({width:1100,height:800});
}

module.exports = { checkAppearanceSettings, themeScreens };
