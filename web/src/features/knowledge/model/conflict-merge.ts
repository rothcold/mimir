import type { KnowledgeConflictRegion } from "../../../lib/workspace/knowledge.ts";

export type RegionChoice = "current" | "candidate";

export const lines = (text: string) => {
	if (text === "") return [];
	const parts = text.split("\n");
	// A final newline ends the last line instead of starting another.
	if (parts.at(-1) === "") parts.pop();
	return parts;
};
const joinLines = (parts: string[], finalNewline: boolean) =>
	parts.length ? parts.join("\n") + (finalNewline ? "\n" : "") : "";

/**
 * Builds a file from per-region choices. The server computes the merge (D11); the client only
 * picks a side inside each conflict region. Outside the regions both sides must be identical;
 * otherwise the file has clean changes on both sides that only the server can merge, and the
 * result is `undefined` (choose a whole side or edit by hand).
 */
export function assembleRegions(
	current: string,
	candidate: string,
	regions: KnowledgeConflictRegion[],
	choices: ReadonlyArray<RegionChoice | undefined>,
) {
	if (choices.length !== regions.length || choices.some((c) => !c))
		return undefined;
	const sides = { current: lines(current), candidate: lines(candidate) };
	const out: string[] = [];
	let atCurrent = 0;
	let atCandidate = 0;
	for (const [index, region] of regions.entries()) {
		const currentStart = region.current.start - 1;
		const candidateStart = region.candidate.start - 1;
		const gap = sides.current.slice(atCurrent, currentStart);
		const otherGap = sides.candidate.slice(atCandidate, candidateStart);
		if (
			currentStart < atCurrent ||
			candidateStart < atCandidate ||
			gap.join("\n") !== otherGap.join("\n")
		)
			return undefined;
		out.push(...gap);
		const side = choices[index] === "current" ? "current" : "candidate";
		const range = region[side];
		const start = range.start - 1;
		out.push(...sides[side].slice(start, start + range.count));
		atCurrent = currentStart + region.current.count;
		atCandidate = candidateStart + region.candidate.count;
	}
	const tail = sides.current.slice(atCurrent);
	if (tail.join("\n") !== sides.candidate.slice(atCandidate).join("\n"))
		return undefined;
	out.push(...tail);
	return joinLines(out, current.endsWith("\n") || candidate.endsWith("\n"));
}

/** The text of one side of a region, for display. */
export function regionText(
	text: string,
	range: { start: number; count: number },
) {
	return lines(text)
		.slice(range.start - 1, range.start - 1 + range.count)
		.join("\n");
}
