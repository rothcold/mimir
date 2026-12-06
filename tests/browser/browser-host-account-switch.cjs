#!/usr/bin/env node
const assert = require("node:assert/strict");
const { createHash, createPublicKey, randomUUID } = require("node:crypto");
const { mkdir, readFile } = require("node:fs/promises");
const { chromium, expect } = require(`${process.env.PLAYWRIGHT_DIR || "playwright"}/test`);
const { themeScreens } = require("./browser-theme.cjs");

const {
	HOSTED_WEB_ORIGIN: origin, HOSTED_WEB_CERT: certificate, SHOTS: shots,
	HOSTED_WEB_USERNAME: username, HOSTED_WEB_PASSWORD: password,
	HOSTED_WEB_SECOND_USERNAME: secondUsername, HOSTED_WEB_SECOND_PASSWORD: secondPassword,
} = process.env;
const marker = `Private redshift ${randomUUID().slice(0, 8)}`;
const image = {
	name: "private-redshift.png", mimeType: "image/png",
	buffer: Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+X2uoAAAAASUVORK5CYII=", "base64"),
};
const settings = (page) => page.getByRole("link", { name: "Settings", exact: true });
const login = (page) => page.getByRole("heading", { name: "Sign in", exact: true });
const editor = (page) => page.locator("#create [contenteditable=true]");

async function signIn(page, name, passphrase, device) {
	await login(page).waitFor();
	await page.getByLabel("Username or verified email", { exact: true }).fill(name);
	await page.getByLabel("Password", { exact: true }).fill(passphrase);
	await page.getByLabel("Device name (optional)").fill(device);
	await page.getByRole("button", { name: "Open workspace" }).click();
	await settings(page).waitFor();
}

async function storedDevices(page) {
	return page.evaluate(() => new Promise((resolve, reject) => {
		const req = indexedDB.open("rothcold-noise-devices", 1);
		req.onerror = () => reject(req.error);
		req.onsuccess = () => {
			const db = req.result;
			const query = db.transaction("devices").objectStore("devices").getAll();
			query.onerror = () => reject(query.error);
			query.onsuccess = () => {
				resolve(query.result.map(({ id, privateKey }) => ({ id, extractable: privateKey.extractable })));
				db.close();
			};
		};
	}));
}

async function canDisplayImage(page, href) {
	return page.evaluate((url) => new Promise((resolve) => {
		const img = new Image();
		img.onload = () => resolve(true);
		img.onerror = () => resolve(false);
		img.src = url;
	}), href);
}

async function switchAccounts(page, { username, password, secondUsername, secondPassword }) {
	await signIn(page, username, password, "First account browser");
	const [firstDevice] = await storedDevices(page);
	assert.equal(firstDevice.extractable, false);
	await editor(page).fill(marker);
	await page.getByLabel("Choose attachments").setInputFiles(image);
	await page.getByRole("list", { name: "Pending attachments" }).getByText(image.name).waitFor();
	await expect(page.locator("#create img[alt='private-redshift.png']")).toHaveAttribute("src", /^blob:/);
	await editor(page).press("Enter");
	await page.locator("#turns").getByText(marker, { exact: true }).waitFor();
	const thread = new URL(page.url()).hash;
	const attached = page.locator("#turns img[alt='private-redshift.png']");
	await expect(attached).toHaveAttribute("src", /^blob:/);
	const blob = await attached.getAttribute("src");
	assert.equal(await canDisplayImage(page, blob), true);
	await page.evaluate(() => { location.hash = "channel/general"; });
	await editor(page).fill(`${marker} unsent draft`);
	await page.getByLabel("Choose attachments").setInputFiles({ ...image, name: "private-pending.png" });
	await expect(page.locator("#create img[alt='private-pending.png']")).toHaveAttribute("src", /^blob:/);
	const pending = await page.locator("#create img[alt='private-pending.png']").getAttribute("src");
	await page.evaluate(() => { location.hash = "inbox"; });
	await page.getByRole("button", { name: "Enable browser alerts" }).click();
	await page.getByRole("button", { name: "Turn off browser alerts" }).waitFor();
	await settings(page).click();
	await page.getByRole("button", { name: "Sign out this device" }).click();
	await login(page).waitFor();
	assert.equal(new URL(page.url()).hash, "");
	assert.deepEqual(await storedDevices(page), []);
	assert.equal(await canDisplayImage(page, blob), false);
	assert.equal(await canDisplayImage(page, pending), false);
	await page.reload();
	await signIn(page, secondUsername, secondPassword, "Second account browser");
	await page.goBack();
	await expect(page).toHaveURL(`${new URL(page.url()).origin}/`);
	await expect(editor(page)).toHaveText("");
	await expect(page.getByRole("list", { name: "Pending attachments" })).toHaveCount(0);
	await page.getByRole("button", { name: "Find threads or categories" }).click();
	const filter = page.getByRole("textbox", { name: "Filter thread titles and categories" });
	await expect(filter).toHaveValue("");
	await filter.fill(marker);
	await page.getByText("No matching threads", { exact: true }).waitFor();
	await page.keyboard.press("Escape");
	await page.evaluate(() => { location.hash = "inbox"; });
	await page.getByText("No replies yet.", { exact: true }).waitFor();
	await page.getByRole("button", { name: "Enable browser alerts" }).waitFor();
	await page.evaluate((route) => { location.hash = route; }, thread);
	await page.getByRole("heading", { name: "Not found", exact: true }).waitFor();
	assert.equal(await page.getByText(marker, { exact: true }).count(), 0);
	await settings(page).click();
	await page.getByText("Second account browser (this device)", { exact: true }).waitFor();
	assert.equal(await page.getByText("First account browser", { exact: false }).count(), 0);
	const [secondDevice] = await storedDevices(page);
	assert.equal(secondDevice.extractable, false);
	assert.notEqual(secondDevice.id, firstDevice.id);
	await page.reload();
	await page.getByText("Second account browser (this device)", { exact: true }).waitFor();
	assert.deepEqual(await storedDevices(page), [secondDevice]);
}

async function main() {
	assert.match(origin || "", /^https:\/\/127\.0\.0\.1:[0-9]+$/);
	assert.ok(certificate && username && password && secondUsername && secondPassword && username !== secondUsername);
	const cert = await readFile(certificate);
	const spki = createHash("sha256").update(createPublicKey(cert).export({ type: "spki", format: "der" })).digest("base64");
	const browser = await chromium.launch({ executablePath: process.env.CHROMIUM, args: [`--ignore-certificate-errors-spki-list=${spki}`] });
	try {
		const context = await browser.newContext({ viewport: { width: 1120, height: 820 }, permissions: ["notifications"] });
		const page = await context.newPage();
		await page.goto(origin);
		await switchAccounts(page, { username, password, secondUsername, secondPassword });
		if (shots) {
			await mkdir(shots, { recursive: true });
			for (const width of [1120, 375]) {
				await page.setViewportSize({ width, height: 820 });
				await themeScreens(page, `official-account-switch-${width}`, [["h1"]]);
			}
		}
		console.log("Hosted account switch: same pin, distinct browser proof, no stale route, draft, attachment URL, search, notification preference or device on sign-out");
	} finally {
		await browser.close();
	}
}

if (require.main === module) main().catch((error) => {
	console.error(`${error.name}: account-switch Chromium failed at ${error.stack?.split("\n").find((line) => line.includes("browser-host-account-switch.cjs:"))?.trim()}`);
	process.exitCode = 1;
});

module.exports = { switchAccounts };
