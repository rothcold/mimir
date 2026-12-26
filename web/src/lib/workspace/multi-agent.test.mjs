import { test } from "node:test";
import assert from "node:assert/strict";
import vectors from "../../../../server/noise-protocol/vectors/multi-agent-v1.json" with {
	type: "json",
};
import {
	decodeMultiAgent,
	decodeResult,
	collectPages,
	multiAgentCapability,
	multiAgentReads,
} from "./multi-agent.ts";

test("multi-agent-v1 negotiated status and every command/result pair", () => {
	assert.deepEqual(
		vectors.statuses.map(
			(s) => s.capabilities?.includes(multiAgentCapability) ?? false,
		),
		[false, false, true],
	);
	const responses = new Map();
	for (const { type, result } of vectors.outcomes) {
		assert.equal(type, "multi_agent");
		assert.equal(decodeResult(result), result);
		responses.set(result.op, result);
	}
	for (const {
		type,
		command: { op },
	} of vectors.requests) {
		assert.equal(type, "multi_agent");
		const result =
			{
				start: "sent",
				send: "sent",
				confirm_handoff: "handoff",
				cancel_handoff: "handoff",
				handoff_status: "handoff",
			}[op] ?? (responses.has(op) ? op : "ok");
		assert.equal(decodeMultiAgent(op, responses.get(result)).op, result);
		assert.throws(() =>
			decodeMultiAgent(op, responses.get(result === "ok" ? "sent" : "ok")),
		);
	}
	assert.equal(decodeMultiAgent("changes", responses.get("reset")).op, "reset");
	assert.ok(multiAgentReads.has("handoff_status"));
	assert.ok(!multiAgentReads.has("decide"));
	assert.ok(!multiAgentReads.has("confirm_handoff"));
});
test("multi-agent-v1 rejects missing fields, unsafe revisions and malformed choices", () => {
	for (const r of [
		{ op: "roster", items: [], next: null },
		{ op: "history", items: [], revision: 1, older: null },
		{ op: "work", items: [{ delivery: "d" }], next: null },
		{ op: "pair_progress", status: "retry" },
		{ op: "sent", chat: "bad" },
	])
		assert.throws(() => decodeResult(r));
});
test("multi-agent-v1 exhausts variable pages and rejects repeated opaque cursors", async () => {
	const cursor = "9007199254740999";
	const page = await collectPages(async (after) => ({
		items: after ? [3] : [1, 2],
		next: after ? null : cursor,
	}));
	assert.deepEqual(page.items, [1, 2, 3]);
	await assert.rejects(collectPages(async () => ({ items: [], next: cursor })));
});
