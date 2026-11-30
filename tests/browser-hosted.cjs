#!/usr/bin/env node
const assert = require("node:assert/strict");
const { createHash, createPublicKey, randomUUID } = require("node:crypto");
const { mkdir, readFile } = require("node:fs/promises");
const path = require("node:path");
const { chromium } = require(process.env.PLAYWRIGHT_DIR || "playwright");
const { themeScreens } = require("./browser-theme.cjs");

const origin = process.env.HOSTED_WEB_ORIGIN;
const certificate = process.env.HOSTED_WEB_CERT;
const username = process.env.HOSTED_WEB_USERNAME;
const password = process.env.HOSTED_WEB_PASSWORD;
const checkpoint = process.env.HOSTED_WEB_CHECKPOINT ?? "full";
const settingsLink = (page) => page.getByRole("link", { name: "Settings", exact: true });
const turns = (page) => page.locator("#turns article[data-turn]");
const reply = (page) => page.locator("#compose [contenteditable=true]");
const nonce = randomUUID().slice(0, 8);

async function screenshots(page, name) {
	if (!process.env.SHOTS) return;
	for (const width of [1100, 375]) {
		await page.setViewportSize({ width, height: 820 });
		await themeScreens(page, `${name}-${width}`, [["h1"]]);
	}
	await page.setViewportSize({ width: 1100, height: 820 });
}

async function signIn(page, name) {
	await page.getByLabel("Username", { exact: true }).fill(username);
	await page.getByLabel("Password", { exact: true }).fill(password);
	await page.getByLabel("Device name (optional)").fill(name);
	await page.getByRole("button", { name: "Open workspace" }).click();
	await settingsLink(page).waitFor();
}

async function waitForLogin(page) {
	await page.getByRole("heading", { name: "Sign in", exact: true }).waitFor();
	await page.getByText("with a verified Noise pin.", { exact: false }).waitFor();
	for (const name of ["Owner token", "Trusted backend", "Trusted Noise pin"])
		assert.equal(await page.getByLabel(name, { exact: true }).count(), 0);
}

async function checkStoredProof(page) {
	const browserState = await page.evaluate(async () => {
		const devices = await new Promise((resolve, reject) => {
			const req = indexedDB.open("rothcold-noise-devices", 1);
			req.onerror = () => reject(req.error);
			req.onsuccess = () => {
				const db = req.result;
				const query = db.transaction("devices").objectStore("devices").getAll();
				query.onerror = () => reject(query.error);
				query.onsuccess = () => {
					resolve(query.result.map(({ privateKey, ...fields }) => ({
						extractable: privateKey.extractable,
						keyType: privateKey.type,
						fields: Object.keys(fields).sort(),
					})));
					db.close();
				};
			};
		});
		return { devices, preferences: JSON.stringify(localStorage) + JSON.stringify(sessionStorage) + document.cookie };
	});
	assert.deepEqual(browserState.devices, [{ extractable: false, keyType: "private", fields: ["id", "publicKey"] }]);
	assert.ok(!browserState.preferences.includes(password), "password is not persisted");
}

async function checkIntegration(page) {
	await settingsLink(page).click();
	const token = page.locator("#hermes-integration-token");
	await page.getByText("Not authorized.", { exact: true }).waitFor();
	await page.getByRole("button", { name: "Connect Hermes", exact: true }).click();
	await token.waitFor();
	const original = await token.textContent();
	assert.ok(original.length > 24, "integration issued a bearer");
	const persistent = await page.evaluate(() => JSON.stringify(localStorage) + JSON.stringify(sessionStorage) + document.cookie);
	assert.ok(!persistent.includes(original), "integration bearer is not persisted");
	await page.getByText("Authorized. Hermes has not contacted Host yet.").waitFor();
	await page.getByRole("button", { name: "Hide token" }).click();
	await token.waitFor({ state: "detached" });
	await page.reload();
	await page.getByRole("button", { name: "Reconnect Hermes" }).click();
	assert.equal(await token.count(), 0, "existing bearer is not recovered by status or reload");
	await page.getByRole("button", { name: "Rotate integration token" }).click();
	await token.waitFor();
	assert.ok((await token.textContent()) !== original, "rotation issued a different bearer");
	await page.getByRole("button", { name: "Revoke", exact: true }).click();
	await page.getByRole("button", { name: "Revoke Hermes access" }).click();
	await page.getByText("Not authorized.", { exact: true }).waitFor();
	await token.waitFor({ state: "detached" });
	await checkStoredProof(page);
	await screenshots(page, "official-settings-integration");
}

