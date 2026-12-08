import type { JSONContent } from "@tiptap/core";
import type { Draft } from "../../../lib/workspace/models.ts";

// Literal clipboard content stays local; requests contain only the serialized Markdown.
const literalClipboardDrafts = new WeakMap<Draft, JSONContent>();
export function saveComposerDraft(
	drafts: Map<string, Draft>,
	key: string,
	draft: Draft,
	literalContent: JSONContent | undefined,
) {
	if (literalContent) literalClipboardDrafts.set(draft, literalContent);
	else literalClipboardDrafts.delete(draft);
	drafts.set(key, draft);
}
export function literalDraft(draft: Draft | undefined) {
	return draft && literalClipboardDrafts.get(draft);
}
