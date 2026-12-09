import assert from "node:assert/strict";
import test from "node:test";
import {
	fitsOneRecord,
	maxRequestJson,
	oversizedPath,
	requestBytes,
	stagingPlan,
	wireEdits,
} from "./save-plan.ts";

const request = (changes) => ({
	type: "knowledge_save",
	request: "00000000-0000-4000-8000-0000000000c1",
	library: "00000000-0000-4000-8000-0000000000a1",
	base: "1111111111111111111111111111111111111111",
	changes,
});

test("the record limit counts encoded UTF-8 bytes after JSON escaping", () => {
	const overhead = requestBytes(
		request(wireEdits([{ op: "write", path: "a.md", text: "" }], new Map())),
	);
	const room = maxRequestJson - overhead;
	const fits = { op: "write", path: "a.md", text: "x".repeat(room) };
	assert.equal(fitsOneRecord(request(wireEdits([fits], new Map()))), true);
	const over = { ...fits, text: "x".repeat(room + 1) };
	assert.equal(fitsOneRecord(request(wireEdits([over], new Map()))), false);
	// Each newline becomes two JSON bytes; each CJK character three UTF-8 bytes.
	const escaped = { ...fits, text: "\n".repeat(Math.ceil(room / 2) + 1) };
	assert.equal(fitsOneRecord(request(wireEdits([escaped], new Map()))), false);
	const cjk = { ...fits, text: "发".repeat(Math.ceil(room / 3) + 1) };
	assert.equal(fitsOneRecord(request(wireEdits([cjk], new Map()))), false);
});

test("small saves stay inline; large texts are staged, largest first", () => {
	const small = [{ op: "write", path: "a.md", text: "# 发布规范\n" }];
	assert.deepEqual(stagingPlan(request, small), { stage: [], fits: true });
	const edits = [
		{ op: "write", path: "small.md", text: "x".repeat(10_000) },
		{ op: "delete", path: "old.md" },
		{ op: "write", path: "big.md", text: "y".repeat(60_000) },
		{ op: "move", from: "a.md", to: "archive/a.md" },
	];
	assert.deepEqual(stagingPlan(request, edits), { stage: [2], fits: true });
	const both = [
		{ op: "write", path: "a.md", text: "x".repeat(40_000) },
		{ op: "write", path: "b.md", text: "y".repeat(40_000) },
	];
	assert.equal(stagingPlan(request, both).stage.length, 1);
});

test("staged writes reference their upload and keep other edits unchanged", () => {
	const edits = [
		{ op: "write", path: "big.md", text: "y" },
		{ op: "delete", path: "old.md" },
	];
	assert.deepEqual(wireEdits(edits, new Map([[0, "upload-id"]])), [
		{
			op: "write",
			path: "big.md",
			content: { type: "staged", upload: "upload-id" },
		},
		{ op: "delete", path: "old.md" },
	]);
});

test("a text over 512 KiB is refused before any transfer", () => {
	assert.equal(
		oversizedPath([{ op: "write", path: "a.md", text: "x".repeat(524_288) }]),
		undefined,
	);
	assert.equal(
		oversizedPath([
			{ op: "delete", path: "b.md" },
			{ op: "write", path: "a.md", text: "x".repeat(524_289) },
		]),
		"a.md",
	);
});