async function openHash(page, hash) {
	await page.evaluate((id) => { location.hash = id; }, hash);
}

async function sendReply(page, text) {
	const editor = reply(page);
	await editor.fill(text);
	await editor.press("Enter");
	await page.locator("#turns").getByText(text, { exact: true }).waitFor();
}

async function createHistory(page, count) {
	await openHash(page, "channel/general");
	const create = page.locator("#create [contenteditable=true]");
	await create.waitFor();
	const label = (i) => `Hosted ${nonce} thread-${count} row-${String(i).padStart(3, "0")}`;
	await create.fill(label(1));
	await create.press("Enter");
	await page.locator("#turns").getByText(label(1), { exact: true }).waitFor();
	const chat = new URL(page.url()).hash.slice(1);
	assert.match(chat, /^[0-9a-f-]{36}$/);
	for (let i = 2; i <= count; i++) await sendReply(page, label(i));
	return { chat, label, count };
}

async function firstVisibleTurn(page) {
	return page.locator("#turns").evaluate((el) => {
		const top = el.getBoundingClientRect().top;
		const row = [...el.querySelectorAll("[data-turn]")].find((node) => node.getBoundingClientRect().bottom > top);
		return row && { id: row.dataset.turn, offset: row.getBoundingClientRect().top - top };
	});
}

async function verifyLatestPage(page, fixture, requestCount) {
	const { chat, label, count } = fixture;
	const before = requestCount();
	const started = performance.now();
	await openHash(page, chat);
	await page.locator("#turns").getByText(label(count), { exact: true }).waitFor();
	const coldMs = Math.round(performance.now() - started);
	await page.waitForFunction(() => {
		const el = document.getElementById("turns");
		return el.scrollHeight - el.clientHeight - el.scrollTop < 48;
	});
	assert.equal(await turns(page).count(), 20, `${count}-turn exact cold page size`);
	assert.equal(await turns(page).first().getByText(label(count - 19), { exact: true }).count(), 1);
	assert.equal(await page.locator("#turns").getByText(label(1), { exact: true }).count(), 0, "oldest row was not prefetched");
	const coldRecords = requestCount() - before;
	assert.ok(coldRecords > 0 && coldRecords < 15, `${count}-turn cold view must not require per-turn records`);
	console.log(`Hosted ${count}-turn cold view: ${coldMs} ms, ${coldRecords} outgoing Noise records (includes incidental workspace reads)`);

	const older = page.getByRole("button", { name: "Load earlier messages", exact: true });
	await page.locator("#turns").evaluate((el) => { el.scrollTop = 128; });
	await page.getByRole("button", { name: "Jump to latest" }).waitFor();
	const anchor = await firstVisibleTurn(page);
	assert.ok(anchor, "initial anchor before earlier page");
	await older.evaluate((button) => button.click());
	await page.waitForFunction(() => document.querySelectorAll("#turns [data-turn]").length === 40);
	await page.waitForFunction(({ id, offset }) => {
		const el = document.getElementById("turns");
		const row = el.querySelector(`[data-turn="${id}"]`);
		return Math.abs(row.getBoundingClientRect().top - el.getBoundingClientRect().top - offset) < 3;
	}, anchor);
	await page.getByRole("button", { name: "Jump to latest" }).click();
	await page.locator("#turns").getByText(label(count), { exact: true }).waitFor();
	await screenshots(page, `official-latest-history-${count}`);

	await settingsLink(page).click();
	await page.getByRole("heading", { name: "Settings", exact: true }).waitFor();
	const warmStart = performance.now();
	const warmBefore = requestCount();
	await openHash(page, chat);
	await page.locator("#turns").getByText(label(count), { exact: true }).waitFor();
	assert.equal(await turns(page).count(), 20, "warm reopen restores the hot page, not all earlier pages");
	console.log(`Hosted ${count}-turn warm view: ${Math.round(performance.now() - warmStart)} ms, ${requestCount() - warmBefore} outgoing Noise records before visible`);
}

