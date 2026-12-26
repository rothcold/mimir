#!/usr/bin/env node
const assert = require("node:assert/strict");
const { spawn } = require("node:child_process");
const { once } = require("node:events");
const { createHash, createPublicKey, randomUUID } = require("node:crypto");
const { mkdir, readFile } = require("node:fs/promises");
const { request } = require("node:https");
const { createInterface } = require("node:readline");
const path = require("node:path");
const { chromium } = require(process.env.PLAYWRIGHT_DIR || "playwright");
const { themeScreens } = require("./browser-theme.cjs");

const origin = process.env.HOSTED_WEB_ORIGIN;
const certificate = process.env.HOSTED_WEB_CERT;
const connectorOrigin = process.env.HOSTED_WEB_INTEGRATION_ORIGIN;
const username = process.env.HOSTED_WEB_USERNAME;
const password = process.env.HOSTED_WEB_PASSWORD;
const checkpoint = process.env.HOSTED_WEB_CHECKPOINT ?? "full";
const settingsLink = (page) => page.getByRole("link", { name: "Settings", exact: true });
const turns = (page) => page.locator("#turns article[data-turn]");
const reply = (page) => page.locator("#compose [contenteditable=true]");
const nonce = randomUUID().slice(0, 8);

async function screenshots(page, name, timeSelector) {
	if (!process.env.SHOTS) return;
	const widths = name.startsWith("multi-agent-") ? [1240, 768, 390, 320] : [1100, 375];
	for (const width of widths) {
		await page.setViewportSize({ width, height: 820 });
		if (name === "multi-agent-knowledge") {
			await page.getByRole("heading", { name: "Agent library" }).evaluate(el => el.parentElement.scrollIntoView({ block: "center" }));
		}
		await themeScreens(page, `${name}-${width}`, [["h1"], ...(timeSelector ? [[timeSelector]] : [])]);
	}
	await page.setViewportSize({ width: 1100, height: 820 });
}

