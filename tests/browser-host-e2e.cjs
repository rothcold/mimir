// Browser leg of script/test-host-e2e --web. Do not emit Playwright traces or screenshots with secrets.
const assert = require("node:assert/strict");
const { rename, writeFile } = require("node:fs/promises");
const { join } = require("node:path");
const { chromium } = require(process.env.PLAYWRIGHT_DIR);

const uuid = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/;
let stage = "read private fixture input";

async function publish(directory, name, value) {
	const tmp = join(directory, `${name}.tmp`);
	await writeFile(tmp, JSON.stringify(value), { flag: "wx", mode: 0o600 });
	await rename(tmp, join(directory, name));
}

async function main() {
	const { origin, username, password, prompt, answer, directory } = JSON.parse(await process.stdin.toArray().then((chunks) => Buffer.concat(chunks).toString("utf8")));
	stage = "launch clean Chromium";
	const browser = await chromium.launch({ executablePath: process.env.CHROMIUM });
	try {
		const page = await browser.newPage();
		page.setDefaultTimeout(40_000);
		stage = "verified hosted password sign-in";
		await page.goto(origin);
		await page.getByRole("heading", { name: "Sign in", exact: true }).waitFor();
		await page.getByText("with a verified Noise pin.", { exact: false }).waitFor();
		await page.getByLabel("Username", { exact: true }).fill(username);
		await page.getByLabel("Password", { exact: true }).fill(password);
		await page.getByRole("button", { name: "Open workspace" }).click();

		stage = "issue one-time grant in Settings";
		await page.getByRole("link", { name: "Settings", exact: true }).click();
		await page.getByText("Not authorized.", { exact: true }).waitFor();
		await page.getByRole("button", { name: "Connect Hermes", exact: true }).click();
		const grant = page.locator("#hermes-integration-token");
		await grant.waitFor();
		const token = await grant.textContent();
		assert.ok(/^[A-Za-z0-9_-]{43}$/.test(token));
		await page.getByText("Authorized. Hermes has not contacted Host yet.").waitFor();
		await page.getByRole("button", { name: "Hide token", exact: true }).click();
		await grant.waitFor({ state: "detached" });
		await publish(directory, "grant.json", token);

		stage = "observe real Gateway binding the Web-issued grant";
		await page.getByText(/^Authorized\. Last contact /).waitFor();
		assert.equal(await grant.count(), 0);

		stage = "submit first prompt from browser and observe final in original thread";
		await page.evaluate(() => { location.hash = "channel/general"; });
		const editor = page.locator("#create [contenteditable=true]");
		await editor.fill(prompt);
		await editor.press("Enter");
		const turn = page.locator("#turns article[data-turn]").filter({ hasText: prompt });
		await turn.getByText(prompt, { exact: true }).waitFor();
		const chat = new URL(page.url()).hash.slice(1);
		const id = await turn.getAttribute("data-turn");
		assert.match(chat, uuid);
		assert.match(id, uuid);
		await turn.getByText(answer, { exact: true }).waitFor();
		assert.equal(new URL(page.url()).hash, `#${chat}`);
		assert.equal(await page.locator("#turns article[data-turn]").count(), 1);
		await publish(directory, "first-turn.json", { chat, id });
	} finally {
		await browser.close();
	}
}

main().catch(() => {
	// Playwright errors may contain the value passed to fill; report only the fixed stage name.
	console.error(`Hosted Web E2E failed: ${stage}`);
	process.exitCode = 1;
});
