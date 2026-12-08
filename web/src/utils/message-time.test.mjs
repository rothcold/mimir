import assert from "node:assert/strict";
import test from "node:test";
import { formatMessageTime } from "./message-time.ts";

test("message time labels use the viewer's zone while dateTime stays UTC", () => {
	const seconds = Date.parse("2026-01-01T02:30:00Z") / 1000;
	const local = (timeZone) =>
		new Intl.DateTimeFormat("en-US", {
			dateStyle: "medium",
			timeStyle: "short",
			timeZone,
		});
	const utc = formatMessageTime(seconds, local("UTC"));
	const pacific = formatMessageTime(seconds, local("America/Los_Angeles"));
	assert.equal(utc.iso, "2026-01-01T02:30:00.000Z");
	assert.equal(pacific.iso, utc.iso);
	assert.match(utc.label, /Jan 1, 2026, 2:30\s+AM/);
	assert.match(pacific.label, /Dec 31, 2025, 6:30\s+PM/);
});

test("unknown or invalid message times do not become dates", () => {
	for (const unknown of [undefined, null, 1.25, NaN, Number.MAX_SAFE_INTEGER])
		assert.equal(formatMessageTime(unknown), undefined);
	assert.equal(formatMessageTime(0).iso, "1970-01-01T00:00:00.000Z");
});
