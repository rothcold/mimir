// Built Web app + real loopback Noise server. Only the runtime peers are synthetic.
const assert = require('node:assert/strict');
const { setTimeout: wait } = require('node:timers/promises');

module.exports = async function multiAgent(page, origin, screenshots, hostedPost) {
  const button = (name) => page.getByRole('button', {name, exact: true});
  async function post(path, body, token, connection) {
    if (hostedPost) return hostedPost(path, body, token, connection);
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
    if (hostedPost) features.push('knowledge');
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
    const hello = () => post('/integration/v2/knowledge', {op:'hello', features:['knowledge_v1']}, token, binding.connection);
    return {call, profile, hello};
  }
  await page.getByRole('link', {name:'Agents', exact:true}).click();
  const atlas = await pair('atlas', 'Atlas');
  const brook = await pair('brook', 'Brook');
  await screenshots(page, 'multi-agent-directory');
  if (hostedPost) {
    for (const agent of [brook, atlas]) {
      await agent.profile.click();
      assert.equal((await agent.hello()).status, 'disabled');
      await button('Allow knowledge access').click();
      await button('Regenerate keypair').waitFor();
      await page.getByRole('link', {name:'All agents'}).click();
    }
  }
  await atlas.profile.click();
  if (hostedPost) {
    const before = await atlas.hello();
    const other = await brook.hello();
    assert.ok(before.request_id && other.request_id && before.request_id !== other.request_id);
    await button('Regenerate keypair').click();
    await button('Cancel').click();
    assert.equal((await atlas.hello()).request_id, before.request_id);
    await button('Regenerate keypair').click();
    await button('Revoke and regenerate').click();
    await page.getByText('New Git key requested.').waitFor();
    const next = await atlas.hello();
    assert.ok(next.request_id && next.request_id !== before.request_id);
    assert.deepEqual(next.git, before.git);
    assert.equal((await brook.hello()).request_id, other.request_id);
    await screenshots(page, 'multi-agent-knowledge');
    await button('Revoke knowledge access').click();
    await button('Allow knowledge access').waitFor();
    assert.equal((await atlas.hello()).status, 'disabled');
    assert.equal((await brook.hello()).request_id, other.request_id);
    console.log('Hosted multi-agent passed: HTTPS runtime pairing, independent knowledge grants and Git key rotation');
  } else {
    assert.equal(await button('Regenerate keypair').count(), 0);
    assert.equal(await page.getByRole('link', {name:'Open library'}).count(), 0);
  }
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
