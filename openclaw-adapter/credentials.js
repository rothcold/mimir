import { constants, closeSync, existsSync, fstatSync, linkSync, lstatSync, mkdirSync, openSync,
  readFileSync, unlinkSync, writeFileSync } from 'node:fs';
import { randomUUID } from 'node:crypto';
import { join } from 'node:path';
import { resolveStateDir } from 'openclaw/plugin-sdk/state-paths';

function checkPrivate(stat) {
  if ((stat.mode & 0o077) || stat.uid !== process.getuid()) throw new Error('Unsafe Mimir credential permissions');
}

function pathFor(accountId) {
  if (typeof accountId !== 'string' || !/^[a-z][a-z0-9_-]{0,47}$/.test(accountId)) throw new Error('Invalid Mimir account');
  const dir = join(resolveStateDir(), 'mimir');
  mkdirSync(dir, { recursive: true, mode: 0o700 });
  const stat = lstatSync(dir);
  if (!stat.isDirectory()) throw new Error('Invalid Mimir state directory');
  checkPrivate(stat);
  return join(dir, `${accountId}.json`);
}

export function hasCredential(accountId) {
  return existsSync(pathFor(accountId));
}

export function load({ accountId, origin, agentId }) {
  const path = pathFor(accountId);
  let fd;
  try {
    fd = openSync(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
    const stat = fstatSync(fd);
    checkPrivate(stat);
    if (!stat.isFile() || stat.size > 8192) return null;
    const value = JSON.parse(readFileSync(fd, 'utf8'));
    if (value.accountId === accountId && value.origin === origin && value.agentId === agentId &&
        typeof value.scope === 'string' && value.scope && typeof value.token === 'string' && value.token) return value;
  } catch (error) {
    if (error.code !== 'ENOENT') throw new Error('Cannot read private Mimir credential');
  } finally {
    if (fd !== undefined) closeSync(fd);
  }
  return null;
}

export function save({ accountId, origin, agentId }, token) {
  const path = pathFor(accountId);
  // No workspace ID travels on this wire. A fresh private namespace per pairing
  // isolates even matching agent, generation and chat IDs on the same origin.
  const scope = randomUUID();
  const temp = `${path}.${scope}`;
  try {
    writeFileSync(temp, JSON.stringify({ accountId, origin, agentId, scope, token }),
      { flag: 'wx', mode: 0o600, flush: true });
    linkSync(temp, path); // Atomic publish without replacing an existing grant.
  } finally {
    unlinkSync(temp);
  }
}

export function clear(accountId) {
  try {
    unlinkSync(pathFor(accountId));
    return true;
  } catch (error) {
    if (error.code === 'ENOENT') return false;
    throw error;
  }
}
