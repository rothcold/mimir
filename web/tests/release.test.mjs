import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { once } from "node:events";
import { copyFile, mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

test("official releases preserve old asset bytes across cutover and rollback", async (t) => {
	const root = await mkdtemp(join(tmpdir(), "rothcold-releases-"));
	t.after(() => rm(root, { recursive: true, force: true }));
	const reservation = createServer().listen(0, "127.0.0.1");
	await once(reservation, "listening");
	const { port } = reservation.address();
	await new Promise((resolve) => reservation.close(resolve));
	for (const version of ["a", "b"]) {
		const dir = join(root, version);
		await mkdir(join(dir, "dist/brand"), { recursive: true });
		for (const file of ["server.mjs", "deployment.mjs"])
			await copyFile(new URL(`../${file}`, import.meta.url), join(dir, file));
		await writeFile(
			join(dir, "default-web-config.json"),
			JSON.stringify({
				defaultBackend: "host",
				backends: {
					host: { label: "Official", upstream: "https://example.test/noise" },
				},
				official: { version: 1, backend: "host", pin: "01".repeat(32) },
			}),
		);
		for (const file of [
			"app.js",
			"theme.js",
			"offline.js",
			"brand/icon-light.svg",
			"brand/icon-dark.svg",
			"licenses.md",
			"private.txt",
		])
			await writeFile(join(dir, "dist", file), `${version}:${file}`);
		for (const file of ["privacy.html", "terms.html"])
			await copyFile(
				new URL(`../public/${file}`, import.meta.url),
				join(dir, "dist", file),
			);
		await writeFile(
			join(dir, "dist/app.css"),
			'x{background:url("/brand/icon-light.svg")}',
		);
		await writeFile(
			join(dir, "dist/index.html"),
			'<script src="/app.js"></script><link rel="stylesheet" href="/app.css">',
		);
	}
	const get = (path, headers) =>
		fetch(`http://127.0.0.1:${port}${path}`, { headers });
	const pages = new Map();
	for (const [version, previous] of [
		["a", null],
		["b", "a"],
		["a", "b"],
	]) {
		const child = spawn(process.execPath, [join(root, version, "server.mjs")], {
			env: {
				ROTHCOLD_WEB_PORT: String(port),
				...(previous && {
					ROTHCOLD_WEB_PREVIOUS_DIST: join(root, previous, "dist"),
				}),
			},
			stdio: ["ignore", "pipe", "inherit"],
		});
		const exit = once(child, "exit");
		try {
			await Promise.race([
				once(child.stdout, "data"),
				exit.then(() => assert.fail("edge did not start")),
			]);
			const manifest = await get("/release.json");
			const { assets } = await manifest.json();
			const worker = await get("/offline.js");
			assert.equal(worker.headers.get("cache-control"), "no-store");
			const script = await worker.text();
			assert.ok(script.includes(assets["/app.js"]));
			assert.ok(
				!script.includes("/auth/callback") && !script.includes("/noise/"),
			);
			const page = await get("/");
			assert.equal(page.headers.get("cache-control"), "no-cache");
			assert.equal(
				(await get("/", { "If-None-Match": page.headers.get("etag") })).status,
				304,
			);
			assert.equal(
				(
					await get("/release.json", {
						"If-None-Match": manifest.headers.get("etag"),
					})
				).status,
				304,
			);
			const html = await page.text();
			assert.ok(html.includes(`src="${assets["/app.js"]}"`));
			assert.ok(html.includes(`href="${assets["/app.css"]}"`));
			assert.equal((await get("/private.txt")).status, 404);
			assert.equal((await get("/licenses.md")).status, 200);
			for (const path of ["/privacy", "/terms"]) {
				const legal = await get(path);
				assert.equal(legal.status, 200);
				const text = await legal.text();
				assert.ok(text.includes("mailto:rothcold@gmail.com"));
				assert.ok(text.includes(`href="${assets["/app.css"]}"`));
			}
			if (pages.has(version)) assert.deepEqual(assets, pages.get(version));
			pages.set(version, assets);
			for (const [owner, paths] of pages) {
				for (const [path, url] of Object.entries(paths)) {
					const res = await get(url);
					const body = await res.text();
					assert.equal(
						res.headers.get("cache-control"),
						"public, max-age=31536000, immutable",
					);
					assert.equal(
						url,
						`/assets/${createHash("sha256").update(body).digest("hex")}${path}`,
					);
					assert.equal(
						body,
						path === "/app.css"
							? `x{background:url("${paths["/brand/icon-light.svg"]}")}`
							: `${owner}:${path.slice(1)}`,
					);
				}
			}
		} finally {
			child.kill();
			await exit;
		}
	}
});
