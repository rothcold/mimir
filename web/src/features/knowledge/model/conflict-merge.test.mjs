import assert from "node:assert/strict";
import test from "node:test";
import { assembleRegions, regionText } from "./conflict-merge.ts";
import { lineDiff } from "./line-diff.ts";
import { groupLibraries } from "./libraries.ts";
import { pathProblem } from "./paths.ts";

const current =
	"# Notes\nThe release blocked on a\nstale cache key in staging.\nEnd\n";
const candidate =
	"# Notes\nThe release blocked on a\nstale cache key; version it.\nEnd\n";
const region = {
	base: { start: 3, count: 1 },
	current: { start: 3, count: 1 },
	candidate: { start: 3, count: 1 },
};

test("each region takes the chosen side; the rest is shared text", () => {
	assert.equal(
		assembleRegions(current, candidate, [region], ["candidate"]),
		candidate,
	);
	assert.equal(
		assembleRegions(current, candidate, [region], ["current"]),
		current,
	);
	assert.equal(
		regionText(candidate, region.candidate),
		"stale cache key; version it.",
	);
});

test("unchosen regions or clean changes outside regions need the server or a hand edit", () => {
	assert.equal(
		assembleRegions(current, candidate, [region], [undefined]),
		undefined,
	);
	const elsewhere = candidate.replace("# Notes", "# Debug notes");
	assert.equal(
		assembleRegions(current, elsewhere, [region], ["candidate"]),
		undefined,
	);
});

test("regions of different sizes keep the surrounding lines aligned", () => {
	const longer =
		"# Notes\nThe release blocked on a\nstale key.\nFlushed.\nEnd\n";
	const grown = { ...region, candidate: { start: 3, count: 2 } };
	assert.equal(
		assembleRegions(current, longer, [grown], ["candidate"]),
		longer,
	);
	assert.equal(assembleRegions(current, longer, [grown], ["current"]), current);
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