async function signIn(page, name, passphrase = password) {
	await page.getByLabel("Username or verified email", { exact: true }).fill(username);
	await page.getByLabel("Password", { exact: true }).fill(passphrase);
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

async function checkDeniedPassword(page) {
	const field = page.getByLabel("Password", { exact: true });
	await page.getByLabel("Username or verified email", { exact: true }).fill(username);
	await field.fill(`unrecognized-${nonce}`);
	await page.getByRole("button", { name: "Open workspace" }).click();
	await page.getByRole("status").filter({ hasText: "Sign-in denied. Check your username and password." }).waitFor();
	assert.equal(await field.inputValue(), "", "denied credential is not retained by the form");
	await waitForLogin(page);
}

async function browserState(page) {
	return page.evaluate(async () => {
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
}

async function checkStoredProof(page) {
	const state = await browserState(page);
	assert.deepEqual(state.devices, [{ extractable: false, keyType: "private", fields: ["id", "publicKey"] }]);
	assert.ok(!state.preferences.includes(password), "password is not persisted");
}

// The legacy grant operations are still real authenticated Noise calls, but never run in Web.
async function nativeObserver() {
	const addr = process.env.HOSTED_WEB_NATIVE_ADDR;
	const pin = process.env.HOSTED_WEB_PIN;
	assert.match(addr, /^127\.0\.0\.1:[1-9][0-9]+$/);
	assert.match(pin, /^[0-9a-f]{64}$/);
	const child = spawn(process.env.HOST_NOISE_FIXTURE, [addr, pin], { stdio: ["pipe", "pipe", "ignore"] });
	const output = createInterface({ input: child.stdout });
	const lines = output[Symbol.asyncIterator]();
	const exit = once(child, "exit");
	function wait(promise, message) {
		let timer;
		const timeout = new Promise((_, reject) => { timer = setTimeout(() => reject(new Error(message)), 8000); });
		return Promise.race([promise, timeout]).finally(() => clearTimeout(timer));
	}
	async function exchange(request) {
		await new Promise((resolve, reject) => child.stdin.write(JSON.stringify(request) + "\n", (error) => error ? reject(error) : resolve()));
		const line = await wait(lines.next(), "native Noise operation timeout");
		assert.ok(!line.done, "native Noise fixture stopped");
		return JSON.parse(line.value);
	}
	async function close() {
		child.stdin.end();
		try { await wait(exit, "native Noise fixture did not exit"); } finally {
			child.kill("SIGKILL");
			output.close();
		}
	}
	try {
		const login = await exchange({ type: "login_native_password", pin: [...Buffer.from(pin, "hex")], username, password,
			name: "Legacy integration fixture" });
		assert.equal(login.type, "native_login");
		return { call: (type) => exchange({ type }), close };
	} catch (error) {
		await close();
		throw error;
	}
}

function integrationToken(reply) {
	assert.equal(reply.type, "integration_issued");
	assert.ok(/^[A-Za-z0-9_-]{43}$/.test(reply.token), "native grant is a one-time bearer");
	return reply.token;
}

async function checkLegacyIntegration(page, cert, observer) {
	const initial = await observer.call("integration_status");
	const issued = await observer.call("issue_integration");
	const bound = await observer.call("integration_status");
	const rotated = await observer.call("issue_integration");
	const revoked = await observer.call("revoke_integration");
	const empty = await observer.call("integration_status");
	assert.equal(initial.bound, false);
	const original = integrationToken(issued);
	const newToken = integrationToken(rotated);
	assert.ok(newToken !== original, "rotation issued a different bearer");
	assert.equal(bound.bound, true);
	assert.equal(bound.last_seen, null);
	assert.equal(revoked.type, "ok");
	assert.equal(empty.bound, false);
	for (const status of [initial, bound, empty]) assert.ok(!Object.hasOwn(status, "token"));
	for (const secret of [original, newToken]) await connectorPost(cert, secret, "connect", {}, undefined, 401);
	await settingsLink(page).click();
	const { preferences } = await browserState(page);
	for (const secret of [original, newToken]) assert.ok(!preferences.includes(secret));
	await checkStoredProof(page);
	await screenshots(page, "official-settings");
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

async function recordedTime(locator, before) {
	await locator.waitFor();
	const iso = await locator.getAttribute("datetime");
	assert.match(iso, /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.000Z$/);
	const expected = await locator.evaluate((time) => new Intl.DateTimeFormat(undefined, {
		dateStyle: "medium", timeStyle: "short",
	}).format(new Date(time.dateTime)));
	assert.equal(await locator.textContent(), expected, "visible label uses this browser's locale and zone");
	if (before !== undefined) {
		const recorded = Date.parse(iso);
		assert.ok(recorded >= Math.floor(before / 1000) * 1000 && recorded <= Date.now(), "real server capture is within the commit interval");
	}
	return iso;
}

const ownerTime = (row) => row.locator(".user-turn .speaker time.message-time");
const answerTime = (row) => row.locator(".assistant-turn .speaker time.message-time");

async function checkTimeLayout(page, row) {
	for (const width of [1100, 375]) {
		await page.setViewportSize({ width, height: 820 });
		await row.scrollIntoViewIfNeeded();
		const fits = await row.evaluate((article) => {
			const history = article.closest("#turns").getBoundingClientRect();
			return [...article.querySelectorAll("time")].every((time) => {
				const box = time.getBoundingClientRect();
				return box.width > 0 && box.left >= history.left && box.right <= history.right;
			});
		});
		assert.ok(fits, `conversation timestamps fit the ${width}px viewport`);
	}
	await page.setViewportSize({ width: 1100, height: 820 });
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
	const firstRow = turns(page).first();
	const firstTurn = await firstRow.getAttribute("data-turn");
	const firstSent = await recordedTime(ownerTime(firstRow));
	assert.equal(await answerTime(firstRow).count(), 0, "pending reply placeholder has no timestamp");
	assert.match(chat, /^[0-9a-f-]{36}$/);
	for (let i = 2; i <= count; i++) await sendReply(page, label(i));
	return { chat, label, count, firstTurn, firstSent };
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
	assert.equal(await ownerTime(turns(page)).count(), 20, "each projected latest-page owner row has its time");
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
	await screenshots(page, `official-latest-history-${count}`, ".user-turn time.message-time");

	await settingsLink(page).click();
	await page.getByRole("heading", { name: "Settings", exact: true }).waitFor();
	const warmStart = performance.now();
	const warmBefore = requestCount();
	await openHash(page, chat);
	await page.locator("#turns").getByText(label(count), { exact: true }).waitFor();
	assert.equal(await turns(page).count(), 20, "warm reopen restores the hot page, not all earlier pages");
	console.log(`Hosted ${count}-turn warm view: ${Math.round(performance.now() - warmStart)} ms, ${requestCount() - warmBefore} outgoing Noise records before visible`);
}

function connectorPost(cert, token, route, body = {}, connection, expected = 200) {
	return new Promise((resolve, reject) => {
		const payload = JSON.stringify(body);
		const headers = {
			...(token && { Authorization: `Bearer ${token}` }),
			"Content-Type": "application/json",
			"Content-Length": Buffer.byteLength(payload),
			...(connection && { "X-Rothcold-Connection": connection }),
		};
		const endpoint = checkpoint === "multi-agent" ? route : `/integration/v1/${route}`;
		const req = request(connectorOrigin + endpoint, { method: "POST", ca: cert, headers }, (res) => {
			res.setEncoding("utf8");
			let text = "";
			res.on("data", (chunk) => {
				text += chunk;
				if (text.length > 128 * 1024) req.destroy(new Error("Oversized connector fixture response"));
			});
			res.on("end", () => {
				if (res.statusCode !== expected) return reject(new Error(`Connector route returned ${res.statusCode}, expected ${expected}`));
				try { resolve(text ? JSON.parse(text) : null); } catch (error) { reject(error); }
			});
		});
		req.on("error", reject);
		req.setTimeout(6000, () => req.destroy(new Error("Connector fixture timeout")));
		req.end(payload);
	});
}

async function checkLateFinal(primary, reader, fixture, cert, observer) {
	// Start a real second browser connection behind the controllable test tunnel.
	let drop;
	await reader.routeWebSocket(/\/noise\/[a-z0-9-]+$/, (socket) => {
		socket.connectToServer();
		drop = () => socket.close({ code: 1000, reason: "Displaced disposable fixture" });
	});
	await reader.reload();
	await settingsLink(reader).waitFor();
	await openHash(reader, fixture.chat);
	const latest = reader.locator("#turns").getByText(fixture.label(fixture.count), { exact: true });
	await latest.waitFor();
	assert.ok(drop, "reader uses a controllable WSS session");
	const token = integrationToken(await observer.call("issue_integration"));
	const { connection } = await connectorPost(cert, token, "connect");
	assert.ok(connection, "connector obtains a current-generation handle");
	const turn = await connectorPost(cert, token, "claim", { backend: "hermes" }, connection);
	assert.equal(turn.id, fixture.firstTurn, "the connector claimed the first FIFO turn");
	assert.equal(turn.chat, fixture.chat);
	await connectorPost(cert, token, "admission", { id: turn.id, accepted: true }, connection);
	assert.ok((await observer.call("integration_status")).last_seen, "native observer sees connector contact");
	await openHash(primary, fixture.chat);
	const primaryRow = turns(primary).filter({ hasText: fixture.label(1) });
	const earlier = primary.getByRole("button", { name: "Load earlier messages", exact: true });
	await earlier.evaluate((button) => button.click());
	await primary.waitForFunction(() => document.querySelectorAll("#turns [data-turn]").length === 40);
	await earlier.evaluate((button) => button.click());
	await primaryRow.waitFor();
	const beforeActivity = Date.now();
	for (const kind of ["progress", "commentary"]) {
		await connectorPost(cert, token, "update", { chat: turn.chat, turn: turn.id, id: `fixture-${kind}`, kind, text: `Fixture ${kind}` }, connection);
	}
	await primaryRow.scrollIntoViewIfNeeded();
	const activity = primaryRow.locator(".activity-list");
	await activity.getByText("Fixture progress", { exact: true }).waitFor();
	await activity.getByText("Fixture commentary", { exact: true }).waitFor();
	for (const time of await activity.locator("time").all()) await recordedTime(time, beforeActivity);
	assert.equal(await activity.locator("time").count(), 2);
	assert.equal(await answerTime(primaryRow).count(), 0, "activity is not a final reply");
	await screenshots(primary, "official-history-activity-time", ".activity-list time.message-time");
	const replacement = await connectorPost(cert, token, "connect");
	await primaryRow.getByText("Stop waiting and continue in this thread", { exact: true }).click();
	await primaryRow.getByRole("button", { name: "Confirm and continue" }).click();
	await primaryRow.getByText(/^Stopped waiting/).waitFor();
	assert.equal(await answerTime(primaryRow).count(), 0, "released turn has no final yet");
	// The writer was scrolled to the released turn. Leave it before the final
	// arrives, or its foreground receipt can race the reader's first-unread jump.
	await settingsLink(primary).click();
	await primaryRow.waitFor({ state: "detached" });

	drop();
	await reader.getByText(/Reconnecting automatically/).waitFor();
	assert.ok(await latest.isVisible(), "a temporary disconnect keeps the displayed thread");
	const marker = `Hosted ${nonce} late reply to the first turn`;
	const beforeFinal = Date.now();
	await connectorPost(cert, token, "final", { chat: turn.chat, id: turn.id, text: marker }, connection);
	await reader.getByText(/Reconnecting automatically/).waitFor({ state: "hidden" });
	await latest.waitFor();
	assert.equal(await turns(reader).count(), 20);
	assert.equal(await reader.locator("#turns").getByText(marker, { exact: true }).count(), 0, "unloaded late final is not appended to newest page");

	await reader.getByRole("link", { name: /Notifications [0-9]+ unread/ }).click();
	const event = reader.locator(".inbox-pane li").filter({ hasText: marker });
	await event.getByText("1 unread", { exact: true }).waitFor();
	await openHash(reader, fixture.chat);
	await latest.waitFor();
	const older = reader.getByRole("button", { name: "Load earlier messages", exact: true });
	await older.evaluate((button) => button.click());
	await reader.waitForFunction(() => document.querySelectorAll("#turns [data-turn]").length === 40);
	await older.evaluate((button) => button.click());
	const finalRow = reader.locator(`#turns [data-turn="${turn.id}"]`);
	const final = finalRow.getByText(marker, { exact: true });
	await final.waitFor();
	await finalRow.getByText("Late reply after you stopped waiting", { exact: true }).waitFor();
	assert.equal(await recordedTime(ownerTime(finalRow)), fixture.firstSent);
	assert.ok(await recordedTime(answerTime(finalRow), beforeFinal) > fixture.firstSent);
	assert.equal(await reader.locator("#turns").getByText(marker, { exact: true }).count(), 1, "late final appears on its original turn exactly once");
	assert.equal(await reader.getByRole("link", { name: "Notifications 1 unread" }).count(), 1, "fetching earlier pages is not a receipt");
	await reader.bringToFront();
	await reader.getByRole("link", { name: "Notifications 1 unread" }).click();
	await event.getByText("1 unread", { exact: true }).waitFor();
	await openHash(reader, fixture.chat);
	await latest.waitFor();
	assert.equal(await finalRow.count(), 0, "earliest unread is outside the reopened window");
	await reader.getByRole("button", { name: "First unread", exact: true }).click();
	await reader.getByRole("link", { name: "Notifications 0 unread" }).waitFor();
	assert(await finalRow.getByText("Unread", { exact: true }).evaluate(el => {
		const box = el.closest("#turns").getBoundingClientRect();
		const marker = el.getBoundingClientRect();
		return marker.top >= box.top && marker.bottom <= box.bottom;
	}), "the jump reveals the paged late final and keeps its marker after the receipt");
	await checkTimeLayout(reader, finalRow);
	await screenshots(reader, "official-history-late-final", ".assistant-turn .speaker time.message-time");
	await reader.getByRole("link", { name: /Notifications [0-9]+ unread/ }).click();
	await event.getByText("Read", { exact: true }).waitFor();

	const deliveryId = randomUUID();
	const delivery = `Hosted ${nonce} unsolicited delivery`;
	const beforePush = Date.now();
	await connectorPost(cert, token, "push", { chat: turn.chat, id: deliveryId, text: delivery }, replacement.connection);
	await openHash(reader, fixture.chat);
	const deliveryRow = reader.locator(`#turns [data-turn="${deliveryId}"]`);
	await deliveryRow.getByText(delivery, { exact: true }).waitFor();
	assert.equal(await deliveryRow.locator(".user-turn").count(), 0, "push has no owner row");
	await recordedTime(answerTime(deliveryRow), beforePush);
	await checkTimeLayout(reader, deliveryRow);
	await screenshots(reader, "official-history-delivery-time", ".assistant-turn .speaker time.message-time");

	assert.equal((await observer.call("revoke_integration")).type, "ok");
	await connectorPost(cert, token, "connect", {}, undefined, 401);
	console.log("Hosted late final: authenticated FIFO claim, original turn restored after reconnect, unread until actually visible, old connector denied after revoke");
}

function passwordForm(page) {
	const section = page.getByRole("region", { name: "06 / Password", exact: true });
	const fields = ["Current password", "New password", "Confirm new password"].map((label) => section.getByLabel(label, { exact: true }));
	return {
		section, fields,
		async submit(current, next, confirmation = next) {
			await fields[0].fill(current);
			await fields[1].fill(next);
			await fields[2].fill(confirmation);
			await section.getByRole("button", { name: "Change password", exact: true }).click();
		},
	};
}

async function checkPasswordChange(primary, observer, fixture) {
	const next = `fixture-password-change-${randomUUID()}`;
	await signIn(observer, "Password change observer");
	await settingsLink(primary).click();
	const form = passwordForm(primary);
	for (const [index, field] of form.fields.entries()) {
		assert.equal(await field.getAttribute("type"), "password");
		assert.equal(await field.getAttribute("autocomplete"), index ? "new-password" : "current-password");
	}
	await form.submit(password, next, `${next}-mismatch`);
	await form.section.getByRole("alert").getByText("New passwords do not match.").waitFor();
	for (const field of form.fields) assert.equal((await field.inputValue()).length, 0);
	await form.submit(`wrong-${nonce}`, next);
	await form.section.getByRole("alert").getByText("Current password is incorrect").waitFor();
	for (const field of form.fields) assert.equal((await field.inputValue()).length, 0);
	await settingsLink(primary).waitFor();
	for (const width of [1100, 375]) {
		await primary.setViewportSize({ width, height: 820 });
		await form.section.evaluate((el) => el.scrollIntoView({ block: "start" }));
		await form.fields[0].focus();
		await themeScreens(primary, "official-settings-password", [
			[".settings-password h2"],
			["#password-policy"],
			[".settings-password input", "border-top-color", "parent"],
			[".settings-password input:focus-visible", "outline-color", "parent"],
			[".password-error"],
			[".settings-password .primary-action"],
		]);
	}
	await primary.setViewportSize({ width: 1100, height: 820 });
	await form.submit(password, next);
	await waitForLogin(primary);
	await primary.getByRole("status").getByText("Password changed. Sign in with your new password.").waitFor();
	assert.equal((await browserState(primary)).devices.length, 0, "initiating browser removes its device key");
	await waitForLogin(observer);
	assert.equal(await turns(observer).count(), 0, "every revoked browser clears private content");
	await primary.getByLabel("Username or verified email", { exact: true }).fill(username);
	await primary.getByLabel("Password", { exact: true }).fill(password);
	await primary.getByRole("button", { name: "Open workspace" }).click();
	await primary.getByRole("status").getByText("Sign-in denied. Check your username and password.").waitFor();
	await signIn(primary, "New password session", next);
	await openHash(primary, fixture.chat);
	await primary.locator("#turns").getByText(fixture.label(fixture.count), { exact: true }).waitFor();
	assert.ok(!(await browserState(primary)).preferences.includes(next), "new password is not persisted");
	return next;
}

async function checkLostPasswordReceipt(primary, observer, current) {
	const next = `fixture-password-receipt-${randomUUID()}`;
	await signIn(observer, "Password receipt observer", current);
	const packetLength = 17 + Buffer.byteLength(JSON.stringify({ type: "change_password", current_password: current, new_password: next }));
	let forwarded = 0;
	let drop;
	await primary.routeWebSocket(/\/noise\/[a-z0-9-]+$/, (socket) => {
		const server = socket.connectToServer();
		let suppress = false;
		socket.onMessage((packet) => {
			if (Buffer.isBuffer(packet) && packet.length === packetLength) {
				forwarded++;
				suppress = true;
				drop = () => socket.close({ code: 1000, reason: "Disposable lost receipt" });
			}
			server.send(packet);
		});
		server.onMessage((packet) => { if (!suppress) socket.send(packet); });
	});
	await primary.reload();
	await settingsLink(primary).click();
	await passwordForm(primary).submit(current, next);
	// Wait for an independent device to observe revocation before dropping the receipt.
	await waitForLogin(observer);
	assert.ok(drop, "the encrypted mutation was forwarded through the fixture tunnel");
	drop();
	await waitForLogin(primary);
	await primary.getByRole("status").getByText(/not confirmed and was not retried. Try your new password first/).waitFor();
	assert.equal((await browserState(primary)).devices.length, 0);
	assert.equal(forwarded, 1, "the password mutation is never replayed");
	await signIn(primary, "Lost receipt recovery session", next);
	return next;
}

async function checkAccountDeletion(primary, observer, current) {
	await signIn(observer, "Deletion observer", current);
	await settingsLink(primary).click();
	const section = primary.getByRole("region", { name: "08 / Delete account", exact: true });
	const field = section.getByLabel("Password", { exact: true });
	const submit = (value) => field.fill(value).then(() => section.getByRole("button", { name: "Delete account permanently", exact: true }).click());
	assert.equal(await field.getAttribute("type"), "password");
	assert.equal(await field.getAttribute("autocomplete"), "current-password");
	await submit(`wrong-${nonce}`);
	await section.getByRole("alert").getByText("Password is incorrect").waitFor();
	assert.equal(await field.inputValue(), "", "denied password is not retained by the form");
	await settingsLink(primary).waitFor();
	for (const width of [1100, 375]) {
		await primary.setViewportSize({ width, height: 820 });
		await section.evaluate((el) => el.scrollIntoView({ block: "start" }));
		await themeScreens(primary, "official-settings-delete-account", [
			[".settings-deletion h2"],
			[".settings-deletion p"],
			[".settings-deletion .password-error"],
			[".settings-deletion .danger-action"],
		]);
	}
	await primary.setViewportSize({ width: 1100, height: 820 });
	await submit(current);
	await waitForLogin(primary);
	await primary.getByRole("status").getByText("Your account was deleted.").waitFor();
	assert.equal((await browserState(primary)).devices.length, 0, "deleting browser removes its device key");
	await waitForLogin(observer);
	assert.equal(await turns(observer).count(), 0, "other browsers lose access and clear private content");
	await primary.getByLabel("Username or verified email", { exact: true }).fill(username);
	await primary.getByLabel("Password", { exact: true }).fill(current);
	await primary.getByRole("button", { name: "Open workspace" }).click();
	await primary.getByRole("status").getByText("Sign-in denied. Check your username and password.").waitFor();
}

async function checkKnowledge(page) {
	page.setDefaultTimeout(12000);
	const button = (name) => page.getByRole("button", { name, exact: true });
	const doc = page.locator(".knowledge-reader");
	const tree = page.getByRole("region", { name: "Files" });
	const text = page.locator("#knowledge-text");
	const save = button("Save");
	const shot = async (name) => {
		if (process.env.SHOTS) await page.screenshot({ path: path.join(process.env.SHOTS, `knowledge-${name}.png`) });
	};
	await page.goto(origin);
	await waitForLogin(page);
	await signIn(page, `Knowledge reader ${nonce}`);
	await page.getByRole("link", { name: "Knowledge", exact: true }).click();
	const notes = "二 notes-for-the-knowledge-base-release-checklist.md";
	for (const [name, heading] of [["one.md", "First document"], [notes, "Second document"]]) {
		await button("New text").click();
		assert.equal(await page.locator("#knowledge-path").inputValue(), "", "a published draft is not a new file");
		assert.equal(await text.inputValue(), "");
		await page.locator("#knowledge-path").fill(`work/${name}`);
		await text.fill(`# ${heading}\n\nRead **this** before the release.\n\n- Check the build\n- Review the notes\n`);
		await save.click();
		await doc.getByText(heading, { exact: true }).waitFor();
		await tree.getByRole("button", { name, exact: true }).waitFor();
	}
	const directory = await tree.elementHandle();
	await tree.getByText("one.md", { exact: true }).click();
	await doc.getByText("First document").waitFor();
	assert.ok(await directory.evaluate((node) => node.isConnected), "file navigation replaced the directory");
	await page.goBack();
	await doc.getByText("Second document").waitFor();
	await page.goForward();
	await doc.getByText("First document").waitFor();
	await shot("reader-desktop");
	await button("History").click();
	await page.locator(".knowledge-commit-row").first().waitFor();
	await shot("history");
	await button("Close").click();
	await page.evaluate(() => navigator.serviceWorker.ready.then(() => true));
	await page.waitForFunction(() => navigator.serviceWorker.controller !== null);
	await page.setViewportSize({width:390,height:844});
	await page.emulateMedia({colorScheme:"light"});
	await tree.waitFor({ state: "hidden" });
	await shot("reader-mobile");
	await page.context().setOffline(true);
	await page.reload();
	await page.getByText(/Reconnecting automatically/).waitFor();
	await button("Dismiss").click();
	await doc.getByText("First document").waitFor();
	await button("← File tree").click();
	await tree.getByRole("button", { name: "work/", expanded: true }).waitFor();
	await tree.getByText(notes, { exact: true }).click();
	await doc.getByText("Second document").waitFor();
	assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
	await button("Edit").click();
	await text.fill("# Offline draft\n\nNot yet published.");
	await page.getByText("Unpublished", { exact: true }).waitFor();
	assert.ok(await save.isDisabled());
	await shot("offline-draft");
	await page.reload();
	await doc.getByText("Offline draft").waitFor();
	await page.context().setOffline(false);
	await page.getByText(/Reconnecting automatically/).waitFor({state:"hidden"});
	await button("Edit").click();
	assert.equal(await text.inputValue(), "# Offline draft\n\nNot yet published.");
	await save.click();
	await doc.getByText("Offline draft").waitFor();
	await settingsLink(page).click();
	await button("Sign out this device").click();
	await waitForLogin(page);
	assert.equal(await page.evaluate(() => new Promise((resolve, reject) => {
		const db = indexedDB.open("rothcold-workspace-offline");
		db.onerror = () => reject(db.error);
		db.onsuccess = () => {
			const rows = db.result.transaction("cache").objectStore("cache").count();
			rows.onsuccess = () => resolve(rows.result);
		};
	})), 0, "logout removes the device's cached pages and drafts");
	console.log("Hosted knowledge: file URLs, history, offline restart, cached tree, drafts, reconnect, explicit publish and logout passed");
}

async function main() {
	assert.ok(["full", "account-history", "knowledge", "multi-agent"].includes(checkpoint), "unknown hosted browser checkpoint");
	assert.match(origin || "", /^https:\/\/127\.0\.0\.1:[0-9]+$/, "requires a disposable official loopback HTTPS fixture");
	if (checkpoint === "full" || checkpoint === "multi-agent") assert.match(connectorOrigin || "", /^https:\/\/127\.0\.0\.1:[0-9]+$/, "requires a separate disposable HTTPS connector ingress");
	assert.ok(certificate && username && password, "set HOSTED_WEB_CERT, HOSTED_WEB_USERNAME and HOSTED_WEB_PASSWORD for the disposable fixture");
	const cert = await readFile(certificate);
	const spki = createHash("sha256").update(createPublicKey(cert).export({ type: "spki", format: "der" })).digest("base64");
	if (process.env.SHOTS) await mkdir(process.env.SHOTS, { recursive: true });
	const browser = await chromium.launch({ executablePath: process.env.CHROMIUM, args: [`--ignore-certificate-errors-spki-list=${spki}`] });
	let native;
	try {
		const options = { viewport: { width: 1100, height: 820 }, colorScheme: "dark", locale: "en-US", timezoneId: "America/Los_Angeles" };
		const writer = await browser.newContext(options);
		const primary = await writer.newPage();
		if (checkpoint === "knowledge") {
			await checkKnowledge(primary);
			return;
		}
		const callback = await primary.goto(`${origin}/?code=synthetic-unexpected-callback&state=synthetic-unmatched`);
		assert.equal(callback.status(), 200, "GitHub callback loads the existing official Web root");
		assert.equal(callback.headers()["referrer-policy"], "no-referrer");
		assert.equal(callback.headers()["cache-control"], "no-store");
		await waitForLogin(primary);
		assert.equal(primary.url(), `${origin}/`, "unexpected callback query is scrubbed before rendering");
		assert.equal(await primary.getByText("synthetic-unexpected-callback").count(), 0);
		assert.equal(await primary.evaluate(async () => (await fetch("/?unknown=synthetic")).status), 404);
		await screenshots(primary, "official-account-sign-in");
		await checkDeniedPassword(primary);
		await signIn(primary, `Hosted writer ${nonce}`);
		if (checkpoint === "multi-agent") {
			const post = (route, body, token, session) => connectorPost(cert, token, route, body, session);
			await require("./noise-multi-agent.cjs")(primary, connectorOrigin, screenshots, post);
			return;
		}
		if (checkpoint === "full") {
			native = await nativeObserver();
			await checkLegacyIntegration(primary, cert, native);
		}
		else {
			await settingsLink(primary).click();
			await primary.getByText(`Hosted writer ${nonce} (this device)`).waitFor();
			assert.equal(await primary.getByRole("heading", { name: "Hermes integration" }).count(), 0);
			await checkStoredProof(primary);
			await primary.reload();
			await primary.getByText(`Hosted writer ${nonce} (this device)`).waitFor();
			console.log("Hosted account/history checkpoint: verified browser proof restores after reload");
		}
		const first = await createHistory(primary, 48);
		const second = await createHistory(primary, 128);

		const reader = await browser.newContext({ ...options, timezoneId: "Asia/Tokyo" });
		const page = await reader.newPage();
		let requests = 0;
		page.on("websocket", (socket) => socket.on("framesent", () => { requests++; }));
		await page.goto(origin);
		await waitForLogin(page);
		await signIn(page, `Hosted reader ${nonce}`);
		await verifyLatestPage(page, first, () => requests);
		await verifyLatestPage(page, second, () => requests);
		const marker = `Hosted ${nonce} cross-device append`;
		await primary.evaluate((markerText) => {
			const timeline = document.getElementById("turns");
			const observer = new MutationObserver(() => {
				const owner = [...timeline.querySelectorAll(".user-turn")].find((row) => row.querySelector(".message")?.textContent === markerText);
				if (!owner) return;
				observer.disconnect();
				window.fixtureFirstOwnerTime = owner.querySelector("time")?.dateTime ?? null;
			});
			observer.observe(timeline, { childList: true, subtree: true });
		}, marker);
		const beforeSend = Date.now();
		const start = performance.now();
		await sendReply(primary, marker);
		console.log(`Hosted send to visible owner row: ${Math.round(performance.now() - start)} ms`);
		await page.locator("#turns").getByText(marker, { exact: true }).waitFor();
		assert.equal(await page.locator("#turns").getByText(marker, { exact: true }).count(), 1);
		const writerRow = turns(primary).filter({ hasText: marker });
		const readerRow = turns(page).filter({ hasText: marker });
		const persisted = await recordedTime(ownerTime(readerRow), beforeSend);
		await primary.waitForFunction(() => "fixtureFirstOwnerTime" in window);
		assert.equal(await primary.evaluate(() => window.fixtureFirstOwnerTime), persisted, "the first visible owner time matches the independent device's persisted history");
		assert.equal(await recordedTime(ownerTime(writerRow)), persisted, "receipt reconciliation keeps the persisted time");
		assert.notEqual(await ownerTime(writerRow).textContent(), await ownerTime(readerRow).textContent(), "different browser zones show different labels for the same instant");
		if (native) {
			await checkLateFinal(primary, page, first, cert, native);
			await native.close();
			native = undefined;
		}

		await settingsLink(primary).click();
		await primary.getByRole("button", { name: `Revoke Hosted reader ${nonce}` }).click();
		await waitForLogin(page);
		assert.equal(await turns(page).count(), 0, "revoked session leaves no private history in the DOM");
		if (checkpoint === "full") {
			const next = await checkPasswordChange(primary, page, second);
			const current = await checkLostPasswordReceipt(primary, page, next);
			console.log("Hosted password Settings: masked fields, mismatch and wrong-password feedback, all-device revocation, new sign-in, lost receipt with no replay");
			await checkAccountDeletion(primary, page, current);
			console.log("Hosted account deletion: wrong-password feedback, other browsers signed out, sign-in denied afterwards");
		}
		console.log(`Hosted Chromium (${checkpoint}) passed: verified sign-in and proof restore, 48/128-turn history with warm reopen and prepend anchor, device revocation${checkpoint === "full" ? ", native legacy integration rotate/revoke" : ""}`);
	} finally {
		try { await native?.close(); } finally { await browser.close(); }
	}
}

main().catch((error) => {
	// Never emit Playwright call logs or content from a credential fill/reveal.
	console.error(`${error.name}: hosted Chromium checkpoint failed at ${error.stack?.split("\n").find((line) => line.includes("browser-host.cjs:"))?.trim() || path.basename(__filename)}`);
	process.exitCode = 1;
});
