import { request as http } from 'node:http';
import { request as https } from 'node:https';
import { setTimeout as delay } from 'node:timers/promises';

const local = 'http://127.0.0.1:8766';
const features = ['chat', 'history'];
const maxRequestBytes = 256 * 1024;
const maxResponseBytes = 512 * 1024;

export function validOrigin(origin) {
  if (origin === local) return true;
  if (typeof origin !== 'string' || !URL.canParse(origin)) return false;
  const url = new URL(origin);
  return url.protocol === 'https:' && url.origin === origin;
}

function opaque(value) {
  return typeof value === 'string' && /^[\x21-\x7e]{1,1024}$/.test(value);
}

function validText(text) {
  return typeof text === 'string' && text.trim() && !text.includes('\0') && text.isWellFormed() &&
    text.length <= 64000 && [...text].length <= 32000;
}

export class Unauthorized extends Error {}

// One direct TLS or literal loopback request. No redirects, proxy agent or HTTP retries.
async function post(origin, path, body, signal, token, connection) {
  if (!validOrigin(origin) || (token !== undefined && !opaque(token)) ||
      (connection !== undefined && !opaque(connection))) throw new Error('Invalid Mimir endpoint or credential');
  const data = Buffer.from(JSON.stringify(body));
  if (data.length > maxRequestBytes) throw new Error('Mimir request too large');
  const headers = { 'Content-Type': 'application/json', 'Content-Length': data.length };
  if (origin === local) headers.Origin = origin;
  if (token) headers.Authorization = `Bearer ${token}`;
  if (connection) headers['X-Rothcold-Connection'] = connection;
  const timeout = AbortSignal.timeout(30_000);
  const response = await new Promise((resolve, reject) => {
    const request = origin === local ? http : https;
    request(origin + path, {
      method: 'POST', headers, agent: false, rejectUnauthorized: true,
      signal: signal ? AbortSignal.any([signal, timeout]) : timeout,
    }, resolve).on('error', reject).end(data);
  });
  if (response.statusCode !== 200) {
    response.destroy();
    if ([401, 403].includes(response.statusCode)) throw new Unauthorized('Mimir authorization rejected');
    throw new Error('Mimir request refused');
  }
  const chunks = [];
  let size = 0;
  for await (const chunk of response) {
    size += chunk.length;
    if (size > maxResponseBytes) throw new Error('Mimir response too large');
    chunks.push(chunk);
  }
  return JSON.parse(Buffer.concat(chunks).toString('utf8'));
}

export async function pair({ origin, host }, showCode) {
  const start = await post(origin, '/pair/v2/start', { backend: 'open_claw', host, features });
  if (typeof start.user_code !== 'string' || !/^[A-Z0-9]{4}-[A-Z0-9]{4}$/.test(start.user_code) ||
      !opaque(start.device_code) ||
      !Number.isSafeInteger(start.expires_in) || start.expires_in <= 0 || start.expires_in > 3600 ||
      !Number.isSafeInteger(start.interval) || start.interval <= 0 || start.interval > start.expires_in) {
    throw new Error('Invalid Mimir pairing response');
  }
  showCode(start.user_code);
  const signal = AbortSignal.timeout(start.expires_in * 1000);
  while (true) {
    await delay(start.interval * 1000, undefined, { signal });
    // An approved poll is single-use. Never repeat a lost response.
    const result = await post(origin, '/pair/v2/poll', {}, signal, start.device_code);
    if (result.status === 'pending') continue;
    if (result.status === 'approved' && opaque(result.integration_token)) return result.integration_token;
    throw new Error('Mimir pairing not approved');
  }
}

// Pages are chronological internally but arrive newest page first. Each call
// uses the claim's connection; never cache a cursor or data across deliveries.
async function* historyEntries(chat, call) {
  const cursors = new Set();
  let older = null;
  for (let i = 0; i < 8; i++) {
    const page = await call({ op: 'history', chat, older });
    if (page.op !== 'history' || !Array.isArray(page.items) ||
        (page.older !== null && (!opaque(page.older) || cursors.has(page.older)))) {
      throw new Error('Invalid Mimir history page');
    }
    yield* page.items.reverse();
    older = page.older;
    if (older === null) return;
    cursors.add(older);
  }
}

