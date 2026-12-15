import assert from "node:assert/strict";
import { test } from "node:test";
import { knowledgeHash, knowledgeRoute } from "./route.ts";

test("knowledge routes round-trip filenames as one URL component", () => {
	for (const path of ["notes/中文 #1.md", "a%2Fb?/index.md", "x+y & z.txt"]) {
		const view = { name: "file", library: "lib-1", path };
		assert.deepEqual(knowledgeRoute(knowledgeHash(view)), view);
	}
});

test("malformed paths do not open a file", () => {
	for (const path of ["", "%", "..%2Fa.md", "a%00b", "a/b", "%2Fnotes"]) {
		assert.deepEqual(knowledgeRoute(`knowledge/file/lib-1/${path}`), {
			name: "libraries",
		});
	}
});
