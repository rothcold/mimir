import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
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
import { fileURLToPath } from "node:url";

const server = fileURLToPath(new URL("../server.mjs", import.meta.url));
const testInput = "synthetic-config-value";

function assertStartupError(config, origin, expected) {
	const dir = mkdtempSync(join(tmpdir(), "rothcold-web-config-"));
	try {
		const path = join(dir, "web.json");
		writeFileSync(path, config);
		const result = spawnSync(process.execPath, [server], {
			encoding: "utf8",
			timeout: 5000,
			env: {
				ROTHCOLD_WEB_CONFIG: path,
				ROTHCOLD_WEB_ORIGIN: origin,
			},
		});
		assert.ifError(result.error);
		assert.equal(result.status, 1);
		assert.match(result.stderr, expected);
		assert.equal(result.stderr.includes(testInput), false);
	} finally {
		rmSync(dir, { recursive: true, force: true });
	}
}

test("startup reports malformed Web configuration JSON without echoing it", () => {
	assertStartupError(
		testInput,
		"https://127.0.0.1:8765",
		/^Error: Invalid Web configuration JSON$/m,
	);
});

test("startup reports a malformed public origin without echoing it", () => {
	assertStartupError(
		"{}",
		testInput,
		/^Error: Expected an exact public HTTPS origin and valid local web port$/m,
	);
});

test("the official edge serves only exact GET GitHub callback paths and queries", {
	timeout: 5000,
}, async (t) => {
	const dir = mkdtempSync(join(tmpdir(), "rothcold-web-callback-"));
	t.after(() => rmSync(dir, { recursive: true, force: true }));
	for (const file of ["server.mjs", "deployment.mjs"])
		copyFileSync(new URL(`../${file}`, import.meta.url), join(dir, file));
	mkdirSync(join(dir, "dist/brand"), { recursive: true });
	const page = "synthetic Web index";
	for (const file of [
		"index.html",
		"licenses.md",
		"privacy.html",
		"terms.html",
		"app.js",
		"app.css",
		"theme.js",
		"offline.js",
		"brand/icon-dark.svg",
		"brand/icon-light.svg",
	])
		writeFileSync(join(dir, "dist", file), page);
	writeFileSync(
		join(dir, "default-web-config.json"),
		JSON.stringify({
			defaultBackend: "host",
			backends: {
				host: {
					label: "Official Host",
					upstream: "https://example.test/noise",
				},
			},
			official: { version: 1, backend: "host", pin: "01".repeat(32) },
		}),
	);
	const reservation = createServer().listen(0, "127.0.0.1");
	await once(reservation, "listening");
	const { port } = reservation.address();
	await new Promise((resolve) => reservation.close(resolve));
	const child = spawn(process.execPath, [join(dir, "server.mjs")], {
		env: { ROTHCOLD_WEB_PORT: String(port) },
		stdio: ["ignore", "pipe", "inherit"],
	});
	const exit = once(child, "exit");
	t.after(async () => {
		child.kill();
		await exit;
	});
	await Promise.race([
		once(child.stdout, "data"),
		exit.then(([status]) =>
			assert.fail(`Web exited before startup (${status})`),
		),
	]);

	const legacy = "/";
	const dedicated = "/auth/callback";
	const query = "?code=synthetic&state=synthetic";
	const issuer = encodeURIComponent("https://github.com/login/oauth");
	async function assertAsset(path, status, options) {
		const response = await new Promise((resolve, reject) => {
			request({ hostname: "127.0.0.1", port, path, ...options }, resolve)
				.once("error", reject)
				.end();
		});
		assert.equal(response.statusCode, status, path);
		assert.equal(
			response.headers["cache-control"],
			status === 200 && path === "/" ? "no-cache" : "no-store",
		);
		assert.equal(response.headers["referrer-policy"], "no-referrer");
		let body = "";
		for await (const chunk of response.setEncoding("utf8")) body += chunk;
		assert.equal(body, status === 200 ? page : "");
	}
	for (const path of [legacy, dedicated]) {
		await assertAsset(path, 200);
		await assertAsset(`${path}${query}`, 200);
		await assertAsset(`${path}${query}&iss=${issuer}`, 200, {
			headers: { origin: "null" },
		});
		await assertAsset(
			`${path}?error=access_denied&error_description=synthetic&error_uri=https://example.test&state=synthetic&iss=${issuer}`,
			200,
		);
		for (const suffix of [
			`${query}&iss=`,
			`${query}&iss=https://other.example.test/login/oauth`,
			`${query}&iss=https://GitHub.com/login/oauth`,
			`${query}&iss=${issuer}%2F`,
			`${query}&iss=${issuer}%3Fextra`,
			`${query}&iss=${issuer}&%69ss=${issuer}`,
			`${query}&iss=${issuer}&extra=1`,
			`?iss=${issuer}`,
			`${query}#fragment`,
			"?",
		])
			await assertAsset(`${path}${suffix}`, 404);
		await assertAsset(`${path}${query}`, 404, { method: "POST" });
		await assertAsset(`${path}${query}`, 403, {
			headers: { host: "other.example.test" },
		});
	}
	for (const path of [
		"/callback",
		"/auth/callback/",
		"/auth/%63allback",
		"/auth%2Fcallback",
		"/auth/other/../callback",
		"//auth/callback",
	]) {
		await assertAsset(path, 404);
		await assertAsset(`${path}${query}`, 404);
	}
	await assertAsset(`/app.js${query}`, 404);
});
