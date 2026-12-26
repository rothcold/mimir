import assert from "node:assert/strict";
import { test } from "node:test";
import vectors from "../../../../../server/noise-protocol/vectors/multi-agent-v1.json" with {
	type: "json",
};
import { multiAgentInboxPages } from "../../../lib/workspace/client-support.ts";
import { decodeMultiAgent } from "../../../lib/workspace/multi-agent.ts";
import { inboxLabels, inboxSummary } from "./inbox-summary.ts";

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

test("decoded Inbox groups delivery IDs across pages and labels archived threads and deleted DM peers", async () => {
	const outcome = (op) =>
		vectors.outcomes.find(({ result }) => result.op === op).result;
	const first = outcome("inbox");
	const events = await multiAgentInboxPages(async (after) => {
		if (after === null) return decodeMultiAgent("inbox", first);
		assert.equal(after, first.next);
		return decodeMultiAgent("inbox", {
			op: "inbox",
			next: null,
			items: [
				{
					id: "push",
					chat: "dm1",
					agent: "a4",
					preview: "Update",
					unread: true,
				},
				{
					id: "older",
					chat: "t1",
					agent: "a1",
					preview: "Earlier",
					unread: true,
				},
			],
		});
	});
	const { latest, unread, total } = inboxSummary(events);
	assert.deepEqual(
		events.map((e) => e.request),
		["d2", "d1", "push", "older"],
	);
	assert.deepEqual(
		latest.map((e) => e.request),
		["d2", "push"],
	);
	assert.equal(total, 3);
	assert.equal(unread.get("t1"), 2);
	const labels = inboxLabels({
		channels: [{ id: "general", name: "General", archived: 0 }],
		chats: [{ id: "t1", channel: "general", title: "Routes", archived: 1 }],
		conversations: [{ id: "dm1", dm: "a4", title: "Old name" }],
		roster: decodeMultiAgent("roster", outcome("roster")),
	});
	assert.deepEqual(labels(latest[0]), {
		category: "General",
		title: "Routes · Brook @brook",
	});
	assert.deepEqual(labels(latest[1]), {
		category: "Direct messages",
		title: "Delta @delta · Deleted agent",
	});
	assert.equal(
		inboxLabels({ channels: [], chats: [] })(latest[1]).title,
		"Conversation",
	);
});
