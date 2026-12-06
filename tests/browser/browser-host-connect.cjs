// First-party browser leg of script/test-host-connect. No traces or secret-bearing diagnostics.
const assert = require("node:assert/strict");
const { readFile, rename, writeFile } = require("node:fs/promises");
const { join } = require("node:path");
const { setTimeout: sleep } = require("node:timers/promises");
const { chromium } = require(process.env.PLAYWRIGHT_DIR);

const pairCode = /^[A-HJ-NP-Z2-9]{4}-[A-HJ-NP-Z2-9]{4}$/;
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
	await page.goto(`${origin}/connect`);
	const entry = page.getByLabel("Hermes connection code");
	await entry.fill(pair.code);
	await page.getByRole("button", { name: "Continue", exact: true }).click();
	assert.equal(new URL(page.url()).hash, "");
	assert.equal(new URL(page.url()).search, "");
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

async function settingsPrompt(page, pairing) {
	stage = "open Settings and find account configuration";
	await page.getByRole("link", { name: "Settings", exact: true }).click();
	await page.getByRole("region", { name: "06 / Password", exact: true }).waitFor();
	stage = "verify the Connect agent Settings launcher";
	const section = page.getByRole("region", {
		name: "04 / Connect agent",
		exact: true,
	});
	if (pairing) {
		const launchers = section.getByRole("button", {
			name: "Connect Hermes",
			exact: true,
		});
		await launchers.waitFor();
		assert.equal(await launchers.count(), 1);
		assert.equal(
			await launchers.evaluateAll(
				(items) => items.filter((item) => item.checkVisibility()).length,
			),
			1,
		);
		assert.equal(await section.locator("button:visible").count(), 1);
		assert.equal(
			await section
				.locator("a:visible, input:visible, textarea:visible")
				.count(),
			0,
		);
	} else {
		assert.equal(await section.count(), 0);
	}
	assert.equal(await page.locator("#hermes-integration-token").count(), 0);
	assert.equal(
		await page
			.getByText(/Not authorized\.|Last contact|has not contacted Host yet/i)
			.count(),
		0,
	);
	const legacyControls = page.getByRole("button", {
		name: /revoke Hermes|rotate.*token|hide token|disconnect/i,
	});
	assert.equal(await legacyControls.count(), 0);
	assert.equal(
		await page.getByRole("button", { name: /^Connect Hermes$/i }).count(),
		pairing ? 1 : 0,
	);
}

