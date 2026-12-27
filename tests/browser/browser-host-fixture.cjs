#!/usr/bin/env node
// Disposable local ingress for the normal Hosted server and standalone Web stage.
const assert = require("node:assert/strict");
const { execFileSync, spawn } = require("node:child_process");
const { randomBytes } = require("node:crypto");
const { once } = require("node:events");
const { mkdir, readFile, writeFile } = require("node:fs/promises");
const { createServer, request } = require("node:http");
const { createServer: createTlsServer } = require("node:https");
const { connect } = require("node:net");
const path = require("node:path");

const address = "127.0.0.1";
const scratch = process.env.HOSTED_WEB_SCRATCH;
const binary = process.env.ROTHCOLD_HOST_BINARY;
const multi = process.env.HOSTED_WEB_CHECKPOINT === "multi-agent";

async function listen(server) {
	server.listen(0, address);
	await once(server, "listening");
	return server.address().port;
}

async function freePort() {
	const server = createServer();
	const port = await listen(server);
	await new Promise((resolve) => server.close(resolve));
	return port;
}

function ready(child, marker) {
	return new Promise((resolve, reject) => {
		let output = "";
		const timer = setTimeout(() => complete(new Error("Fixture listener did not become ready")), 12000);
		function data(chunk) {
			output = `${output}${chunk}`.slice(-4096);
			if (output.includes(marker)) complete();
		}
		function exit(code) { complete(new Error(`Fixture process exited before readiness (${code})`)); }
		function complete(error) {
			clearTimeout(timer);
			child.stdout.off("data", data);
			child.off("exit", exit);
			child.off("error", complete);
			if (error) reject(error);
			else resolve();
		}
		child.stdout.on("data", data);
		child.once("exit", exit);
		child.once("error", complete);
	});
}

function fixtureIngress(cert, key, webPort) {
	const sockets = new Set();
	let authority;
	const ingress = createTlsServer({ cert, key }, (req, res) => {
		if (req.headers.host !== authority || req.method !== "GET") return res.writeHead(403).end();
		const web = request({ hostname: address, port: webPort, path: req.url, headers: { Host: authority } }, (upstream) => {
			res.writeHead(upstream.statusCode, upstream.headers);
			upstream.pipe(res);
		});
		web.on("error", () => res.destroy());
		web.end();
	});
	ingress.on("connection", (socket) => {
		sockets.add(socket);
		socket.once("close", () => sockets.delete(socket));
	});
	ingress.on("upgrade", (req, socket, head) => {
		if (req.headers.host !== authority || req.headers.origin !== `https://${authority}`)
			return socket.end("HTTP/1.1 403 Forbidden\r\nConnection: close\r\nContent-Length: 0\r\n\r\n");
		const web = connect(webPort, address, () => {
			const headers = req.rawHeaders.reduce((acc, item, i) => acc + item + (i % 2 === 0 ? ": " : "\r\n"), "");
			web.write(`${req.method} ${req.url} HTTP/1.1\r\n${headers}\r\n`);
			if (head.length) web.write(head);
			socket.pipe(web).pipe(socket);
		});
		web.on("error", () => socket.destroy());
		socket.on("error", () => web.destroy());
		socket.once("close", () => web.destroy());
		web.once("close", () => socket.destroy());
	});
	return {
		async start() {
			authority = `${address}:${await listen(ingress)}`;
			return `https://${authority}`;
		},
		stop() { for (const socket of sockets) socket.destroy(); ingress.close(); },
	};
}

function connectorIngress(cert, key, integrationPort) {
	let authority;
	const ingress = createTlsServer({ cert, key }, (req, res) => {
		const allowed = multi ? /^\/(?:pair\/v2\/(?:start|poll)|integration\/v2\/(?:agent|knowledge))$/
			: /^\/integration\/v1\/(?:connect|claim|admission|update|final|push)$/;
		if (req.headers.host !== authority || req.headers.origin || req.method !== "POST" || !allowed.test(req.url))
			return res.writeHead(403).end();
		const headers = {
			Host: `${address}:${integrationPort}`,
			...(req.headers.authorization && { Authorization: req.headers.authorization }),
			"Content-Type": req.headers["content-type"],
			"Content-Length": req.headers["content-length"],
		};
		const session = req.headers["x-rothcold-connection"];
		if (session) headers["X-Rothcold-Connection"] = session;
		const upstream = request({ hostname: address, port: integrationPort, method: "POST", path: req.url, headers }, (reply) => {
			res.writeHead(reply.statusCode, reply.headers);
			reply.pipe(res);
		});
		upstream.on("error", () => res.destroy());
		req.pipe(upstream);
	});
	return {
		async start() {
			authority = `${address}:${await listen(ingress)}`;
			return `https://${authority}`;
		},
		stop() { ingress.closeAllConnections(); ingress.close(); },
	};
}