function isSource(task, entry) {
  // Delegation creates a child round with no owner input. Its source is the
  // parent's published reply, not a command in the child round.
  if (task.parent != null) {
    return entry.origin === 'reply' && entry.author === task.author && entry.id === task.parent;
  }
  return entry.round === task.round && (entry.origin === 'owner' || entry.origin === 'handoff_summary');
}

async function history(task, call) {
  const rows = [];
  let remaining = 16 * 1024 - 2; // JSON array brackets
  let sourceSeen = false;
  for await (const entry of historyEntries(task.chat, call)) {
    const { id, round, author, origin, text, attachments } = entry;
    if (![id, round, origin].every(opaque) || (author !== null && !opaque(author)) ||
        typeof text !== 'string' || !Array.isArray(attachments)) throw new Error('Invalid Mimir history entry');
    if (!sourceSeen) {
      sourceSeen = isSource(task, entry);
      continue;
    }
    const files = attachments.map(({ filename, mime, kind, size }) => ({ filename, mime, kind, size }));
    const row = { id, round, origin, author, text, files };
    remaining -= Buffer.byteLength(JSON.stringify(row)) + 1;
    if (remaining < 0) break;
    rows.push(row);
    if (rows.length === 64) break;
  }
  return rows.reverse();
}

async function deliver(task, call, dispatch) {
  const { claim, delivery } = task;
  if (![claim, delivery, task.chat, task.round].every(opaque)) throw new Error('Malformed Mimir claim');
  let result = { kind: 'failed' };
  if (task.mode === 'direct' && Array.isArray(task.attachments) && !task.attachments.length &&
      (task.author === null || opaque(task.author)) && validText(task.text)) {
    const context = await history(task, call);
    const admission = await call({ op: 'admit', delivery, claim });
    if (admission.op !== 'ok') throw new Error('Mimir admission rejected');
    const text = await dispatch(task, context);
    if (validText(text)) result = { kind: 'reply', text, delegation: null };
  }
  const receipt = await call({ op: 'finish', delivery, claim, result });
  if (receipt.op !== 'finished') throw new Error('Mimir completion not confirmed');
}

// Disconnect fences all in-flight results. Reconnect only with the saved credential;
// the server owns the per-chat FIFO and recovery of uncertain deliveries.
export async function connected(account, credential, stop, dispatch, onPoll) {
  const path = '/integration/v2/agent';
  const controller = new AbortController();
  const signal = AbortSignal.any([stop, controller.signal]);
  const send = (body, connection) => post(account.origin, path, body, signal, credential.token, connection);
  const binding = await send({ op: 'connect', features });
  if (binding.op !== 'connected' || ![binding.connection, binding.agent, binding.generation].every(opaque)) {
    throw new Error('Mimir connection not confirmed');
  }
  const call = body => send(body, binding.connection);
  const running = new Map();
  try {
    while (true) {
      if (running.size >= 4) await Promise.race(running.values());
      signal.throwIfAborted();
      const answer = await call({ op: 'claim' });
      if (answer.op === 'idle') {
        onPoll();
        await delay(1000, undefined, { signal });
        continue;
      }
      // The server may commit a finish and claim the next task for the same
      // chat before the prior HTTP receipt arrives. Fence by delivery, not chat.
      if (answer.op !== 'task' || running.has(answer.task.delivery)) throw new Error('Unexpected Mimir task');
      onPoll();
      const { task } = answer;
      const work = deliver(task, call, async (current, context) => {
        signal.throwIfAborted();
        return dispatch(binding, current, signal, context);
      }).catch(error => controller.abort(error)).finally(() => running.delete(task.delivery));
      running.set(task.delivery, work);
    }
  } catch (error) {
    throw controller.signal.reason ?? error;
  } finally {
    controller.abort();
  }
}
