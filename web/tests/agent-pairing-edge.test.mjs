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
const downloadPath = "/downloads/hermes-connect-v1.0.1/";
const fixtures = new Map([
	["mimir-hermes-connect.pyz", Buffer.from([0x50, 0x4b, 0x00, 0xfe])],
	[
		"hermes_mimir-1.0.1-py3-none-any.whl",
		Buffer.from([0x50, 0x4b, 0x00, 0xff]),
	],
	["manifest.json", Buffer.from(JSON.stringify({ site_origin: origin }))],
]);
const sha256 = (body) => createHash("sha256").update(body).digest("hex");

function downloads(files = fixtures) {
	const sums = Buffer.from(
		[...files].map(([name, body]) => `${sha256(body)}  ${name}\n`).join(""),
	);
	return {
		files: new Map([...files, ["SHA256SUMS", sums]]),
		pairing: {
			...staging,
			handtestDownloads: { version: 1, sumsSha256: sha256(sums) },
		},
	};
}

async function stage(t, pairing, files) {
	const dir = mkdtempSync(join(tmpdir(), "rothcold-pairing-edge-"));
	t.after(() => rmSync(dir, { recursive: true, force: true }));
	for (const name of ["deployment.mjs", "server.mjs"])
		copyFileSync(new URL(`../${name}`, import.meta.url), join(dir, name));
	mkdirSync(join(dir, "dist/brand"), { recursive: true });
	for (const name of [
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
		writeFileSync(join(dir, "dist", name), "synthetic shell");
	writeFileSync(join(dir, "connect.md"), guide);
	if (files) {
		mkdirSync(join(dir, downloadPath), { recursive: true });
		for (const [name, body] of files)
			writeFileSync(join(dir, downloadPath, name), body);
	}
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

async function run(t, pairing, files) {
	const { cmd, env, port } = await stage(t, pairing, files);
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
		const chunks = [];
		for await (const chunk of response) chunks.push(chunk);
		const bytes = Buffer.concat(chunks);
		return {
			status: response.statusCode,
			headers: response.headers,
			body: bytes.toString("utf8"),
			bytes,
		};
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

test("handtest downloads serve only exact allowlisted attachments on GET and HEAD", {
	timeout: 5000,
}, async (t) => {
	const { files, pairing } = downloads();
	files.set("operator-notes.txt", Buffer.from("not public"));
	const get = await run(t, pairing, files);
	for (const [name, bytes] of files) {
		const path = downloadPath + name;
		if (name === "operator-notes.txt") {
			assert.equal((await get(path)).status, 404);
			continue;
		}
		const download = await get(path);
		assert.equal(download.status, 200);
		assert.deepEqual(download.bytes, bytes);
		assert.equal(download.headers["content-type"], "application/octet-stream");
		assert.equal(
			download.headers["content-disposition"],
			`attachment; filename="${name}"`,
		);
		assert.equal(download.headers["content-length"], String(bytes.length));
		assert.equal(download.headers["x-content-type-options"], "nosniff");
		assert.equal(download.headers["cache-control"], "no-store");
		const head = await get(path, "HEAD");
		assert.equal(head.status, 200);
		assert.equal(head.bytes.length, 0);
		assert.equal(
			head.headers["content-disposition"],
			download.headers["content-disposition"],
		);
		assert.equal(
			head.headers["content-length"],
			download.headers["content-length"],
		);
		assert.equal((await get(path, "POST")).status, 404);
		assert.equal((await get(path, "GET", "other.example.test")).status, 403);
		assert.equal((await get(`${path}?anything`)).status, 404);
		assert.equal((await get(`${path}?`)).status, 404);
	}
	for (const path of [
		downloadPath,
		downloadPath.slice(0, -1),
		"/downloads/",
		`${downloadPath}%6danifest.json`,
		`${downloadPath}../${downloadPath.split("/")[2]}/manifest.json`,
		"/pair",
		"/dist/index.html",
	])
		assert.equal((await get(path)).status, 404);
	assert.equal((await get("/connect.md", "HEAD")).status, 404);
	assert.deepEqual(
		JSON.parse((await get("/backends.json")).body).official.pairing,
		{ version: 1, origin },
	);
});

test("legacy guide configuration never serves residual handtest downloads", {
	timeout: 5000,
}, async (t) => {
	const { files } = downloads();
	const get = await run(t, staging, files);
	assert.equal((await get("/connect.md")).body, guide);
	for (const name of files.keys()) {
		assert.equal((await get(downloadPath + name)).status, 404);
		assert.equal((await get(downloadPath + name, "HEAD")).status, 404);
	}
});

test("handtest startup refuses stale configuration, bad or missing bytes and another site's manifest", {
	timeout: 5000,
}, async (t) => {
	const { files, pairing } = downloads();
	const wrongSite = downloads(
		new Map([
			...fixtures,
			[
				"manifest.json",
				Buffer.from('{"site_origin":"https://other.example.test"}'),
			],
		]),
	);
	const badJson = downloads(
		new Map([
			...fixtures,
			["manifest.json", Buffer.from("invalid-fixture-json")],
		]),
	);
	const incomplete = new Map(files);
	incomplete.delete("manifest.json");
	const changed = new Map([
		...files,
		["mimir-hermes-connect.pyz", Buffer.from("tampered")],
	]);
	const malformed = new Map([
		...files,
		["SHA256SUMS", Buffer.from("wrong format")],
	]);
	for (const [config, body, message] of [
		[
			{ ...pairing, handtestDownloads: null },
			files,
			/Invalid trusted Hermes handtest/,
		],
		[
			{
				...pairing,
				handtestDownloads: { ...pairing.handtestDownloads, path: "/private" },
			},
			files,
			/Invalid trusted Hermes handtest/,
		],
		[pairing, undefined, /ENOENT/],
		[pairing, incomplete, /ENOENT/],
		[pairing, changed, /files do not match the checksum list/],
		[pairing, malformed, /checksum list does not match its trusted digest/],
		[
			{
				...pairing,
				handtestDownloads: {
					version: 1,
					sumsSha256: sha256(malformed.get("SHA256SUMS")),
				},
			},
			malformed,
			/files do not match the checksum list/,
		],
		[wrongSite.pairing, wrongSite.files, /manifest is for another Web origin/],
		[
			badJson.pairing,
			badJson.files,
			/Invalid staged Hermes handtest manifest JSON/,
		],
	]) {
		const { cmd, env } = await stage(t, config, body);
		const result = spawnSync(process.execPath, cmd, {
			env,
			encoding: "utf8",
			timeout: 1000,
		});
		assert.equal(result.status, 1);
		assert.match(result.stderr, message);
		assert.doesNotMatch(result.stderr, /invalid-fixture-json/);
	}
});
