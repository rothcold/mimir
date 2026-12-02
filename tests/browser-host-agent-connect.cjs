// First-party browser leg of script/test-host-agent-connect. No traces or secret-bearing diagnostics.
const assert = require("node:assert/strict");
const { readFile, rename, writeFile } = require("node:fs/promises");
const { join } = require("node:path");
const { setTimeout: sleep } = require("node:timers/promises");
const { chromium } = require(process.env.PLAYWRIGHT_DIR);

const pairCode = /^[A-Z0-9]{4}-[A-Z0-9]{4}$/;
const uuid = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/;
let stage = "read disposable fixture input";

async function publish(directory, name, value) {
	const temp = join(directory, `${name}.tmp`);
	await writeFile(temp, JSON.stringify(value), { mode: 0o600, flag: "wx" });
	await rename(temp, join(directory, name));
}

async function receive(directory, name) {
	const deadline = Date.now() + 75_000;
	while (Date.now() < deadline) {
		try {
			return JSON.parse(await readFile(join(directory, name), "utf8"));
		} catch (error) {
			if (error.code !== "ENOENT") throw error;
			await sleep(100);
		}
	}
	throw new Error("Fixture marker deadline exceeded");
}

async function preview(page, origin, pair, allow) {
	const link = new URL(pair.link);
	assert.equal(link.origin, origin);
	assert.equal(link.pathname, "/connect");
	assert.equal(link.search, "");
	assert.match(pair.code, pairCode);
	assert.equal(link.hash, `#pair=${pair.code}`);
	await page.goto(link.href);
	await page.getByText(pair.code, { exact: true }).waitFor();
	await page.getByText(pair.instance, { exact: false }).first().waitFor();
	await page.getByText(pair.workspace, { exact: false }).first().waitFor();
	const approve = page.getByRole("button", { name: allow, exact: true });
	await approve.waitFor();
	return approve;
}

async function screenshots(page, name, locator) {
	const directory = process.env.HOST_PAIR_FIXTURE_SHOTS;
	if (!directory) return;
	const original = page.viewportSize();
	assert.ok(original);
	try {
		for (const width of [1100, 375, 390]) {
			await page.setViewportSize({ width, height: 820 });
			const path = join(directory, `${name}-${width}.png`);
			if (locator) await locator.screenshot({ path, animations: "disabled" });
			else await page.screenshot({ path, animations: "disabled" });
		}
	} finally {
		await page.setViewportSize(original);
	}
}

async function settingsPrompt(page, sentence, pairing) {
	await page.getByRole("link", { name: "Settings", exact: true }).click();
	await page.getByRole("region", { name: "Change password" }).waitFor();
	const section = page.getByRole("region", { name: "Connect agent", exact: true });
	const command = section.getByRole("button", { name: `Copy connection instructions: ${sentence}`, exact: true });
	if (pairing) {
		await command.waitFor();
		assert.equal(await section.getByText(sentence, { exact: true }).count(), 1);
		assert.equal((await section.innerText()).replace(/\s+/g, " ").trim(), `Connect agent ${sentence}`);
		assert.equal(await section.getByRole("button").count(), 1);
		assert.equal(await section.getByRole("link").count(), 0);
		assert.equal(await section.locator("input,textarea").count(), 0);
	} else {
		assert.equal(await section.count(), 0);
	}
	assert.equal(await page.locator("#hermes-integration-token").count(), 0);
	assert.equal(await page.getByText(/Not authorized\.|Last contact|has not contacted Host yet/i).count(), 0);
	assert.equal(await page.getByRole("button", { name: /connect Hermes|revoke Hermes|rotate.*token|hide token|disconnect/i }).count(), 0);
	return command;
}

