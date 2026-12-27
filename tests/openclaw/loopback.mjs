// Keep even background SDK checks off external networks in the disposable Gateway.
import { Socket } from 'node:net';
const connect = Socket.prototype.connect;
Socket.prototype.connect = function (...args) {
  const options = Array.isArray(args[0]) ? args[0][0] : args[0];
  const host = typeof options === 'number' ? args[1] : options?.host;
  if (!options?.path?.startsWith(`${process.env.TMPDIR}/`) && !["127.0.0.1", "::1", "localhost"].includes(host)) {
    throw new Error("Only loopback test traffic is allowed");
  }
  return connect.apply(this, args);
};
