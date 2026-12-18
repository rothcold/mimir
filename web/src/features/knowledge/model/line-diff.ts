import type { KnowledgeLine } from "../../../lib/workspace/knowledge.ts";
import { lines } from "./conflict-merge.ts";

// Display only: published diffs come from the server. Bounded to keep the browser responsive.
const maxCells = 4_000_000;

/** Line changes from `before` to `after` with up to `context` unchanged lines around each change. */
export function lineDiff(before: string, after: string, context = 3) {
	const a = lines(before);
	const b = lines(after);
	let start = 0;
	while (start < a.length && start < b.length && a[start] === b[start]) start++;
	let endA = a.length;
	let endB = b.length;
	while (endA > start && endB > start && a[endA - 1] === b[endB - 1]) {
		endA--;
		endB--;
	}
	const x = a.slice(start, endA);
	const y = b.slice(start, endB);
	if (x.length * y.length > maxCells) return undefined;
	// Longest common subsequence table, filled from the end.
	const width = y.length + 1;
	const table = new Uint32Array((x.length + 1) * width);
	for (let i = x.length - 1; i >= 0; i--)
		for (let j = y.length - 1; j >= 0; j--)
			table[i * width + j] =
				x[i] === y[j]
					? table[(i + 1) * width + j + 1] + 1
					: Math.max(table[(i + 1) * width + j], table[i * width + j + 1]);
	const all: KnowledgeLine[] = a
		.slice(0, start)
		.map((text) => ({ kind: "context", text }));
	let i = 0;
	let j = 0;
	while (i < x.length || j < y.length) {
		if (i < x.length && j < y.length && x[i] === y[j]) {
			all.push({ kind: "context", text: x[i] });
			i++;
			j++;
		} else if (
			i < x.length &&
			(j >= y.length || table[(i + 1) * width + j] >= table[i * width + j + 1])
		) {
			all.push({ kind: "removed", text: x[i++] });
		} else {
			all.push({ kind: "added", text: y[j++] });
		}
	}
	all.push(
		...a.slice(endA).map((text) => ({ kind: "context" as const, text })),
	);
	const keep = all.map((_, index) =>
		all
			.slice(Math.max(0, index - context), index + context + 1)
			.some((near) => near.kind !== "context"),
	);
	return {
		added: all.filter((line) => line.kind === "added").length,
		removed: all.filter((line) => line.kind === "removed").length,
		lines: all.filter((_, index) => keep[index]),
	};
}
