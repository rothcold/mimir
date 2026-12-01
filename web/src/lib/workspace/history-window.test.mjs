import assert from "node:assert/strict";
import { test } from "node:test";
import {
	applyHistoryChanges,
	HistoryCache,
	latestWindow,
	prependHistory,
	retainLiveActivity,
} from "./history-window.ts";

const row = (id, seq, answer = null, text = id) => ({
	id,
	order_seq: String(seq),
	state: answer === null ? "queued" : "answered",
	text,
	answer,
	attachments: [],
	has_updates: false,
});
const page = (items, older = null, since = "latest") => ({
	items,
	older,
	since,
});
const delta = (items, since = "after", more = false) => ({
	type: "history_changes",
	items,
	since,
	more,
});

test("history changes replace known late finals and append precisely by 64-bit order without bridging unloaded history", () => {
	const beginning = latestWindow(
		page(
			[row("old-known", 9007199254740992n), row("latest", 9007199254740993n)],
			"older",
		),
	);
	const refreshed = applyHistoryChanges(
		beginning,
		delta([
			row("new-2", 9007199254740995n),
			row("older-unloaded", 9007199254740991n, "Late final for unloaded turn"),
			row("old-known", 9007199254740992n, "Late final for loaded turn"),
			row("new-1", 9007199254740994n),
		]),
	);
	assert.deepEqual(
		refreshed.rows.map(({ id }) => id),
		["old-known", "latest", "new-1", "new-2"],
	);
	assert.equal(refreshed.rows[0].answer, "Late final for loaded turn");
	assert.equal(refreshed.older, "older");
	assert.equal(refreshed.since, "after");
	const expanded = prependHistory(
		refreshed,
		page(
			[
				row(
					"older-unloaded",
					9007199254740991n,
					"Late final for unloaded turn",
				),
			],
			null,
			"from-older-page",
		),
	);
	assert.equal(expanded.rows[0].id, "older-unloaded");
	assert.equal(expanded.since, "after");
	assert.equal(expanded.older, null);
});

test("an older capped view retains its anchor-side rows and does not bridge the omitted latest interval", () => {
	const rows = Array.from({ length: 181 }, (_, i) => row(`id-${i + 1}`, i + 1));
	let window = latestWindow(page(rows.slice(161), "earlier"));
	for (let i = 161; i > 1; i -= 20)
		window = prependHistory(
			window,
			page(rows.slice(i - 20, i), `older-${i}`, "not-since"),
		);
	assert.equal(window.rows.length, 160);
	assert.equal(window.includesLatest, false);
	const gap = applyHistoryChanges(
		window,
		delta([row("new", 182), row("id-2", 2, "updated")]),
	);
	assert.equal(gap.rows[0].answer, "updated");
	assert.equal(gap.rows.length, 160);
	assert.equal(gap.rows.at(-1).id, "id-161");
	assert.equal(gap.since, "after");
});

test("history rejects cursors that would not advance and immutable order changes", () => {
	const window = latestWindow(page([row("a", 1)], "same"));
	assert.throws(
		() => prependHistory(window, page([], "same")),
		/did not advance/,
	);
	assert.throws(
		() => applyHistoryChanges(window, delta([], "latest", true)),
		/did not advance/,
	);
	assert.throws(
		() => applyHistoryChanges(window, delta([row("a", 2)])),
		/insertion order/,
	);
	assert.throws(
		() => latestWindow(page([row("a", "01")])),
		/Invalid Noise history/,
	);
});

test("cached hot pages and pending receipts stay bounded, scoped to chat and discarded on close", () => {
	const cache = new HistoryCache();
	for (let i = 1; i <= 6; ++i)
		cache.put(`chat-${i}`, page([row(`id-${i}`, i)]));
	assert.equal(cache.get("chat-1").rows.length, 1);
	cache.put("chat-7", page([row("id-7", 7)]));
	assert.equal(cache.get("chat-2"), undefined);
	assert.ok(cache.get("chat-1"));
	const wide = "🌐".repeat(122880);
	for (let i = 1; i <= 5; ++i)
		cache.put(`large-${i}`, page([row(`large-${i}`, i, null, wide)]));
	assert.equal(
		cache.get("large-1"),
		undefined,
		"UTF-8 byte budget also limits the cache",
	);
	assert.ok(cache.get("large-5"));
	const own = {
		id: "owned",
		text: "sent",
		state: "queued",
		answer: null,
		fresh: true,
	};
	cache.recordReceipt("chat-7", own);
	cache.reconcile("other-chat", [row("owned", 1)]);
	assert.deepEqual(cache.receipts("chat-7"), [own]);
	cache.reconcile("chat-7", [row("owned", 1)]);
	assert.deepEqual(cache.receipts("chat-7"), []);
	cache.recordReceipt("chat-7", own);
	cache.clear();
	assert.equal(cache.get("large-5"), undefined);
	assert.deepEqual(cache.receipts("chat-7"), []);
});

test("settled activity has a bounded recent tail without dropping a live approval behind progress", () => {
	const approval = {
		id: "approval",
		kind: "commentary",
		text: "Choose",
		choices: ["once"],
	};
	const updates = [
		approval,
		...Array.from({ length: 30 }, (_, i) => ({
			id: String(i),
			kind: "progress",
			text: "progress",
		})),
	];
	const visible = retainLiveActivity(updates);
	assert.equal(visible.length, 24);
	assert.equal(visible[0], approval);
	assert.equal(visible.at(-1).id, "29");
});

test("hot page advances its verified cursor in-place and never trims an opaque older boundary", () => {
	const rows = Array.from({ length: 20 }, (_, i) => row(`id-${i + 1}`, i + 1));
	const cache = new HistoryCache();
	cache.put("chat", page(rows, "older"));
	cache.advance("chat", "latest", delta([row("id-1", 1, "confirmed final")]));
	assert.equal(cache.get("chat").rows[0].answer, "confirmed final");
	assert.equal(cache.get("chat").since, "after");
	assert.equal(cache.get("chat").older, "older");
	cache.advance("chat", "latest", delta([row("id-1", 1, "stale result")]));
	assert.equal(cache.get("chat").rows[0].answer, "confirmed final");
	cache.advance("chat", "after", delta([row("id-21", 21)], "next"));
	assert.equal(
		cache.get("chat"),
		undefined,
		"need a fresh latest cursor after growing past the cache page",
	);
});

test("receipt times yield to canonical history and late finals keep the owner time", () => {
	const cache = new HistoryCache();
	const chat = "chat";
	const sent_at = 1_700_000_000;
	const answered_at = 1_700_000_180;
	const owner = { ...row("owned", 2), sent_at };
	const receipt = { ...owner, fresh: true };
	const latest = page([row("earlier", 1)]);
	cache.put(chat, latest);
	cache.recordReceipt(chat, receipt);
	assert.equal(cache.receipts(chat)[0].sent_at, sent_at);
	const confirmed = delta([owner], "confirmed");
	cache.advance(chat, latest.since, confirmed);
	cache.reconcile(chat, confirmed.items);
	assert.deepEqual(cache.receipts(chat), []);
	assert.equal(cache.get(chat).rows[1].sent_at, sent_at);
	const late = {
		...owner,
		state: "released",
		answer: "Late reply",
		answered_at,
	};
	cache.advance(chat, confirmed.since, delta([late], "settled"));
	assert.deepEqual(cache.get(chat).rows, [latest.items[0], late]);
});
