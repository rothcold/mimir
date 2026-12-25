import assert from "node:assert/strict";
import { test } from "node:test";
import { inboxSummary } from "./inbox-summary.ts";

const event = (chat, request, unread) => ({
	chat,
	request,
	unread,
	title: "Same title",
	channel: "general",
	preview: request,
});

test("inboxSummary keeps the latest preview even when only older replies are unread", () => {
	const events = [
		event("a", "latest", 0),
		event("b", "other", 1),
		event("a", "older", 1),
		event("c", "read", 0),
		event("a", "oldest", 1),
	];
	const { latest, unread, total } = inboxSummary(events);
	assert.deepEqual(
		latest.map((row) => row.preview),
		["latest", "other", "read"],
	);
	assert.deepEqual(
		[...unread],
		[
			["b", 1],
			["a", 2],
		],
	);
	assert.equal(total, 3);
	assert.deepEqual(
		events.map((row) => row.request),
		["latest", "other", "older", "read", "oldest"],
	);
});

test("inboxSummary distinguishes loading from an empty Inbox", () => {
	assert.equal(inboxSummary(null).latest, null);
	assert.deepEqual(inboxSummary([]).latest, []);
});
