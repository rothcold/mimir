import assert from "node:assert/strict";
import test from "node:test";
import { attachmentMarkdown, insertText } from "./attachment-link.ts";

const id = "00000000-0000-4000-8000-0000000000c1";

test("an image attachment becomes a Markdown image, other files a link", () => {
	assert.equal(
		attachmentMarkdown({ id, filename: "chart.png", kind: "image" }),
		`![chart.png](mimir://attachment/${id})`,
	);
	assert.equal(
		attachmentMarkdown({ id, filename: "report.pdf", kind: "file" }),
		`[report.pdf](mimir://attachment/${id})`,
	);
	assert.equal(
		attachmentMarkdown({ id, filename: "clip.mp4", kind: "video" }),
		`[clip.mp4](mimir://attachment/${id})`,
	);
});

test("brackets and backslashes in the file name are escaped", () => {
	assert.equal(
		attachmentMarkdown({ id, filename: "a[1]\\b].png", kind: "image" }),
		`![a\\[1\\]\\\\b\\].png](mimir://attachment/${id})`,
	);
});

test("the link replaces the selection and the cursor follows it", () => {
	assert.deepEqual(insertText("ab-cd", 2, 3, "[x](y)"), {
		text: "ab[x](y)cd",
		cursor: 8,
	});
	assert.deepEqual(insertText("", 0, 0, "z"), { text: "z", cursor: 1 });
});
