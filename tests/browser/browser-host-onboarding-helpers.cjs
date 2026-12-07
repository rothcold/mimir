// Real Web exercises for a joined, disposable Host; the harness supplies synthetic provider responses.
const assert = require("node:assert/strict");
const { expect } = require(`${process.env.PLAYWRIGHT_DIR || "playwright"}/test`);
const { themeScreens } = require("./browser-theme.cjs");

const signIn = (page) => page.getByRole("heading", { name: "Sign in", exact: true });
const settings = (page) => page.getByRole("link", { name: "Settings", exact: true });
const codeInput = (page) => page.getByLabel("Verification code", { exact: true });
const submit = (page, name) => page.getByRole("button", { name, exact: true }).click();

async function screens(page, name) {
	if (!process.env.SHOTS) return;
	const viewport = page.viewportSize();
	for (const width of [1120, 375]) {
		await page.setViewportSize({ width, height: 820 });
		await themeScreens(page, `official-${name}-${width}`, [["h1"]]);
	}
	if (viewport) await page.setViewportSize(viewport);
}

async function expectSignupLegalLinks(page) {
	for (const [name, path] of [["Privacy policy", "/privacy"], ["Terms of service", "/terms"]]) {
		const link = page.getByRole("link", { name, exact: true });
		await expect(link).toBeVisible();
		await expect(link).toHaveAttribute("href", path);
	}
}

async function signup(page, { username, password, email }, readCode) {
	await signIn(page).waitFor();
	await submit(page, "Create account");
	await expect(page.getByRole("heading", { name: "Create your account" })).toBeFocused();
	await expectSignupLegalLinks(page);
	await page.getByLabel("Username", { exact: true }).fill(username);
	await page.getByLabel("Password", { exact: true }).fill(password);
	await page.getByLabel("Email address", { exact: true }).fill(email);
	await submit(page, "Send verification code");
	await expect(codeInput(page)).toBeFocused();
	assert.equal(await settings(page).count(), 0, "a pending signup has not entered the workspace");
	await expect(page.getByRole("button", { name: /^Resend code/ })).toBeDisabled();
	await screens(page, "signup-code");
	const code = await readCode(email);
	assert.match(code, /^\d{8}$/);
	await codeInput(page).fill(code === "00000000" ? "99999999" : "00000000");
	await submit(page, "Verify email");
	await expect(page.locator("#notice")).not.toBeEmpty();
	await expect(codeInput(page)).toBeVisible();
	await expect(codeInput(page)).toHaveValue("");
	await codeInput(page).fill(code);
	await codeInput(page).press("Enter");
	await signIn(page).waitFor();
	await expect(page.locator("#notice")).toContainText("Email verified");
	assert.equal(await settings(page).count(), 0, "verification does not itself enroll a browser device");
}

async function bindEmail(page, { current, replacement }, readCode) {
	await settings(page).click();
	const emailSection = page.getByRole("region", { name: "Email address" });
	const verified = emailSection.getByText(`Verified email: ${current}`, { exact: true });
	if (current) await verified.waitFor();
	await emailSection.getByRole("textbox").fill(replacement);
	await submit(emailSection, "Send verification code");
	await expect(codeInput(emailSection)).toBeFocused();
	if (current) await expect(verified).toBeVisible();
	await screens(page, "pending-email-change");
	await codeInput(emailSection).fill(await readCode(replacement));
	await submit(emailSection, "Verify email");
	await expect(emailSection.getByText(`Verified email: ${replacement}`, { exact: true })).toBeVisible();
	await page.reload();
	await expect(emailSection.getByText(`Verified email: ${replacement}`, { exact: true })).toBeVisible();
}

async function githubSignIn(page, { consent, occupied, username }) {
	await signIn(page).waitFor();
	const origin = new URL(page.url()).origin;
	await submit(page, "Continue with GitHub");
	await consent(page);
	assert.equal(page.url(), `${origin}/`);
	assert.equal(await page.evaluate(() => sessionStorage.getItem("rothcold.github-onboarding")), null);
	if (username !== undefined) {
		const field = page.getByLabel("Workspace username", { exact: true });
		await expect(field).toBeFocused();
		await expectSignupLegalLinks(page);
		await screens(page, "github-username");
		if (username === null) {
			await submit(page, "Cancel");
			await signIn(page).waitFor();
			await page.reload();
			await signIn(page).waitFor();
			return;
		}
		if (occupied) {
			await field.fill(occupied);
			await submit(page, "Open workspace");
			await expect(page.locator("#notice")).toContainText("username is already taken");
			assert.equal(await settings(page).count(), 0);
		}
		await field.fill(username);
		await field.press("Enter");
	}
	await settings(page).click();
	await page.getByRole("region", { name: "Email address" }).waitFor();
	await expectSetPassword(page);
	await page.reload();
	await page.getByRole("region", { name: "Email address" }).waitFor();
	await expectSetPassword(page);
}

