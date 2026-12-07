// Chromium leg of script/test-host-onboarding-web. No request interception or auth shortcuts.
const assert = require("node:assert/strict");
const { readFile, writeFile } = require("node:fs/promises");
const { randomBytes } = require("node:crypto");
const { join } = require("node:path");
const { chromium, expect } = require(`${process.env.PLAYWRIGHT_DIR}/test`);
const { signup, bindEmail, githubSignIn, checkAccountSettings, expectSignupLegalLinks, inviteSignup } = require("./browser-host-onboarding-helpers.cjs");
const { switchAccounts } = require("./browser-host-account-switch.cjs");

const origin = process.env.FIXTURE_ORIGIN;
const scratch = process.env.FIXTURE_DIR;
const shots = process.env.FIXTURE_SCREENSHOTS;
const alpha = "fixture-alpha";
const beta = "fixture-beta";
const githubUser = "fixture-orbit";
const githubIssuer = "https://github.com/login/oauth";
const githubCallbackPath = "/auth/callback";
const secondEmail = "beta@example.test";
const originalEmail = "alpha@example.test";
const newEmail = "alpha-new@example.test";
const [password, secondPassword] = Array.from({ length: 2 }, () => randomBytes(32).toString("base64url"));
const githubMessage = "Synthetic GitHub workspace marker";
const login = (page) => page.getByRole("heading", { name: "Sign in", exact: true });
const settings = (page) => page.getByRole("link", { name: "Settings", exact: true });
const create = (page) => page.getByRole("button", { name: "Create account", exact: true });
const github = (page) => page.getByRole("button", { name: "Continue with GitHub", exact: true });
const emailSection = (page) => page.getByRole("region", { name: "05 / Email address", exact: true });
const usernameScreen = (page) => page.getByRole("heading", { name: "Choose a workspace username" });
const editor = (page) => page.locator("#create [contenteditable=true]");
let stage = "launch trusted Chromium";

async function screens(page, label) {
	if (!shots) return;
	for (const width of [1120, 375]) {
		await page.setViewportSize({ width, height: 850 });
		await page.screenshot({ path: join(shots, `${label}-${width}.png`), animations: "disabled", fullPage: true });
	}
	await page.setViewportSize({ width: 1120, height: 850 });
}

async function emailCode(address) {
	// Read the delivered RFC822 message, not Host metadata, logs, or SQL. Never log the code.
	const message = await readFile(join(scratch, "mail", `${address}.eml`), "utf8");
	const body = message.slice(message.indexOf("\r\n\r\n") + 4);
	const code = /^Your Rothcold Host verification code is: (\d{8})\r?$/m.exec(body)?.[1];
	assert.ok(code, "Missing verification code in the delivered message");
	return code;
}

async function submitPassword(page, name, device, passphrase = password) {
	await login(page).waitFor();
	await page.getByLabel("Username or verified email", { exact: true }).fill(name);
	await page.getByLabel("Password", { exact: true }).fill(passphrase);
	await page.getByLabel("Device name (optional)").fill(device);
	await page.getByRole("button", { name: "Open workspace", exact: true }).click();
}

async function signOut(page) {
	await settings(page).click();
	await page.getByRole("button", { name: "Sign out this device", exact: true }).click();
	await login(page).waitFor();
}

async function syntheticConsent(page, choice, callbackPath = githubCallbackPath) {
	await expect(page.getByRole("heading", { name: "Synthetic GitHub consent" })).toBeVisible();
	assert.equal(new URL(page.url()).origin, "https://github.com");
	const [callback] = await Promise.all([
		page.waitForResponse((response) => {
			const url = new URL(response.url());
			return response.request().isNavigationRequest() && url.origin === origin && url.pathname === callbackPath && url.search;
		}),
		page.getByRole("button", { name: `${choice} fixture`, exact: true }).click(),
	]);
	assert.equal(callback.status(), 200);
	assert.equal(callback.headers()["cache-control"], "no-store");
	assert.equal(callback.headers()["referrer-policy"], "no-referrer");
	assert.deepEqual(new URL(callback.url()).searchParams.getAll("iss"), [githubIssuer]);
	await expect(page).toHaveURL(`${origin}/`);
	assert.equal(await page.evaluate(() => sessionStorage.getItem("rothcold.github-onboarding")), null);
}