async function main() {
	assert.ok(scratch && binary, "run through script/test-web-host with a disposable PostgreSQL socket");
	const children = [];
	const certPath = path.join(scratch, "web.pem");
	const keyPath = path.join(scratch, "web-key.pem");
	const workspace = path.join(scratch, "workspace");
	const home = path.join(scratch, "home");
	await mkdir(workspace, { mode: 0o700 });
	await mkdir(home, { mode: 0o700 });
	execFileSync("openssl", ["req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-nodes", "-days", "1", "-subj", "/CN=127.0.0.1", "-addext", "subjectAltName=IP:127.0.0.1", "-keyout", keyPath, "-out", certPath], { stdio: "ignore" });
	const webPort = await freePort();
	const wsPort = await freePort();
	const nativePort = process.env.HOST_NOISE_FIXTURE ? await freePort() : 0;
	const integrationPort = await freePort();
	const cert = await readFile(certPath);
	const key = await readFile(keyPath);
	const edge = fixtureIngress(cert, key, webPort);
	const connector = connectorIngress(cert, key, integrationPort);
	try {
		const origin = await edge.start();
		const connectorOrigin = await connector.start();
		const env = {
			HOME: home,
			ROTHCOLD_AGENT_MODE: "hosted",
			ROTHCOLD_HOST_DATA_DIR: workspace,
			ROTHCOLD_HOST_DATABASE_URL: `host=${path.join(scratch, "socket")} user=postgres dbname=postgres`,
			ROTHCOLD_HOST_INTEGRATION_BIND: `${address}:${integrationPort}`,
			ROTHCOLD_HOST_INTEGRATION_HOST: `${address}:${integrationPort}`,
			ROTHCOLD_NOISE_NATIVE_BIND: `${address}:${nativePort}`,
			ROTHCOLD_NOISE_WS_BIND: `${address}:${wsPort}`,
			ROTHCOLD_NOISE_WS_HOST: `${address}:${wsPort}`,
			ROTHCOLD_NOISE_WS_ORIGIN: origin,
			// Outside the data directory, as in production.
			ROTHCOLD_HOST_DELETION_LEDGER: path.join(home, "deleted-accounts"),
		};
		if (multi) Object.assign(env, { ROTHCOLD_MULTI_AGENT: "1", ROTHCOLD_MULTI_AGENT_BACKENDS: "hermes" });
		if (multi || process.env.HOSTED_WEB_CHECKPOINT === "knowledge") {
			const key = path.join(scratch, "host-key");
			execFileSync("ssh-keygen", ["-q", "-t", "ed25519", "-N", "", "-C", "", "-f", key]);
			Object.assign(env, {
				ROTHCOLD_HOST_AGENT_PAIRING: "1", ROTHCOLD_HOST_KNOWLEDGE: "1",
				ROTHCOLD_HOST_GIT_SOCKET: path.join(scratch, "git.sock"),
				ROTHCOLD_HOST_GIT_URL: "ssh://git@git.example.test:2222",
				ROTHCOLD_HOST_GIT_HOST_KEYS: `${key}.pub`,
			});
		}
		const username = "fixture-owner";
		const password = randomBytes(32).toString("base64url");
		execFileSync(binary, ["create-account", username], { env, input: `${password}\n`, stdio: ["pipe", "ignore", "inherit"] });
		const pin = execFileSync(binary, ["noise-pin"], { env, encoding: "utf8" }).trim();
		assert.match(pin, /^[0-9a-f]{64}$/);
		const webConfig = path.join(scratch, "web.json");
		await writeFile(webConfig, JSON.stringify({ defaultBackend: "official", backends: { official: { label: "Disposable Hosted Workspace", port: wsPort } }, official: { version: 1, backend: "official", pin } }), { mode: 0o600 });
		const host = spawn(binary, [], { env, stdio: ["ignore", "pipe", "inherit"] });
		children.push(host);
		await ready(host, "Mimir hosted browser Noise listening");
		const web = spawn(process.execPath, ["web/server.mjs"], {
			env: { HOME: home, ROTHCOLD_WEB_ORIGIN: origin, ROTHCOLD_WEB_PORT: String(webPort), ROTHCOLD_WEB_CONFIG: webConfig },
			stdio: ["ignore", "pipe", "inherit"],
		});
		children.push(web);
		await ready(web, "Mimir web listening");
		const test = spawn(process.execPath, ["tests/browser/browser-host.cjs"], {
			env: {
				HOME: home, PATH: process.env.PATH,
				PLAYWRIGHT_DIR: process.env.PLAYWRIGHT_DIR, CHROMIUM: process.env.CHROMIUM, SHOTS: process.env.SHOTS,
				HOSTED_WEB_CHECKPOINT: process.env.HOSTED_WEB_CHECKPOINT,
				HOSTED_WEB_ORIGIN: origin, HOSTED_WEB_INTEGRATION_ORIGIN: connectorOrigin, HOSTED_WEB_CERT: certPath, HOSTED_WEB_USERNAME: username, HOSTED_WEB_PASSWORD: password,
				HOST_NOISE_FIXTURE: process.env.HOST_NOISE_FIXTURE, HOSTED_WEB_NATIVE_ADDR: `${address}:${nativePort}`, HOSTED_WEB_PIN: pin,
			},
			stdio: "inherit",
		});
		children.push(test);
		const [code] = await once(test, "exit");
		assert.equal(code, 0, "Hosted Chromium checkpoint failed");
	} finally {
		connector.stop();
		edge.stop();
		for (const child of children.reverse()) {
			if (child.exitCode !== null || child.signalCode !== null) continue;
			const exited = once(child, "exit");
			child.kill();
			await exited;
		}
	}
}

main().catch((error) => {
	console.error(`${error.name}: ${error.message}`);
	process.exitCode = 1;
});
