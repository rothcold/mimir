import { test } from "node:test";
import assert from "node:assert/strict";
import {
	available,
	validateRoute,
	needsCommand,
	needsMention,
	mentionText,
	directMessages,
	mergeChanges,
	isReply,
	unfinished,
} from "./routing.ts";
const a = {
	id: "1",
	username: "one",
	status: "active",
	generation: "9007199254740999",
	backend: "hermes",
	features: ["chat", "commands"],
	commands: ["model"],
	online: false,
};
const b = { ...a, id: "2", username: "two" };
const members = ["1", "2"];
const agents = [a, b];
const auto = { kind: "auto" };
test("offline is eligible; all mention-only blocks typed and pasted labels, never routes by name", () => {
	assert.ok(available(a));
	assert.ok(!available({ ...a, backend: null }));
	assert.ok(!available({ ...a, status: "archived" }));
	for (const text of ["@all", "@one", "> @two", "`@one`"])
		assert.equal(
			validateRoute({ members, intent: auto }, agents, text, false),
			needsMention,
		);
	assert.equal(
		validateRoute({ members, intent: auto }, agents, "", true),
		needsMention,
	);
	assert.equal(
		validateRoute({ members: ["1"], intent: auto }, agents, "plain", false),
		"",
	);
	assert.equal(
		validateRoute(
			{ members, intent: auto },
			[a, { ...b, features: ["chat", "decide"] }],
			"plain",
			false,
		),
		"",
	);
	assert.equal(
		mentionText({ kind: "mention", agents: ["2", "1"] }, agents, "hello"),
		"@two @one hello",
	);
	assert.ok(
		validateRoute(
			{ members: [], intent: { kind: "all" } },
			agents,
			"hello",
			false,
		),
	);
});
test("only a unique current command target can send, even after a switch or edit", () => {
	const intent = {
		kind: "command",
		agent: a.id,
		generation: a.generation,
		name: "model",
	};
	assert.equal(
		validateRoute({ members, intent }, agents, "/model now", false),
		"",
	);
	for (const invalid of [
		auto,
		{ kind: "all" },
		{ kind: "mention", agents: members },
		{ ...intent, generation: "2" },
	])
		assert.equal(
			validateRoute({ members, intent: invalid }, agents, "/model", false),
			needsCommand,
		);
	assert.equal(
		validateRoute({ members: ["2"], intent }, agents, "/model", false),
		needsCommand,
	);
	assert.equal(
		validateRoute(
			{ members, intent },
			[{ ...a, commands: [] }, b],
			"/model",
			false,
		),
		needsCommand,
	);
	assert.equal(
		validateRoute({ members, intent }, agents, "/other", false),
		needsCommand,
	);
});
test("attachment support follows actual recipients, not everyone in the thread or proposed DM guests", () => {
	const roster = [
		{ ...a, features: [...a.features, "decide", "attachments"] },
		b,
	];
	const check = (intent, dm = false) =>
		validateRoute(
			{ members: dm ? [a.id] : members, intent },
			roster,
			intent.kind === "command" ? "/model" : "",
			false,
			{ dm, files: true },
		);
	const mention = { kind: "mention", agents: [b.id] };
	assert.equal(check(auto), "");
	assert.equal(check(mention, true), "");
	assert.equal(check({ kind: "mention", agents: [a.id] }), "");
	assert.match(check(mention), /@two cannot receive files/);
	assert.match(check({ kind: "all" }), /@two cannot receive files/);
	assert.match(
		check({
			kind: "command",
			name: "model",
			agent: b.id,
			generation: b.generation,
		}),
		/@two cannot receive files/,
	);
});
test("only explicit join choices can introduce a nonmember, up to the thread limit", () => {
	const intent = { kind: "mention", agents: [b.id] };
	const selection = { members: [a.id], intent };
	assert.match(
		validateRoute(selection, agents, "hi", true),
		/no longer a participant/,
	);
	const invited = { ...selection, invites: [b.id] };
	assert.equal(validateRoute(invited, agents, "hi", true), "");
	const full = [a.id, ...Array.from({ length: 15 }, (_, i) => `other-${i}`)];
	assert.match(
		validateRoute({ ...invited, members: full }, agents, "hi", false),
		/up to 16/,
	);
});
test("direct messages pin before exact activity, never appear as category threads", () => {
	const dm = (id, activity_seq, pinned = false) => ({
		dm: id,
		activity_seq,
		pinned,
	});
	assert.deepEqual(
		directMessages([
			dm("b", "9007199254740992"),
			dm("a", "9007199254740993"),
			dm("c", "1", true),
			{ ...dm("d", "9"), hidden: true },
			{ dm: null },
		]).map((c) => c.dm),
		["c", "a", "b"],
	);
});
test("origin scopes legacy ids and a late final stays in its own round", () => {
	const owner = { id: "1", origin: "owner", round: "a" };
	const reply = { ...owner, origin: "reply" };
	const latest = { ...owner, id: "2", round: "b" };
	const entries = mergeChanges([owner, latest], [reply, reply]);
	assert.deepEqual(entries, [owner, reply, latest]);
	assert.deepEqual(entries.filter(isReply), [reply]);
	assert.deepEqual(
		[
			"answered",
			"accepted",
			"released",
			"reserved",
			"queued",
			"unknown",
			"declined",
		].filter((state) => unfinished({ state })),
		["accepted", "reserved", "queued", "unknown"],
	);
});
