import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { once } from "node:events";
import { cp, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createServer, request } from "node:http";
import { createServer as createTlsServer } from "node:https";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

const origin = "https://trusted-workspace.test";
const pin = "01".repeat(32);
const address = "127.0.0.1";

async function listen(server) {
	await new Promise((resolve, reject) => {
		server.once("error", reject);
		server.listen(0, address, resolve);
	});
	return server.address().port;
}

async function stop(server) {
	await new Promise((resolve) => server.close(resolve));
}

function upgrade(port, headers = {}) {
	return new Promise((resolve, reject) => {
		const req = request({
			host: address,
			port,
			path: "/noise/official",
			headers: {
				Host: "trusted-workspace.test",
				Origin: origin,
				Connection: "Upgrade",
				Upgrade: "websocket",
				"Sec-WebSocket-Version": "13",
				"Sec-WebSocket-Key": randomBytes(16).toString("base64"),
				...headers,
			},
		});
		req.setTimeout(6000, () => req.destroy(new Error("Upgrade timeout")));
		req.on("error", reject);
		req.on("upgrade", (res, socket) => {
			socket.destroy();
			resolve(res.statusCode);
		});
		req.on("response", (res) => {
			res.resume();
			resolve(res.statusCode);
		});
		req.end();
	});
}

test("same build upgrades only to the exact TLS-authenticated official Host", async (t) => {
	const dir = await mkdtemp(join(tmpdir(), "rothcold-web-remote-"));
	t.after(() => rm(dir, { recursive: true, force: true }));
	// Match the documented standalone stage, without a Node project or build tools.
	for (const entry of ["server.mjs", "deployment.mjs", "default-web-config.json", "dist"])
		await cp(`web/${entry}`, join(dir, entry), { recursive: true });
	const cert = join(dir, "cert.pem");
	const key = join(dir, "key.pem");
	execFileSync("openssl", ["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1", "-subj", "/CN=localhost", "-addext", "subjectAltName=DNS:localhost", "-keyout", key, "-out", cert], { stdio: "ignore" });
	const seen = [];
	const sockets = new Set();
	const tls = createTlsServer({ key: await readFile(key), cert: await readFile(cert) });
	t.after(async () => {
		for (const socket of sockets) socket.destroy();
		await stop(tls);
	});
	tls.on("upgrade", (req, socket) => {
		seen.push({ path: req.url, host: req.headers.host, origin: req.headers.origin, sni: socket.servername, cookie: req.headers.cookie, auth: req.headers.authorization });
		if (seen.length === 2) {
			socket.end("HTTP/1.1 302 Found\r\nLocation: https://localhost/noise\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
			return;
		}
		const accept = createHash("sha1").update(`${req.headers["sec-websocket-key"]}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`).digest("base64");
		sockets.add(socket);
		socket.once("close", () => sockets.delete(socket));
		socket.write(`HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`);
	});
	const hostPort = await listen(tls);

	async function withStage(hostname, ca, run) {
		const probe = createServer();
		const webPort = await listen(probe);
		await stop(probe);
		const config = join(dir, "web.json");
		await writeFile(config, JSON.stringify({
			defaultBackend: "official",
			backends: { official: { label: "Official", upstream: `https://${hostname}:${hostPort}/noise` } },
			official: { version: 1, backend: "official", pin },
		}));
		const stage = spawn(process.execPath, [join(dir, "server.mjs")], { env: {
			ROTHCOLD_WEB_PORT: String(webPort),
			ROTHCOLD_WEB_ORIGIN: origin,
			ROTHCOLD_WEB_CONFIG: config,
			...(ca && { NODE_EXTRA_CA_CERTS: cert }),
		}, stdio: ["ignore", "pipe", "inherit"] });
		const exited = once(stage, "exit");
		try {
			await Promise.race([
				once(stage.stdout, "data"),
				exited.then(([code]) => { throw new Error(`Web stage exited ${code}`); }),
			]);
			await run(webPort);
		} finally {
			stage.kill();
			await exited;
		}
	}

	await withStage("localhost", true, async (port) => {
		assert.equal(await upgrade(port, { Origin: "https://other-workspace.test" }), 403);
		assert.equal(await upgrade(port, { Authorization: "synthetic" }), 403);
		assert.equal(seen.length, 0);
		assert.equal(await upgrade(port), 101);
		assert.deepEqual(seen[0], { path: "/noise", host: `localhost:${hostPort}`, origin, sni: "localhost", cookie: undefined, auth: undefined });
		assert.equal(await upgrade(port), 502, "Upstream redirects are denied");
	});
	await withStage(address, true, async (port) => assert.equal(await upgrade(port), 502, "Mismatched certificate hostname is denied"));
	await withStage("localhost", false, async (port) => assert.equal(await upgrade(port), 502, "Untrusted issuer is denied"));
	assert.equal(seen.length, 2, "TLS denials sent zero HTTP upgrade requests to the peer");
});
