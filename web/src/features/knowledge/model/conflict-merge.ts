// Display only. The server builds every resolved file (D11); the client never assembles one.

export const lines = (text: string) => {
	if (text === "") return [];
	const parts = text.split("\n");
	// A final newline ends the last line instead of starting another.
	if (parts.at(-1) === "") parts.pop();
	return parts;
};

/** The text of one side of a region, for display. */
export function regionText(
	text: string,
	range: { start: number; count: number },
) {
	return lines(text)
		.slice(range.start - 1, range.start - 1 + range.count)
		.join("\n");
}