async function main() {
	assert.ok(checkpoint === "full" || checkpoint === "account-history", "unknown hosted browser checkpoint");
	assert.match(origin || "", /^https:\/\/127\.0\.0\.1:[0-9]+$/, "requires a disposable official loopback HTTPS fixture");
	assert.ok(certificate && username && password, "set HOSTED_WEB_CERT, HOSTED_WEB_USERNAME and HOSTED_WEB_PASSWORD for the disposable fixture");
	const cert = await readFile(certificate);
	const spki = createHash("sha256").update(createPublicKey(cert).export({ type: "spki", format: "der" })).digest("base64");
	if (process.env.SHOTS) await mkdir(process.env.SHOTS, { recursive: true });
	const browser = await chromium.launch({ executablePath: process.env.CHROMIUM, args: [`--ignore-certificate-errors-spki-list=${spki}`] });
	try {
		const options = { viewport: { width: 1100, height: 820 }, colorScheme: "dark" };
		const writer = await browser.newContext(options);
		const primary = await writer.newPage();
		await primary.goto(origin);
		await waitForLogin(primary);
		await screenshots(primary, "official-account-sign-in");
		await signIn(primary, `Hosted writer ${nonce}`);
		if (checkpoint === "full") await checkIntegration(primary);
		else {
			await settingsLink(primary).click();
			await primary.getByText(`Hosted writer ${nonce} (this device)`).waitFor();
			assert.equal(await primary.getByRole("heading", { name: "Hermes integration" }).count(), 0);
			await checkStoredProof(primary);
			await primary.reload();
			await primary.getByText(`Hosted writer ${nonce} (this device)`).waitFor();
			console.log("Hosted account/history checkpoint: integration capability not advertised; token UI not exercised");
		}
		const first = await createHistory(primary, 48);
		const second = await createHistory(primary, 128);

		const reader = await browser.newContext(options);
		const page = await reader.newPage();
		let requests = 0;
		page.on("websocket", (socket) => socket.on("framesent", () => { requests++; }));
		await page.goto(origin);
		await waitForLogin(page);
		await signIn(page, `Hosted reader ${nonce}`);
		await verifyLatestPage(page, first, () => requests);
		await verifyLatestPage(page, second, () => requests);
		const marker = `Hosted ${nonce} cross-device append`;
		const start = performance.now();
		await sendReply(primary, marker);
		console.log(`Hosted send to visible owner row: ${Math.round(performance.now() - start)} ms`);
		await page.locator("#turns").getByText(marker, { exact: true }).waitFor();
		assert.equal(await page.locator("#turns").getByText(marker, { exact: true }).count(), 1);

		await settingsLink(primary).click();
		await primary.getByRole("button", { name: `Revoke Hosted reader ${nonce}` }).click();
		await waitForLogin(page);
		assert.equal(await turns(page).count(), 0, "revoked session leaves no private history in the DOM");
		console.log(`Hosted Chromium (${checkpoint}) passed: verified sign-in and proof restore, 48/128-turn history with warm reopen and prepend anchor, device revocation${checkpoint === "full" ? ", one-time integration rotate/revoke" : ""}`);
	} finally {
		await browser.close();
	}
}

main().catch((error) => {
	// Never emit Playwright call logs or content from a credential fill/reveal.
	console.error(`${error.name}: hosted Chromium checkpoint failed at ${error.stack?.split("\n").find((line) => line.includes("browser-hosted.cjs:"))?.trim() || path.basename(__filename)}`);
	process.exitCode = 1;
});
