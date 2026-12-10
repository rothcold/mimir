import assert from "node:assert/strict";
import test from "node:test";
import * as conflictMerge from "./conflict-merge.ts";
import { regionText } from "./conflict-merge.ts";
import { lineDiff } from "./line-diff.ts";
import { groupLibraries } from "./libraries.ts";
import { pathProblem } from "./paths.ts";

test("a region shows each side's lines; the client cannot assemble a file", () => {
	const candidate =
		"# Notes\nThe release blocked on a\nstale cache key; version it.\nEnd\n";
	assert.equal(
		regionText(candidate, { start: 3, count: 1 }),
		"stale cache key; version it.",
	);
	assert.equal(regionText(candidate, { start: 3, count: 0 }), "");
	// The server merges every file (D11); only display helpers are exported.
	assert.deepEqual(Object.keys(conflictMerge).sort(), ["lines", "regionText"]);
});

test("the display diff marks added and removed lines with context", () => {
	const diff = lineDiff("a\nb\nc\n", "a\nB\nc\nd\n", 1);
	assert.equal(diff.added, 2);
	assert.equal(diff.removed, 1);
	assert.deepEqual(
		diff.lines.map((line) => `${line.kind[0]}${line.text}`),
		["ca", "rb", "aB", "cc", "ad"],
	);
	assert.deepEqual(lineDiff("same\n", "same\n").lines, []);
});

test("libraries split into global, the bound Agent library and unbound ones", () => {
	const library = (id, kind, bound) => ({ id, kind, bound });
	const grouped = groupLibraries([
		library("a3", "agent", false),
		library("g", "global", false),
		library("a2", "agent", true),
	]);
	assert.equal(grouped.global.id, "g");
	assert.equal(grouped.bound.id, "a2");
	assert.deepEqual(
		grouped.unbound.map((l) => l.id),
		["a3"],
	);
});

test("paths are relative files without empty or parent segments", () => {
	assert.equal(pathProblem("work/README.md"), undefined);
	for (const bad of ["", "/a.md", "a/", "a//b.md", "../x.md", "a/./b.md"])
		assert.notEqual(pathProblem(bad), undefined);
});