function observeNetwork(context, traffic) {
	const callbackPaths = new Set(["/", githubCallbackPath]);
	const publicAssets = new Set([...callbackPaths, "/app.js", "/app.css", "/theme.js", "/backends.json",
		"/brand/icon-dark.svg", "/brand/icon-light.svg", "/favicon.ico"]);
	context.on("request", (request) => {
		const url = new URL(request.url());
		if (url.protocol === "blob:") return;
		const immutable = /^\/assets\/[0-9a-f]{64}\/(app\.(js|css)|theme\.js|brand\/icon-(dark|light)\.svg)$/.test(url.pathname);
		if (url.origin === origin && request.method() === "GET" && (immutable || publicAssets.has(url.pathname))
			&& (!url.search || (callbackPaths.has(url.pathname) && request.isNavigationRequest()
				&& [...url.searchParams.keys()].every((key) => ["code", "state", "error", "iss"].includes(key))))) return;
		if (url.origin === "https://github.com" && url.pathname === "/login/oauth/authorize"
			&& ["GET", "POST"].includes(request.method()) && request.isNavigationRequest()) return;
		traffic.unexpected.push("unexpected HTTP request"); // Do not print any URL with a code or state.
	});
	context.on("page", (page) => page.on("websocket", (socket) => {
		if (socket.url() === `${origin.replace("https:", "wss:")}/noise/official`) traffic.noiseSockets++;
		else traffic.unexpected.push("unexpected WebSocket");
	}));
}

