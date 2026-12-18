import type { KnowledgeEdit } from "../../../lib/workspace/knowledge.ts";

// One Noise record carries at most 65,535 bytes of ciphertext: a 16-byte tag, a one-byte
// record type and the JSON request. The codec re-serializes the request; it never grows.
export const maxRequestJson = 65535 - 16 - 1;
// D12: one text file holds at most 512 KiB.
export const maxTextBytes = 512 * 1024;
// A staged reference has the length of any upload UUID.
const placeholder = "00000000-0000-4000-8000-000000000000";

const encoder = new TextEncoder();
export const textBytes = (text: string) => encoder.encode(text).length;
export const requestBytes = (request: Record<string, unknown>) =>
	textBytes(JSON.stringify(request));
export const fitsOneRecord = (request: Record<string, unknown>) =>
	requestBytes(request) <= maxRequestJson;

/** An edit before its text is placed inline or staged. */
export type DraftEdit =
	| { op: "write"; path: string; text: string }
	| { op: "delete"; path: string }
	| { op: "move"; from: string; to: string };

/** `staged` maps an edit index to the upload ID that holds its text. */
export function wireEdits(
	edits: DraftEdit[],
	staged: ReadonlyMap<number, string>,
): KnowledgeEdit[] {
	return edits.map((edit, index) => {
		if (edit.op !== "write") return edit;
		const upload = staged.get(index);
		return {
			op: "write",
			path: edit.path,
			content:
				upload === undefined
					? { type: "inline", text: edit.text }
					: { type: "staged", upload },
		};
	});
}

/**
 * Chooses the writes to stage with `knowledge_upload` (purpose `text`) so that the request
 * fits one record: the largest texts first, and only as many as needed.
 */
export function stagingPlan(
	request: (changes: KnowledgeEdit[]) => Record<string, unknown>,
	edits: DraftEdit[],
) {
	const staged = new Map<number, string>();
	const order = edits
		.flatMap((edit, index) =>
			edit.op === "write" ? [{ index, size: textBytes(edit.text) }] : [],
		)
		.sort((a, b) => b.size - a.size);
	for (const { index } of order) {
		if (fitsOneRecord(request(wireEdits(edits, staged)))) break;
		staged.set(index, placeholder);
	}
	return {
		stage: [...staged.keys()],
		fits: fitsOneRecord(request(wireEdits(edits, staged))),
	};
}

/** The first path whose text exceeds the single-file limit. */
export function oversizedPath(edits: DraftEdit[]) {
	for (const edit of edits)
		if (edit.op === "write" && textBytes(edit.text) > maxTextBytes)
			return edit.path;
	return undefined;
}
