import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { once } from "node:events";
import {
	copyFileSync,
	mkdirSync,
	mkdtempSync,
	rmSync,
	writeFileSync,
} from "node:fs";
import { request } from "node:http";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

const host = "workspace.example.test";
const origin = `https://${host}`;
const guide = "# Synthetic staged Hermes guide\n";
const digest = createHash("sha256").update(guide).digest("hex");
const staging = { version: 1, origin, guideSha256: digest };

async function stage(t, pairing) {
	const dir = mkdtempSync(join(tmpdir(), "rothcold-pairing-edge-"));
	t.after(() => rmSync(dir, { recursive: true, force: true }));
	for (const name of ["deployment.mjs", "server.mjs"])
		copyFileSync(new URL(`../${name}`, import.meta.url), join(dir, name));
	mkdirSync(join(dir, "dist/brand"), { recursive: true });
	for (const name of [
		"index.html",
		"app.js",
		"app.css",
		"theme.js",
		"brand/icon-dark.svg",
		"brand/icon-light.svg",
	])
		writeFileSync(join(dir, "dist", name), "synthetic shell");
	writeFileSync(join(dir, "connect.md"), guide);
	writeFileSync(
		join(dir, "default-web-config.json"),
		JSON.stringify({
			defaultBackend: "host",
			backends: {
				host: {
					label: "Official",
					upstream: "https://noise.example.test/noise",
				},
			},
			official: { version: 1, backend: "host", pin: "01".repeat(32), pairing },
		}),
	);
	const reservation = createServer().listen(0, "127.0.0.1");
	await once(reservation, "listening");
	const { port } = reservation.address();
	await new Promise((resolve) => reservation.close(resolve));
	return {
		port,
		dir,
		cmd: [join(dir, "server.mjs")],
		env: { ROTHCOLD_WEB_PORT: String(port), ROTHCOLD_WEB_ORIGIN: origin },
	};
}

async function run(t, pairing) {
	const { cmd, env, port } = await stage(t, pairing);
	const child = spawn(process.execPath, cmd, {
		env,
		stdio: ["ignore", "pipe", "inherit"],
	});
	const exit = once(child, "exit");
	t.after(async () => {
		child.kill();
		await exit;
	});
	await Promise.race([
		once(child.stdout, "data"),
		exit.then(([code]) => assert.fail(`Web exited with ${code}`)),
	]);
	return async (path, method = "GET", authority = host) => {
		const response = await new Promise((resolve, reject) => {
			request(
				{
					hostname: "127.0.0.1",
					port,
					path,
					method,
					headers: { Host: authority },
				},
				resolve,
			)
				.once("error", reject)
				.end();
		});
		let body = "";
		for await (const chunk of response.setEncoding("utf8")) body += chunk;
		return { status: response.statusCode, headers: response.headers, body };
	};
}

test("the staged official guide and consent shell are exposed only at exact GET paths", {
	timeout: 5000,
}, async (t) => {
	const get = await run(t, staging);
	assert.equal((await get("/connect")).body, "synthetic shell");
	const markdown = await get("/connect.md");
	assert.equal(markdown.status, 200);
	assert.equal(markdown.body, guide);
	assert.match(markdown.headers["content-type"], /^text\/markdown/);
	assert.equal(markdown.headers["x-content-type-options"], "nosniff");
	assert.equal(markdown.headers["referrer-policy"], "no-referrer");
	assert.equal(markdown.headers["cache-control"], "no-store");
	assert.match(
		markdown.headers["content-security-policy"],
		/default-src 'none'/,
	);
	for (const path of ["/connect", "/connect.md"]) {
		assert.equal((await get(`${path}?pair=ABCD-2345`)).status, 404);
		assert.equal((await get(`${path}/`)).status, 404);
		assert.equal((await get(path, "POST")).status, 404);
		assert.equal(
			(await get(path, "GET", "untrusted.example.test")).status,
			403,
		);
	}
	assert.equal((await get("/%63onnect")).status, 404);
	assert.deepEqual(
		JSON.parse((await get("/backends.json")).body).official.pairing,
		{ version: 1, origin },
	);
});

test("unstaged pairing is off even when a guide happens to exist on disk", {
	timeout: 5000,
}, async (t) => {
	const get = await run(t, undefined);
	assert.equal((await get("/connect")).status, 404);
	assert.equal((await get("/connect.md")).status, 404);
	assert.equal(
		JSON.parse((await get("/backends.json")).body).official.pairing,
		undefined,
	);
});

test("pairing staging rejects mismatched origin and missing or changed guide bytes", {
	timeout: 5000,
}, async (t) => {
	const wrongOrigin = await stage(t, {
		...staging,
		origin: "https://other.example.test",
	});
	const changed = await stage(t, { ...staging, guideSha256: "ff".repeat(32) });
	const missing = await stage(t, staging);
	rmSync(join(missing.dir, "connect.md"));
	for (const [config, message] of [
		[wrongOrigin, /Invalid trusted official agent pairing configuration/],
		[changed, /does not match its trusted digest/],
		[missing, /ENOENT/],
	]) {
		const result = spawnSync(process.execPath, config.cmd, {
			env: config.env,
			encoding: "utf8",
			timeout: 1000,
		});
		assert.equal(result.status, 1);
		assert.match(result.stderr, message);
	}
});