// A GitHub-only account has no password to change; Settings offers a first password instead.
async function expectSetPassword(page) {
	const section = page.getByRole("region", { name: "06 / Password", exact: true });
	await expect(section.getByRole("button", { name: "Set password", exact: true })).toBeVisible();
	assert.equal(await section.getByLabel("Current password", { exact: true }).count(), 0);
}

// The owner creates and revokes invites; a guest opens the link and registers with it.
async function inviteSignup(owner, guest, origin, { username, password, email }, readCode) {
	await owner.reload();
	await settings(owner).click();
	const section = owner.getByRole("region", { name: "09 / Invites", exact: true });
	await expect(section).toContainText("3 of 3 invites available.");
	await submit(section, "Create invite");
	const link = await section.getByLabel("Invite link", { exact: true }).inputValue();
	const prefix = `${origin}/#invite=`;
	assert.ok(link.startsWith(prefix));
	const code = link.slice(prefix.length);
	assert.match(code, /^[0-9A-Z]{4}-[0-9A-Z]{4}-[0-9A-Z]{4}$/);
	await expect(section).toContainText("2 of 3 invites available.");
	await screens(owner, "invite-created");
	await submit(section, "Create invite");
	await expect(section).toContainText("1 of 3 invites available.");
	// The newest invite is listed first; revoking it returns its slot.
	await section.getByRole("button", { name: /^Revoke invite ending / }).first().click();
	await expect(section).toContainText("2 of 3 invites available.");
	await expect(section.getByRole("button", { name: /^Revoke invite ending / })).toHaveCount(1);

	await guest.goto(link);
	await expect(guest).toHaveURL(`${origin}/`);
	await expect(guest.getByRole("heading", { name: "Create your account" })).toBeVisible();
	await expectSignupLegalLinks(guest);
	const invite = guest.getByLabel("Invite code", { exact: true });
	await expect(invite).toHaveValue(code);
	await screens(guest, "invite-signup");
	await guest.getByLabel("Username", { exact: true }).fill(username);
	await guest.getByLabel("Email address", { exact: true }).fill(email);
	await invite.fill("0000-0000-0000");
	await guest.getByLabel("Password", { exact: true }).fill(password);
	await submit(guest, "Send verification code");
	await expect(guest.locator("#notice")).toContainText("Invalid or expired invite");
	await invite.fill(code.toLowerCase());
	await guest.getByLabel("Password", { exact: true }).fill(password);
	await submit(guest, "Send verification code");
	await expect(codeInput(guest)).toBeFocused();
	await codeInput(guest).fill(await readCode(email));
	await codeInput(guest).press("Enter");
	await signIn(guest).waitFor();
	await expect(guest.locator("#notice")).toContainText("Email verified");
	assert.equal(await guest.evaluate(() => sessionStorage.getItem("rothcold.invite")), null);
	return section;
}

async function checkAccountSettings(page, { mode, hasPassword }) {
	await page.reload();
	await settings(page).click();
	const email = page.getByRole("region", { name: "Email address" });
	const changePassword = page.getByRole("heading", { name: "06 / Password" });
	if (mode === "legacy") {
		await expect(changePassword).toBeVisible();
		await expect(email).toHaveCount(0);
		return;
	}
	await expect(email).toBeVisible();
	await expect(changePassword).toBeVisible();
	if (hasPassword) await expect(page.getByRole("button", { name: "Change password", exact: true })).toBeVisible();
	else await expectSetPassword(page);
	const bind = email.getByRole("button", { name: "Send verification code" });
	if (mode === "providers-disabled") {
		await expect(email.getByText("Email changes are currently unavailable on this server.")).toBeVisible();
		await expect(bind).toHaveCount(0);
	} else {
		assert.equal(mode, "registration");
		await expect(bind).toBeVisible();
	}
}

module.exports = { signup, bindEmail, githubSignIn, checkAccountSettings, expectSignupLegalLinks, inviteSignup };
