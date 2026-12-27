import assert from "node:assert/strict";
import { test } from "node:test";
import vectors from "../../../../../server/noise-protocol/vectors/multi-agent-v1.json" with {
	type: "json",
};
import { conversationPages } from "../../../lib/workspace/client-support.ts";
import { decodeMultiAgent } from "../../../lib/workspace/multi-agent.ts";
import { directoryThreads, patchDirectoryThread } from "./directory-threads.ts";
import { workspaceRoute } from "./workspace-route.ts";

const outcome = (op) =>
	vectors.outcomes.find(({ result }) => result.op === op).result;
const roster = decodeMultiAgent("roster", outcome("roster"));
const channels = [
	{ id: "general", name: "General", archived: 0 },
	{ id: "other", name: "Other", archived: 1 },
];
const first = outcome("conversations");
const directory = {
	channels,
	roster,
	...(await conversationPages(async (after) => {
		if (after === null) return decodeMultiAgent("conversations", first);
		assert.equal(after, first.next);
		return decodeMultiAgent("conversations", {
			...first,
			next: null,
			items: [
				{ ...first.items[0], id: "t2", activity_seq: "9007199254741000" },
			],
		});
	})),
};

test("workspaceRoute uses the selected agent link, not a partial ID or a legacy route", () => {
	assert.equal(workspaceRoute(directory, "agents").agents, true);
	assert.equal(workspaceRoute(directory, "agents/a2").agentId, "a2");
	assert.equal(workspaceRoute(directory, "agents/a2/other").agents, false);
	assert.equal(
		workspaceRoute({ channels, chats: [] }, "agents/a2").agents,
		false,
	);
});

test("decoded conversations page before activity sorting; DM links never enter categories", () => {
	assert.deepEqual(
		directoryThreads(channels[0], directory.chats).map((c) => c.id),
		["t2", "t1"],
	);
	const route = workspaceRoute(directory, "dm1");
	assert.equal(route.conversation.dm, "a1");
	assert.equal(route.threadId, "dm1");
	assert.equal(route.chat, undefined);
	assert.equal(route.channel, undefined);
});

test("confirmed thread edits update both directory views without rerouting IDs or touching the DM", () => {
	const edited = patchDirectoryThread(directory, "t1", {
		title: "Updated",
		channel: "other",
		archived: 1,
	});
	const route = workspaceRoute(edited, "t1");
	assert.equal(route.channel.id, "other");
	assert.equal(route.conversation.channel, "other");
	assert.equal(route.conversation.title, "Updated");
	assert.equal(route.chat.title, "Updated");
	assert.equal(route.chat.archived, 1);
	assert.equal(route.conversation.archived, true);
	assert.deepEqual(route.conversation.members, ["a1", "a2"]);
	assert.equal(
		workspaceRoute(edited, "dm1").conversation,
		workspaceRoute(directory, "dm1").conversation,
	);
	const restored = patchDirectoryThread(edited, "t1", { archived: 0 });
	assert.equal(workspaceRoute(restored, "t1").conversation.archived, false);
	assert.equal(workspaceRoute(directory, "t1").channel.id, "general");
});
