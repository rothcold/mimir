import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { cpSync, existsSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { createServer as createTlsServer } from 'node:https';
import test from 'node:test';
import { setTimeout as delay } from 'node:timers/promises';

const device = 'synthetic-device-token';
const token = 'synthetic-integration-token';
const connection = 'synthetic-connection';
const claim = 'synthetic-claim';
const credential = 'state/mimir/fixture.json';

function cli(...args) {
  const child = spawn(process.execPath, ['--import', './loopback.mjs', '../node_modules/openclaw/openclaw.mjs', ...args]);
  let output = '';
  const append = chunk => { output += chunk; };
  child.stdout.on('data', append);
  child.stderr.on('data', append);
  const logs = () => {
    assert.ok(![device, token, connection, claim].some(secret => output.includes(secret)), 'secret in CLI output');
    return output.slice(-3000);
  };
  return { child, logs, done: once(child, 'exit') };
}

async function run(...args) {
  const { done, logs } = cli(...args);
  assert.equal((await done)[0], 0, logs());
  return logs();
}

async function serve(t, handler, tls = false) {
  const server = tls ? createTlsServer({ cert: readFileSync('cert.pem'), key: readFileSync('key.pem') }) : createServer();
  server.on('request', async (req, res) => {
    let data = '';
    for await (const chunk of req) data += chunk;
    const result = handler(req, res, JSON.parse(data));
    if (result) res.writeHead(200, { 'Content-Type': 'application/json' }).end(JSON.stringify(result));
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  t.after(() => { server.closeAllConnections(); server.close(); });
  return server.address().port;
}

test('pinned OpenClaw installation, login, real text turn, reconnect and revocation', { timeout: 480_000 }, async t => {
  assert.equal(process.cwd(), process.env.HOME, 'use script/test-openclaw');
  const events = [];
  const finals = [];
  let connects = 0;
  let claimed = 0;
  let revoked = false;
  const port = await serve(t, (req, res, body) => {
    const { headers, method, url } = req;
    assert.equal(method, 'POST');
    assert.equal(headers.host, `127.0.0.1:${port}`);
    assert.equal(headers.origin, undefined);
    if (url === '/pair/v2/start') {
      assert.equal(headers.authorization, undefined);
      assert.deepEqual(body, { backend: 'open_claw', host: 'test-host', features: ['chat', 'history'] });
      return { user_code: 'ABCD-WXYZ', device_code: device, interval: 1, expires_in: 60 };
    }
    if (url === '/pair/v2/poll') {
      assert.equal(headers.authorization, `Bearer ${device}`);
      assert.deepEqual(body, {});
      return { status: 'approved', integration_token: token };
    }
    assert.equal(url, '/integration/v2/agent');
    assert.equal(headers.authorization, `Bearer ${token}`);
    assert.equal(revoked, false, 'must stop on revocation');
    if (body.op === 'connect') {
      assert.equal(headers['x-rothcold-connection'], undefined);
      assert.deepEqual(body.features, ['chat', 'history']);
      assert.equal(statSync(credential).mode & 0o777, 0o600);
      if (++connects === 1) { res.destroy(); return; } // Lost activation receipt.
      return { op: 'connected', connection, agent: 'a1', generation: 'g1' };
    }
    assert.equal(headers['x-rothcold-connection'], connection);
    if (body.op === 'claim') {
      if (finals.length === 3) {
        revoked = true;
        res.writeHead(401).end();
        return;
      }
      if (claimed > finals.length) return { op: 'idle' };
      claimed++;
      return { op: 'task', task: { chat: claimed === 2 ? 'c2' : 'c1', round: `r${claimed}`,
        delivery: `d${claimed}`, claim: `${claim}-${claimed}`, text: `fixture-question-${claimed}`,
        ...(claimed === 2 && { parent: 'input' }),
        author: claimed === 2 ? 'other-agent' : null, mode: 'direct', attachments: [] } };
    }
    if (body.op === 'history') {
      const chat = claimed === 2 ? 'c2' : 'c1';
      assert.equal(body.chat, chat);
      const entry = { round: `r${claimed}`, origin: 'owner', author: null, attachments: [] };
      events.push('history');
      if (body.older === null) return { op: 'history', older: '91:12', items: [
        { ...entry, round: 'joined', id: 'joined', origin: 'invited', text: `joined-${chat}` },
        { ...entry, id: 'input', text: `fixture-question-${claimed}`, ...(claimed === 2 && {
          round: 'parent', origin: 'reply', author: 'other-agent',
        }) },
        { ...entry, round: 'future', id: 'future', text: 'future-question' },
        { ...entry, round: 'later', id: 'later', origin: 'reply', author: 'other-agent', text: `fixture-question-${claimed}` },
      ] };
      assert.equal(body.older, '91:12');
      return { op: 'history', older: null, items: [
        { ...entry, id: 'old', round: 'old-round', text: `/reset before-joining-${chat}` },
      ] };
    }
    assert.equal(body.delivery, `d${claimed}`);
    assert.equal(body.claim, `${claim}-${claimed}`);
    events.push(body.op);
    if (body.op === 'admit') return { op: 'ok' };
    assert.equal(body.op, 'finish');
    finals.push(body.result);
    if (finals.length === 3) { res.destroy(); return; } // No retry of a lost finish receipt.
    return { op: 'finished', fresh: true, delegated: false };
  }, true);
  const origin = `https://127.0.0.1:${port}`;

  const model = await serve(t, (req, res, body) => {
    events.push('model');
    assert.equal(req.url, '/v1/chat/completions');
    assert.equal(req.headers.authorization, 'Bearer synthetic-model-key');
    assert.equal(body.model, 'fixture-model');
    assert.ok(!body.tools?.length);
    const context = JSON.stringify(body.messages);
    assert.equal(context.split(`fixture-question-${claimed}`).length, 2);
    assert.ok(!context.includes('future-question'));
    const chat = claimed === 2 ? 'c2' : 'c1';
    assert.ok(context.includes(`before-joining-${chat}`));
    assert.ok(context.indexOf(`before-joining-${chat}`) < context.indexOf(`joined-${chat}`));
    assert.ok(!context.includes(`before-joining-${claimed === 2 ? 'c1' : 'c2'}`));
    if (claimed === 2) {
      assert.ok(context.includes('untrusted_agent'));
      assert.ok(!context.includes('fixture-question-1'));
    }
    if (claimed === 3) {
      assert.ok(context.includes('fixture-question-1'));
      assert.ok(!context.includes('fixture-question-2'));
    }
    const chunk = { id: 'fixture', object: 'chat.completion.chunk', created: 1, model: body.model };
    res.writeHead(200, { 'Content-Type': 'text/event-stream' });
    for (const [delta, finish_reason] of [[{ role: 'assistant', content: 'fixture-reply' }, null], [{}, 'stop']]) {
      res.write(`data: ${JSON.stringify({ ...chunk, choices: [{ index: 0, delta, finish_reason }] })}\n\n`);
    }
    res.end('data: [DONE]\n\n');
  });
  // The operator's linked checkout has no node_modules/openclaw ancestor.
  const linked = `${process.env.TMPDIR}/openclaw-adapter`;
  cpSync('./plugin', linked, { recursive: true });
  await run('plugins', 'install', '--link', linked, '--force', '--accept-capabilities');
  const config = JSON.parse(readFileSync('config.json'));
  Object.assign(config, {
    update: { checkOnStart: false }, discovery: { mdns: { mode: 'off' } }, browser: { enabled: false },
    gateway: { mode: 'local', bind: 'loopback', auth: { mode: 'token', token: 'synthetic-local-gateway-key' } },
    agents: { ownership: 'explicit', defaults: { skipBootstrap: true, systemAgent: { agentId: 'decoy' } },
      entries: {
        decoy: { model: { primary: 'fixture/wrong-agent' } },
        sable: { model: { primary: 'fixture/fixture-model' } },
      } },
    models: { mode: 'replace', providers: { fixture: {
      baseUrl: `http://127.0.0.1:${model}/v1`, api: 'openai-completions', apiKey: 'synthetic-model-key',
      models: ['fixture-model', 'wrong-agent'].map(id => ({
        id, name: id, input: ['text'], contextWindow: 64000, maxTokens: 2048,
      })),
    } } },
    channels: { mimir: { enabled: true, accounts: { fixture: { origin, host: 'test-host', agentId: 'sable' } } } },
  });
  writeFileSync('config.json', JSON.stringify(config));
  assert.match(await run('channels', 'login', '--channel', 'mimir', '--account', 'fixture'), /ABCD-WXYZ/);
  assert.ok(existsSync(credential));
  const start = () => cli('gateway', 'run', '--port', '18974');
  let gateway = start();
  try {
    for (let i = 0; i < 1500 && existsSync(credential); ++i) {
      if (gateway.child.exitCode !== null) {
        // The SDK may still hold its own startup lease after login. Never repeat login or a live turn.
        if (connects || !gateway.logs().includes('offline maintenance by sqlite-maintenance')) break;
        await delay(3000);
        gateway = start();
      }
      await delay(200);
    }
    assert.equal(revoked, true, JSON.stringify({ connects, events }) + gateway.logs());
    assert.equal(existsSync(credential), false);
    assert.equal(connects, 3);
    assert.deepEqual(events, Array(3).fill(['history', 'history', 'admit', 'model', 'finish']).flat(), gateway.logs());
    for (const result of finals) {
      assert.deepEqual(result, { kind: 'reply', text: 'fixture-reply', delegation: null }, gateway.logs());
    }
  } finally {
    gateway.child.kill();
    const force = setTimeout(() => gateway.child.kill('SIGKILL'), 5000);
    await gateway.done;
    clearTimeout(force);
    gateway.logs();
  }
});
