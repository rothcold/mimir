// Built Web app + real loopback Noise server. Only the runtime peers are synthetic.
const assert = require('node:assert/strict');
const { setTimeout: wait } = require('node:timers/promises');

module.exports = async function multiAgent(page, origin, screenshots) {
  const button = (name) => page.getByRole('button', {name, exact: true});
  async function post(path, body, token, connection) {
    const headers = {Origin: origin, 'Content-Type': 'application/json'};
    if (token) headers.Authorization = `Bearer ${token}`;
    if (connection) headers['X-Rothcold-Connection'] = connection;
    const response = await fetch(origin + path, {
      method: 'POST', headers, body: JSON.stringify(body), redirect: 'error', signal: AbortSignal.timeout(8000),
    });
    assert.equal(response.status, 200, `${path}: ${response.status}`);
    return response.json();
  }
  async function pair(username, name) {
    const features = ['chat', 'history'];
    const started = await post('/pair/v2/start', {backend:'hermes', host:`${username}.fixture.invalid`, features});
    await button('Add agent').click();
    await page.getByLabel('Pairing code').fill(started.user_code);
    await button('Review connection').click();
    await page.getByLabel('Display name').fill(name);
    await page.getByLabel('Username', {exact:true}).fill(username);
    await button('Approve connection').click();
    await page.getByText(/Approved\. Waiting/).waitFor();
    await wait(started.interval * 1000);
    const {integration_token: token} = await post('/pair/v2/poll', {}, started.device_code);
    const call = (op, fields) => post('/integration/v2/agent', {op, ...fields}, token, binding.connection);
    const binding = await post('/integration/v2/agent', {op:'connect', features}, token);
    assert.equal(binding.op, 'connected');
    await call('claim');
    await page.getByText(/Connection activated/).waitFor();
    await page.getByRole('dialog').getByRole('button', {name:'Close', exact:true}).first().click();
    const profile = page.locator(`a[href="#agents/${binding.agent}"]`);
    await profile.waitFor();
    return {call, profile};
  }
  await page.getByRole('link', {name:'Agents', exact:true}).click();
  const atlas = await pair('atlas', 'Atlas');
  const brook = await pair('brook', 'Brook');
  await screenshots(page, 'multi-agent-directory');
  await atlas.profile.click();
  await button('Message').click();
  const composer = page.locator('#text[contenteditable=true]');
  await composer.fill('Keep these draft figures private');
  await button('Mention an agent').click();
  await page.locator('.ma-option').filter({hasText:'brook'}).click();
  await button('Send message').click();
  await page.getByLabel('Title', {exact:true}).fill('Quarterly planning');
  await page.getByLabel('Your summary').fill('Check the public milestones.');
  const thread = page.locator('#turns');
  await thread.getByRole('button', {name:'New category', exact:true}).click();
  await thread.getByLabel('New category', {exact:true}).fill('Planning');
  assert.equal((await brook.call('claim')).op, 'idle');
  await screenshots(page, 'multi-agent-handoff');
  await button('Create thread').click();
  await page.locator('#thread-heading').filter({hasText:'Quarterly planning'}).waitFor();
  assert.equal((await atlas.call('claim')).op, 'idle');
  const {task} = await brook.call('claim');
  assert.equal(task.handoff_summary, true);
  assert.equal(task.text, 'Check the public milestones.');
  assert.equal(new URL(page.url()).hash, `#${task.chat}`);
  const receipt = {delivery:task.delivery, claim:task.claim};
  await brook.call('admit', receipt);
  await brook.call('finish', {...receipt, result:{kind:'reply', text:'The public milestones are ready.'}});
  await page.locator('article').getByText('The public milestones are ready.').waitFor();
  assert.equal(await page.getByText('Keep these draft figures private').count(), 0);
  await screenshots(page, 'multi-agent-thread');
  await page.reload();
  await page.locator('article').getByText('The public milestones are ready.').waitFor();
  assert.equal((await brook.call('claim')).op, 'idle');
  console.log('Chromium multi-agent passed: device pairing, manual DM handoff, independent claims, reply and restore');
};
