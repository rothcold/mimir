// Browser leg of script/test-host-e2e --web. Do not emit Playwright traces or screenshots with secrets.
const assert = require("node:assert/strict");
const { access, rename, writeFile } = require("node:fs/promises");
const { setTimeout: sleep } = require("node:timers/promises");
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
		await page.getByLabel("Username or verified email", { exact: true }).fill(username);
		await page.getByLabel("Password", { exact: true }).fill(password);
		await page.getByRole("button", { name: "Open workspace" }).click();

		await page.getByRole("link", { name: "Settings", exact: true }).waitFor();
		await publish(directory, "signed-in.json", true);
		stage = "wait for native observer to verify real Gateway contact";
		const deadline = Date.now() + 40_000;
		while (await access(join(directory, "gateway-ready")).then(() => false, () => true)) {
			assert.ok(Date.now() < deadline, "Gateway readiness deadline exceeded");
			await sleep(100);
		}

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
