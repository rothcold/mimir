import assert from "node:assert/strict";
import { test } from "node:test";
import { threadPages } from "./client-support.ts";

const thread = (id, activity_seq, archived = false) => ({
	id,
	activity_seq,
	archived,
	channel: "general",
	title: id,
});

test("threadPages orders all pages together by exact descending activity, stable on ties and missing values", async () => {
	const cursors = [];
	const chats = await threadPages(async (after) => {
		cursors.push(after);
		if (after === null)
			return {
				items: [
					thread("nine", "9"),
					thread("legacy"),
					thread("large", "9007199254740992"),
				],
				next: "creation-cursor",
			};
		return {
			items: [
				thread("recent", "9007199254740993"),
				thread("ten", "10", true),
				thread("tie", "9"),
				thread("zero", "0"),
			],
			next: null,
		};
	});
	assert.deepEqual(cursors, [null, "creation-cursor"]);
	assert.deepEqual(
		chats.map((chat) => chat.id),
		["recent", "large", "ten", "nine", "tie", "legacy", "zero"],
	);
	assert.equal(chats[2].archived, 1);
});

test("threadPages keeps legacy server order when activity is absent", async () => {
	const chats = await threadPages(async () => ({
		items: [thread("b"), thread("a")],
		next: null,
	}));
	assert.deepEqual(
		chats.map((chat) => chat.id),
		["b", "a"],
	);
});
