import type { Attachment } from "../../../lib/noise/noise-link.ts";

/** The only reference form the server links to a knowledge attachment (D10). */
export function attachmentMarkdown({
	id,
	filename,
	kind,
}: Pick<Attachment, "id" | "filename" | "kind">) {
	const label = filename.replace(/[\\[\]]/g, "\\$&");
	const link = `[${label}](mimir://attachment/${id})`;
	return kind === "image" ? `!${link}` : link;
}

/** Replaces the selection with `insert` and returns the new text and cursor position. */
export function insertText(
	text: string,
	start: number,
	end: number,
	insert: string,
) {
	return {
		text: text.slice(0, start) + insert + text.slice(end),
		cursor: start + insert.length,
	};
}
