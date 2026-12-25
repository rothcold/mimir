import assert from "node:assert/strict";
import { test } from "node:test";
import { unreadWindow } from "./unread-window.ts";

function page(last) {
	return {
		items: Array.from({ length: 20 }, (_, index) => {
			const id = String(last - 19 + index);
			return { id, order_seq: id, answer: id, has_updates: false };
		}),
		older: last > 20 ? String(last - 20) : null,
		since: `revision-${last}`,
	};
}

test("a late final comes first in thread order even across a capped window", async () => {
	const read = [];
	const window = await unreadWindow(
		new Set(["33", "194", "88"]),
		async (cursor) => {
			read.push(cursor);
			return page(Number(cursor ?? 200));
		},
	);
	assert.equal(window.rows[0].id, "21");
	assert.equal(window.older, "20");
	assert.equal(window.since, "revision-200");
	assert.equal(window.includesLatest, false);
	assert.equal(window.rows.length, 160);
	assert.equal(read.length, 9);
});

test("stop at the earliest matching page when a notification is stale", async () => {
	const window = await unreadWindow(
		new Set(["190", "missing"]),
		async (cursor) => page(Number(cursor ?? 200)),
	);
	assert.equal(window.rows[0].id, "181");
	assert.equal(window.includesLatest, true);
});

test("stop a first-unread jump if earlier pages cycle", async () => {
	await assert.rejects(
		unreadWindow(new Set(["1"]), async (cursor) => ({
			...page(80),
			older: cursor === "a" ? "b" : "a",
		})),
		/Repeated history cursor/,
	);
});