async function main() {
	assert.match(origin, /^https:\/\/web\.onboarding\.test:[0-9]+$/);
	const browser = await chromium.launch({ executablePath: process.env.CHROMIUM });
	try {
		const traffic = { unexpected: [], noiseSockets: 0 };
		const context = await browser.newContext({ viewport: { width: 1120, height: 850 }, permissions: ["notifications"] });
		const observerContext = await browser.newContext();
		const providerContext = await browser.newContext({ viewport: { width: 1120, height: 850 } });
		for (const item of [context, observerContext, providerContext]) observeNetwork(item, traffic);
		const page = await context.newPage();
		const observer = await observerContext.newPage();
		const providerPage = await providerContext.newPage();
		for (const item of [page, observer, providerPage]) item.setDefaultTimeout(12_000);
		stage = "complete an in-flight root intent after Host switches to the dedicated callback";
		const legacy = await providerContext.newPage();
		await legacy.addInitScript(() => {
			// Simulate the old Web tab's stored record, which had no path field.
			if (location.pathname !== "/" || !new URLSearchParams(location.search).has("code")) return;
			const key = "rothcold.github-onboarding";
			const raw = sessionStorage.getItem(key);
			if (!raw) return;
			const pending = JSON.parse(raw);
			delete pending.path;
			sessionStorage.setItem(key, JSON.stringify(pending));
		});
		await legacy.goto(origin);
		await github(legacy).click();
		await expect(legacy.getByRole("heading", { name: "Synthetic GitHub consent" })).toBeVisible();
		assert.equal(new URL(legacy.url()).searchParams.get("redirect_uri"), `${origin}/`);
		await writeFile(join(scratch, "callback-path-cutover"), "", { flag: "wx" });
		await expect.poll(() => readFile(join(scratch, "callback-path-ready")).then(() => true, () => false),
			{ timeout: 30_000 }).toBe(true);
		await syntheticConsent(legacy, "Authorize", "/");
		await expect(usernameScreen(legacy)).toBeVisible();
		await expectSignupLegalLinks(legacy);
		await legacy.close();
		const legacyEvents = ["token", "fixture-before-rename"];
		assert.deepEqual((await readFile(join(scratch, "github-events"), "utf8")).trim().split("\n"), legacyEvents);
		console.log("Chromium completed the in-flight legacy root OAuth exchange after Host switched to /auth/callback.");

		stage = "open the public site with verified HTTPS and a pinned Noise link";
		await page.goto(origin);
		await page.getByText("with a verified Noise pin.", { exact: false }).waitFor();

		stage = "enroll Alpha by SMTP; reject its password before verification";
		await signup(page, { username: alpha, password, email: originalEmail }, async (address) => {
			await observer.goto(origin);
			await submitPassword(observer, alpha, "Synthetic Alpha observer");
			await expect(observer.locator("#notice")).toBeVisible();
			await expect(login(observer)).toBeVisible();
			await expect(settings(observer)).toHaveCount(0);
			return emailCode(address);
		});
		await submitPassword(page, originalEmail.toUpperCase(), "Synthetic Alpha enrollment");
		await settings(page).waitFor();
		await checkAccountSettings(page, { mode: "registration", hasPassword: true });

		stage = "keep the prior verified email until the new SMTP delivery is confirmed";
		await bindEmail(page, { current: originalEmail, replacement: newEmail }, async (address) => {
			await submitPassword(observer, alpha, "Synthetic Alpha observer");
			await settings(observer).click();
			await expect(emailSection(observer).getByText(originalEmail, { exact: true })).toBeVisible();
			await expect(emailSection(observer).getByText(newEmail, { exact: true })).toHaveCount(0);
			return emailCode(address);
		});
		await observer.reload();
		await expect(emailSection(observer).getByText(newEmail, { exact: true })).toBeVisible();
		await expect(emailSection(observer).getByText(originalEmail, { exact: true })).toHaveCount(0);
		await signOut(page);

		stage = "enroll Beta by normal SMTP signup and run the shared same-origin switch";
		await signup(page, { username: beta, password: secondPassword, email: secondEmail }, emailCode);
		const betaMailAvailable = Date.now() + 61_000;
		await switchAccounts(page, { username: alpha, password, secondUsername: beta, secondPassword });
		await expect(emailSection(page).getByText(secondEmail, { exact: true })).toBeVisible();
		await screens(page, "same-origin-second-account");

		stage = "deny GitHub consent without restoring another tab's device";
		await providerPage.goto(origin);
		await github(providerPage).click();
		await expect(providerPage.getByRole("heading", { name: "Synthetic GitHub consent" })).toBeVisible();
		const storedDeviceTab = await providerContext.newPage();
		await storedDeviceTab.goto(origin);
		await submitPassword(storedDeviceTab, alpha, "Synthetic callback observer");
		await settings(storedDeviceTab).waitFor();
		await syntheticConsent(providerPage, "Deny");
		await expect(login(providerPage)).toBeVisible();
		await expect(providerPage.getByText("GitHub sign-in did not complete.", { exact: false })).toBeVisible();
		await expect(settings(providerPage)).toHaveCount(0);
		const rejectedEvents = [...legacyEvents, "denied"];
		assert.deepEqual((await readFile(join(scratch, "github-events"), "utf8")).trim().split("\n"), rejectedEvents);
		await storedDeviceTab.reload();
		await settings(storedDeviceTab).waitFor();

		stage = "open the dedicated static callback without a query or restoring a saved device";
		const manual = await providerPage.goto(`${origin}${githubCallbackPath}`);
		assert.equal(manual.status(), 200);
		await expect(providerPage).toHaveURL(`${origin}/`);
		await expect(login(providerPage)).toBeVisible();
		await expect(settings(providerPage)).toHaveCount(0);

		stage = "reject wrong path, mismatched state and empty state or code even with the exact GitHub issuer";
		for (const choice of ["Wrong path", "Wrong state", "Empty state", "Empty code"]) {
			await github(providerPage).click();
			await syntheticConsent(providerPage, choice, choice === "Wrong path" ? "/" : githubCallbackPath);
			await expect(login(providerPage)).toBeVisible();
			await expect(providerPage.getByText("GitHub sign-in did not complete.", { exact: false })).toBeVisible();
			await expect(usernameScreen(providerPage)).toHaveCount(0);
			await expect(settings(providerPage)).toHaveCount(0);
		}
		assert.deepEqual((await readFile(join(scratch, "github-events"), "utf8")).trim().split("\n"), rejectedEvents);

		stage = "complete valid consent with a saved device present, then cancel before enrollment";
		const consent = (active) => syntheticConsent(active, "Authorize");
		await github(providerPage).click();
		await consent(providerPage);
		await expect(usernameScreen(providerPage)).toBeVisible();
		await providerPage.getByRole("button", { name: "Cancel", exact: true }).click();
		await expect(login(providerPage)).toBeVisible();
		await expect(settings(providerPage)).toHaveCount(0);
		await signOut(storedDeviceTab);
		await storedDeviceTab.close();
		await providerPage.reload();
		await expect(login(providerPage)).toBeVisible();

		stage = "allow username correction, but discard a first-login proof when the identity is already linked";
		const parallelContext = await browser.newContext();
		observeNetwork(parallelContext, traffic);
		const parallel = await parallelContext.newPage();
		await parallel.goto(origin);
		await github(parallel).click();
		await consent(parallel);
		const parallelUsername = parallel.getByLabel("Workspace username", { exact: true });
		await expect(parallelUsername).toBeFocused();
		await expectSignupLegalLinks(parallel);
		await parallelUsername.fill("é".repeat(65));
		await parallelUsername.press("Enter");
		await expect(parallel.locator("#notice")).toContainText("Choose a valid workspace username");
		await parallelUsername.fill("shadow@example.test");
		await parallelUsername.press("Enter");
		await expect(parallel.locator("#notice")).toContainText("Usernames cannot contain @");
		await expect(parallelUsername).toBeVisible();
		await githubSignIn(providerPage, { consent, occupied: alpha, username: githubUser });
		await parallelUsername.fill("fixture-orbit-parallel");
		await parallelUsername.press("Enter");
		await expect(login(parallel)).toBeVisible();
		await expect(parallel.locator("#notice")).toContainText("Start again with Continue with GitHub");
		await expect(parallelUsername).toHaveCount(0);
		await submitPassword(parallel, alpha, "Synthetic post-callback password");
		await settings(parallel).click();
		await expect(emailSection(parallel).getByText(newEmail, { exact: true })).toBeVisible();
		await signOut(parallel);
		await expect(parallelUsername).toHaveCount(0);
		await parallelContext.close();
		await expect(emailSection(providerPage).getByText("No verified email is bound to this account.")).toBeVisible();
		await providerPage.evaluate(() => { location.hash = "channel/general"; });
		await editor(providerPage).fill(githubMessage);
		await editor(providerPage).press("Enter");
		await providerPage.locator("#turns").getByText(githubMessage, { exact: true }).waitFor();
		const githubThread = new URL(providerPage.url()).hash;
		assert.match(githubThread, /^#[a-f0-9-]{36}$/);
		await signOut(providerPage);

		stage = "return to the original workspace after GitHub renames its email-less login";
		await writeFile(join(scratch, "github-renamed"), "", { flag: "wx" });
		await githubSignIn(providerPage, { consent });
		await expect(usernameScreen(providerPage)).toHaveCount(0);
		await providerPage.evaluate((thread) => { location.hash = thread; }, githubThread);
		await expect(providerPage.locator("#turns").getByText(githubMessage, { exact: true })).toBeVisible();
		await checkAccountSettings(providerPage, { mode: "registration", hasPassword: false });
		await screens(providerPage, "github-account-settings");
		assert.deepEqual((await readFile(join(scratch, "github-events"), "utf8")).trim().split("\n"),
			[...rejectedEvents, "token", "fixture-before-rename", "token", "fixture-before-rename", "token", "fixture-before-rename", "token", "fixture-renamed"]);
		console.log("Chromium passed SMTP enrollment/verification/binding, GitHub deny/cancel/rename, and same-origin account switch.");

		stage = "offer email signup and discard a pending GitHub callback after switching to email-only";
		const emailContext = await browser.newContext();
		observeNetwork(emailContext, traffic);
		const emailPage = await emailContext.newPage();
		await emailPage.goto(origin);
		await github(emailPage).click();
		await emailPage.getByRole("heading", { name: "Synthetic GitHub consent" }).waitFor();
		const pendingState = new URL(emailPage.url()).searchParams.get("state");
		assert.ok(pendingState);
		const githubEvents = await readFile(join(scratch, "github-events"), "utf8");
		await writeFile(join(scratch, "email-only-restart"), "", { flag: "wx" });
		await expect.poll(() => readFile(join(scratch, "email-only-ready")).then(() => true, () => false),
			{ timeout: 30_000 }).toBe(true);
		await emailPage.goto(`${origin}${githubCallbackPath}?${new URLSearchParams({ code: "synthetic-prior-code", state: pendingState })}`);
		await expect(emailPage).toHaveURL(`${origin}/`);
		await expect(login(emailPage)).toBeVisible();
		await expect(emailPage.locator("#notice")).toContainText("GitHub sign-in is unavailable");
		await expect(create(emailPage)).toBeVisible();
		await expect(github(emailPage)).toHaveCount(0);
		assert.equal(await emailPage.evaluate(() => sessionStorage.getItem("rothcold.github-onboarding")), null);
		await screens(emailPage, "email-only-sign-in");
		await signup(emailPage, { username: "fixture-email-only", password, email: "only@example.test" }, emailCode);
		await submitPassword(emailPage, "fixture-email-only", "Synthetic email-only enrollment");
		await settings(emailPage).waitFor();
		assert.equal(await readFile(join(scratch, "github-events"), "utf8"), githubEvents);
		stage = "recover Beta via verified email without revoking Alpha";
		await signOut(emailPage);
		await emailPage.getByRole("button", {name: "Forgot password?"}).click();
		await emailPage.getByLabel("Verified email address").fill(secondEmail);
		await new Promise(resolve => setTimeout(resolve, Math.max(0, betaMailAvailable - Date.now())));
		await emailPage.getByRole("button", {name: "Request recovery code"}).click();
		await expect(emailPage.getByText("If this address belongs", {exact: false})).toBeVisible();
		await screens(emailPage, "password-recovery");
		await expect.poll(async () => (await readFile(join(scratch, "mail", `${secondEmail}.eml`), "utf8")).includes("Subject: Reset your Rothcold Host password")).toBe(true);
		const replacement = randomBytes(32).toString("base64url");
		await emailPage.getByLabel("Verification code", {exact: true}).fill(await emailCode(secondEmail));
		await emailPage.getByLabel("New password", {exact: true}).fill(replacement);
		await emailPage.getByRole("button", {name:"Reset password", exact:true}).click();
		await expect(login(emailPage)).toBeVisible();
		await submitPassword(emailPage, secondEmail, "Recovered browser", replacement);
		await settings(emailPage).waitFor();
		await page.reload();
		await expect(login(page)).toBeVisible();
		await emailContext.close();
		console.log("Chromium passed email-only SMTP signup and password login; the pending GitHub callback was discarded.");

		stage = "restart with invites required; Alpha invites a new account by link";
		await writeFile(join(scratch, "invite-restart"), "", { flag: "wx" });
		await expect.poll(() => readFile(join(scratch, "invite-ready")).then(() => true, () => false),
			{ timeout: 30_000 }).toBe(true);
		const inviteContext = await browser.newContext({ viewport: { width: 1120, height: 850 } });
		observeNetwork(inviteContext, traffic);
		const invitee = await inviteContext.newPage();
		invitee.setDefaultTimeout(12_000);
		await invitee.goto(origin);
		await create(invitee).click();
		await expect(invitee.getByLabel("Invite code", { exact: true })).toHaveValue("");
		await expect(invitee.getByText("Registration is by invitation.", { exact: false })).toBeVisible();
		const invited = { username: "fixture-invited", password, email: "invited@example.test" };
		const invites = await inviteSignup(observer, invitee, origin, invited, emailCode);
		await submitPassword(invitee, invited.username, "Invited browser");
		await settings(invitee).waitFor();
		await observer.reload();
		await settings(observer).click();
		await expect(invites.getByText(/^Used /)).toBeVisible();
		await inviteContext.close();
		console.log("Chromium passed invite-only registration: the owner created and revoked invites and a guest registered from the link.");

		stage = "restart without providers and resume both existing browser devices";
		await writeFile(join(scratch, "disable-registration"), "", { flag: "wx" });
		await expect.poll(() => readFile(join(scratch, "registration-disabled")).then(() => true, () => false),
			{ timeout: 30_000 }).toBe(true);
		await checkAccountSettings(providerPage, { mode: "providers-disabled", hasPassword: false });
		await expect(emailSection(providerPage).getByText("No verified email is bound to this account.")).toBeVisible();
		await checkAccountSettings(observer, { mode: "providers-disabled", hasPassword: true });
		await expect(emailSection(observer).getByText(newEmail, { exact: true })).toBeVisible();
		await screens(providerPage, "github-account-settings-registration-off");
		const guestContext = await browser.newContext();
		observeNetwork(guestContext, traffic);
		const guest = await guestContext.newPage();
		await guest.goto(origin);
		await expect(login(guest)).toBeVisible();
		await expect(create(guest)).toHaveCount(0);
		await expect(guest.getByRole("button", {name:"Forgot password?"})).toHaveCount(0);
		await expect(github(guest)).toHaveCount(0);
		stage = "discard disabled-provider callback without implicitly restoring the saved device";
		const disabledCallback = await observerContext.newPage();
		await disabledCallback.goto(`${origin}${githubCallbackPath}?code=synthetic-unmatched&state=synthetic-unmatched`);
		await expect(disabledCallback).toHaveURL(`${origin}/`);
		await expect(login(disabledCallback)).toBeVisible();
		await expect(settings(disabledCallback)).toHaveCount(0);
		await expect(disabledCallback.locator("#notice")).toContainText("GitHub sign-in is unavailable");
		await checkAccountSettings(observer, { mode: "providers-disabled", hasPassword: true });
		stage = "set a first password on the GitHub-only account and sign in with it";
		const first = randomBytes(24).toString("base64url");
		const passwordSection = providerPage.getByRole("region", { name: "06 / Password", exact: true });
		await passwordSection.getByLabel("New password", { exact: true }).fill(first);
		await passwordSection.getByLabel("Confirm password", { exact: true }).fill(`${first}-mismatch`);
		await passwordSection.getByRole("button", { name: "Set password", exact: true }).click();
		await expect(passwordSection.getByRole("alert").getByText("Passwords do not match.")).toBeVisible();
		await passwordSection.getByLabel("New password", { exact: true }).fill(first);
		await passwordSection.getByLabel("Confirm password", { exact: true }).fill(first);
		await passwordSection.getByRole("button", { name: "Set password", exact: true }).click();
		await expect(passwordSection.getByRole("button", { name: "Change password", exact: true })).toBeVisible();
		await signOut(providerPage);
		await submitPassword(providerPage, githubUser, "GitHub account first password", first);
		await settings(providerPage).waitFor();
		assert.deepEqual(traffic.unexpected, []);
		assert.ok(traffic.noiseSockets > 0, "No same-origin Noise WebSocket was observed");
		console.log("Chromium passed provider-disabled restart: the same pinned accounts restored with correct password UI and no guest onboarding.");
	} finally {
		await browser.close();
	}
}

main().catch((error) => {
	const where = error.stack?.match(/browser-(?:host-account-switch|host-onboarding(?:-helpers)?|theme)\.cjs:\d+:\d+/)?.[0];
	// Playwright errors can include inputs, OAuth URLs and rendered text. Report only the stage/source.
	console.error(`${error.name}: ${stage}${where ? ` (${where})` : ""}`);
	process.exitCode = 1;
});