async function main() {
	const { origin, hostAddress, username, password, prompt, answer, directory, pairing } =
		JSON.parse(await process.stdin.toArray().then((chunks) => Buffer.concat(chunks).toString("utf8")));
	const hostname = new URL(origin).hostname;
	assert.equal(hostname, "workspace.rothcold.test");
	assert.equal(hostAddress, "192.0.2.1");
	stage = "launch Chromium with private CA and isolated DNS";
	const browser = await chromium.launch({ executablePath: process.env.CHROMIUM,
		args: [`--host-resolver-rules=MAP ${hostname} ${hostAddress}, MAP * ~NOTFOUND`] });
	try {
		const page = await browser.newPage({ permissions: ["clipboard-read", "clipboard-write"] });
		page.setDefaultTimeout(45_000);
		const allowedGets = new Set(["/", "/connect", "/app.js", "/app.css", "/theme.js", "/backends.json"]);
		let unexpectedHttp = 0;
		let wss = false;
		page.on("request", (request) => {
			const url = new URL(request.url());
			if (request.method() !== "GET" || url.origin !== origin || url.search ||
				!(allowedGets.has(url.pathname) || url.pathname.startsWith("/brand/"))) unexpectedHttp++;
		});
		page.on("websocket", (socket) => { if (socket.url().startsWith(`${origin.replace("https:", "wss:")}/noise/`)) wss = true; });
		stage = "verified password sign-in over Noise";
		await page.goto(origin);
		await page.getByText("with a verified Noise pin.", { exact: false }).waitFor();
		await page.getByLabel("Username", { exact: true }).fill(username);
		await page.getByLabel("Password", { exact: true }).fill(password);
		await page.getByRole("button", { name: "Open workspace" }).click();
		stage = "Settings contains only the capability-gated sentence, no legacy controls";
		const sentence = `Connect me to Rothcold so I can send you tasks from my workspace. Read the official setup guide at ${origin}/connect.md, then send me the authorization link.`;
		const command = await settingsPrompt(page, sentence, pairing);
		assert.ok(wss, "browser opened the verified WSS transport");
		assert.equal(unexpectedHttp, 0, "Web HTTP must be same-origin static GETs only");
		if (!pairing) return;
		await screenshots(page, "settings", page.getByRole("region", { name: "Connect agent", exact: true }));
		await command.click();
		await page.getByText("Connection instructions copied.", { exact: true }).waitFor({ state: "attached" });
		const copied = await page.evaluate(() => navigator.clipboard.readText());
		assert.equal(copied, sentence);
		await publish(directory, "prompt.json", copied);

		stage = "preview exact Hermes link, code, instance and workspace before approval";
		const pair = await receive(directory, "pair.json");
		const approve = await preview(page, origin, pair, "Allow connection");
		await screenshots(page, "consent");
		await publish(directory, "preview.json", true);
		await receive(directory, "approve-once.json");
		stage = "one first-party approval; wait for Gateway claim readiness";
		await approve.click();
		await page.getByRole("link", { name: "Send your first task", exact: true }).click();
		stage = "submit the first workspace task from the editor";
		const editor = page.locator("#create [contenteditable=true]");
		await editor.fill(prompt);
		await editor.press("Enter");
		const turn = page.locator("#turns article[data-turn]").filter({ hasText: prompt });
		await turn.getByText(prompt, { exact: true }).waitFor();
		const chat = new URL(page.url()).hash.slice(1);
		const id = await turn.getAttribute("data-turn");
		assert.match(chat, uuid);
		assert.match(id, uuid);
		stage = "render the unique Gateway final on its original turn";
		await turn.getByText(answer, { exact: true }).waitFor();
		assert.equal(new URL(page.url()).hash, `#${chat}`);
		assert.equal(await page.locator("#turns article[data-turn]").count(), 1);
		stage = "show the Gateway final exactly once in Inbox";
		await page.getByRole("link", { name: /^Notifications/ }).click();
		const event = page.locator(".inbox-pane li").filter({ hasText: answer });
		await event.waitFor();
		assert.equal(await event.count(), 1);
		await publish(directory, "first-turn.json", { chat, id });

		stage = "connected Settings still contains only the setup sentence";
		await settingsPrompt(page, sentence, true);
		assert.equal(await page.getByText(pair.code, { exact: true }).count(), 0);
		assert.equal(await page.getByText(pair.instance, { exact: true }).count(), 0);
		stage = "unapproved replacement preview, no second permission click";
		const replacement = await receive(directory, "replacement.json");
		await preview(page, origin, replacement, "Replace and connect");
		await publish(directory, "replacement-preview.json", true);
		assert.equal(unexpectedHttp, 0, "Web HTTP must be same-origin static GETs only");
	} finally {
		await browser.close();
	}
}

main().catch(() => {
	console.error(`Hosted Agent Connect browser failed: ${stage}`);
	process.exitCode = 1;
});
