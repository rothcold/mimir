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

async function signup(page, { username, password, email }, readCode) {
	await signIn(page).waitFor();
	await submit(page, "Create account");
	await expect(page.getByRole("heading", { name: "Create your account" })).toBeFocused();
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

async function githubSignIn(page, { returnFromGitHub, occupied, username }) {
	await signIn(page).waitFor();
	const origin = new URL(page.url()).origin;
	const authorization = "https://github.com/login/oauth/authorize?**";
	const redirect = async (route) => {
		const provider = new URL(route.request().url());
		assert.equal(provider.searchParams.get("redirect_uri"), `${origin}/`);
		const callback = await returnFromGitHub(provider.searchParams.get("state"));
		assert.equal(new URL(callback).origin, origin);
		await route.fulfill({ status: 303, headers: { location: callback } });
	};
	await page.route(authorization, redirect);
	try {
		await submit(page, "Continue with GitHub");
		if (username !== undefined) {
			const field = page.getByLabel("Workspace username", { exact: true });
			await expect(field).toBeFocused();
			assert.equal(page.url(), `${origin}/`);
			assert.equal(await page.evaluate(() => sessionStorage.getItem("rothcold.github-onboarding")), null);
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
		assert.equal(await page.getByRole("heading", { name: "Change password" }).count(), 0);
		await page.reload();
		await page.getByRole("region", { name: "Email address" }).waitFor();
		assert.equal(await page.getByRole("heading", { name: "Change password" }).count(), 0);
	} finally {
		await page.unroute(authorization, redirect);
	}
}

async function checkAccountSettings(page, { mode, hasPassword }) {
	await page.reload();
	await settings(page).click();
	const email = page.getByRole("region", { name: "Email address" });
	const changePassword = page.getByRole("heading", { name: "Change password" });
	if (mode === "legacy") {
		await expect(changePassword).toBeVisible();
		await expect(email).toHaveCount(0);
		return;
	}
	await expect(email).toBeVisible();
	if (hasPassword) await expect(changePassword).toBeVisible();
	else await expect(changePassword).toHaveCount(0);
	const bind = email.getByRole("button", { name: "Send verification code" });
	if (mode === "providers-disabled") {
		await expect(email.getByText("Email changes are currently unavailable on this server.")).toBeVisible();
		await expect(bind).toHaveCount(0);
	} else {
		assert.equal(mode, "registration");
		await expect(bind).toBeVisible();
	}
}

module.exports = { signup, bindEmail, githubSignIn, checkAccountSettings };