async function main() {
	const {
		origin,
		hostAddress,
		username,
		password,
		prompt,
		answer,
		directory,
		pairing,
	} = JSON.parse(
		await process.stdin
			.toArray()
			.then((chunks) => Buffer.concat(chunks).toString("utf8")),
	);
	const hostname = new URL(origin).hostname;
	assert.equal(hostname, "workspace.rothcold.test");
	assert.equal(hostAddress, "192.0.2.1");
	stage = "launch Chromium with private CA and isolated DNS";
	const browser = await chromium.launch({
		executablePath: process.env.CHROMIUM,
		args: [
			`--host-resolver-rules=MAP ${hostname} ${hostAddress}, MAP * ~NOTFOUND`,
		],
	});
	try {
		const page = await browser.newPage();
		await page.context().grantPermissions(["clipboard-read", "clipboard-write"], {
			origin,
		});
		page.setDefaultTimeout(45_000);
		const allowedGets = new Set([
			"/",
			"/connect",
			"/app.js",
			"/app.css",
			"/theme.js",
			"/backends.json",
		]);
		let unexpectedHttp = 0;
		let wss = false;
		page.on("request", (request) => {
			const url = new URL(request.url());
			if (
				request.method() !== "GET" ||
				url.origin !== origin ||
				url.search ||
				!(allowedGets.has(url.pathname) || url.pathname.startsWith("/brand/") ||
					/^\/assets\/[0-9a-f]{64}\/(app\.(js|css)|theme\.js|brand\/icon-(dark|light)\.svg)$/.test(url.pathname))
			)
				unexpectedHttp++;
		});
		page.on("websocket", (socket) => {
			if (socket.url().startsWith(`${origin.replace("https:", "wss:")}/noise/`))
				wss = true;
		});
		stage = "verified password sign-in over Noise";
		await page.goto(origin);
		await page
			.getByText("with a verified Noise pin.", { exact: false })
			.waitFor();
		await page.getByLabel("Username or verified email", { exact: true }).fill(username);
		await page.getByLabel("Password", { exact: true }).fill(password);
		await page.getByRole("button", { name: "Open workspace" }).click();
		stage =
			"Settings links to the code-entry gate and contains no legacy token controls";
		await settingsPrompt(page, pairing);
		assert.ok(wss, "browser opened the verified WSS transport");
		assert.equal(
			unexpectedHttp,
			0,
			"Web HTTP must be same-origin static GETs only",
		);
		if (!pairing) return;
		stage =
			"copy the exact Settings sentence through the synthetic browser clipboard and submit it to the isolated Hermes chat";
		const settingsSection = page.getByRole("region", {
			name: "04 / Connect agent",
			exact: true,
		});
		await settingsSection
			.getByRole("button", { name: "Connect Hermes", exact: true })
			.click();
		const dialog = page.getByRole("dialog");
		await dialog
			.getByRole("heading", { name: "Send this to your Hermes" })
			.waitFor();
		assert.equal(
			await dialog.locator("input:visible, textarea:visible").count(),
			1,
		);
		assert.equal(
			await dialog
				.getByRole("button", { name: "Connect", exact: true })
				.count(),
			1,
		);
		await screenshots(page, "settings-modal-initial");
		await dialog.getByRole("button", { name: "Close", exact: true }).click();
		await dialog.waitFor({ state: "hidden" });
		await page.waitForFunction(
			() => document.activeElement?.textContent?.trim() === "Connect Hermes",
		);
		await settingsSection
			.getByRole("button", { name: "Connect Hermes", exact: true })
			.click();
		await dialog
			.getByRole("heading", { name: "Send this to your Hermes" })
			.waitFor();
		const sections = await dialog.locator("h2").allInnerTexts();
		assert.deepEqual(sections.slice(0, 3), [
			"1. Install Hermes Plugin",
			"2. Send this to your Hermes",
			"3. Hermes connection code",
		]);
		const guide = dialog.getByRole("link", { name: "Setup reference for your agent" });
		assert.equal(await guide.getAttribute("href"), `${origin}/connect.md`);
		const command = await dialog.locator("#hermes-connect-message").innerText();
		assert.equal(command, "/rothcold-connect");
		await dialog.getByRole("button", { name: "Copy command", exact: true }).click();
		await dialog.getByRole("button", { name: "Command copied", exact: true }).waitFor();
		const copied = await page.evaluate(() => navigator.clipboard.readText());
		assert.equal(copied, "/rothcold-connect");
		await publish(directory, "command.json", copied);
		const pair = await receive(directory, "pair.json");
		const codeField = dialog.getByLabel("Hermes connection code");
		await codeField.fill(pair.code);
		await dialog.getByRole("button", { name: "Connect", exact: true }).click();
		const approve = dialog.getByRole("button", {
			name: "Allow connection",
			exact: true,
		});
		await approve.waitFor();
		await dialog.getByText(pair.code, { exact: true }).waitFor();
		await dialog.getByText(pair.instance, { exact: false }).first().waitFor();
		await dialog.getByText(pair.workspace, { exact: false }).first().waitFor();
		await publish(directory, "preview.json", true);
		await receive(directory, "approve-once.json");
		stage = "one first-party approval over Noise";
		await approve.click();
		if (pairing === "typed-code-only") {
			await page
				.getByRole("heading", {
					name: "Allowed. Waiting for Hermes to connect…",
				})
				.waitFor();
			await publish(directory, "approved.json", true);
			return;
		}
		await page
			.getByRole("link", { name: "Send your first task", exact: true })
			.click();
		stage = "submit the first workspace task from the editor";
		const editor = page.locator("#create [contenteditable=true]");
		await editor.fill(prompt);
		await editor.press("Enter");
		const turn = page
			.locator("#turns article[data-turn]")
			.filter({ hasText: prompt });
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

		stage = "connected Settings shows the actual Hermes instance and disconnect control";
		await page.getByRole('link',{name:'Settings',exact:true}).click();
		await settingsSection.getByText('Connected',{exact:true}).waitFor();
		await settingsSection.getByText('pair-fixture',{exact:true}).waitFor();
		await settingsSection.getByText('192.0.2.2',{exact:true}).waitFor();
		await settingsSection.getByRole('button',{name:'Disconnect',exact:true}).waitFor();
		assert.equal(await settingsSection.getByRole('button',{name:'Connect Hermes',exact:true}).count(),0);
		for (const scheme of ['light', 'dark']) {
			await page.emulateMedia({colorScheme:scheme});
			await settingsSection.scrollIntoViewIfNeeded();
			await screenshots(page,`settings-connected-${scheme}`,settingsSection);
		}
		assert.equal(await page.getByText(pair.code, { exact: true }).count(), 0);
		assert.equal(await settingsSection.locator('time').count(),1);
		stage = "unapproved replacement preview, no second permission click";
		const replacement = await receive(directory, "replacement.json");
		await preview(page, origin, replacement, "Replace and connect");
		await publish(directory, "replacement-preview.json", true);
		await receive(directory,'disconnect-test.json');
		stage = 'disconnect exactly the displayed Hermes from Settings';
		await page.goto(`${origin}/#settings`);
		await settingsSection.getByRole('button', {name:'Disconnect', exact:true}).click();
		await settingsSection.getByRole('button', {name:'Confirm disconnect',exact:true}).click();
		await settingsSection.getByRole('button', {name:'Connect Hermes',exact:true}).waitFor();
		assert.equal(await settingsSection.getByText('192.0.2.2',{exact:true}).count(),0);
		await publish(directory,'disconnected.json',true);
		assert.equal(
			unexpectedHttp,
			0,
			"Web HTTP must be same-origin static GETs only",
		);
	} finally {
		await browser.close();
	}
}

main().catch(() => {
	console.error(`Hosted Agent Connect browser failed: ${stage}`);
	process.exitCode = 1;
});
