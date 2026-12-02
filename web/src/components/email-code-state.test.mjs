import assert from "node:assert/strict";
import { test } from "node:test";
import {
	emailCodeAvailability,
	emailCodeDelivery,
	emailCodeLength,
	emailCodePattern,
} from "./email-code-state.ts";

test("email code guidance distinguishes relay acceptance from unconfirmed delivery", () => {
	const email = "fixture@example.test";
	assert.match(
		emailCodeDelivery(email, true),
		/mail server accepted .*Check your inbox/,
	);
	const unconfirmed = emailCodeDelivery(email, false);
	assert.match(unconfirmed, /couldn't confirm delivery/);
	assert.match(unconfirmed, /If the code arrives, enter it below/);
	assert.match(unconfirmed, /Resend code when it becomes available/);
});

test("the email code can be entered during cooldown, but cannot be verified or resent after expiry", () => {
	assert.deepEqual(emailCodeAvailability(59.5, 120, 60), {
		expired: false,
		wait: 1,
		canResend: false,
	});
	assert.deepEqual(emailCodeAvailability(60, 120, 60), {
		expired: false,
		wait: 0,
		canResend: true,
	});
	assert.deepEqual(emailCodeAvailability(120, 120, 60), {
		expired: true,
		wait: 0,
		canResend: false,
	});
});

test("email code validation accepts exactly eight ASCII digits, including leading zeros", () => {
	assert.equal(emailCodeLength, 8);
	const matches = (code) => new RegExp(`^(?:${emailCodePattern})$`).test(code);
	assert.equal(matches("00123456"), true);
	for (const code of [
		"1234567",
		"123456789",
		"1234567a",
		"١٢٣٤٥٦٧٨",
		" 00123456",
	])
		assert.equal(matches(code), false);
});
