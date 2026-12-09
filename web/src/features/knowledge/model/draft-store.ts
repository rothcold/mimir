import type { EditorState } from "./publish-state.ts";

// Unpublished edits and unconfirmed requests outlive a reconnect, which remounts the workspace.
// They stay in memory for this tab and device only; nothing is written to browser storage.
const drafts = new Map<string, EditorState>();
const requests = new Map<string, string>();

export const draftKey = (
	scope: string,
	library: string,
	path: string | undefined,
) => `${scope}\0${library}\0${path ?? ""}`;

export function rememberDraft(key: string, state: EditorState) {
	const unsaved =
		state.text !== state.original ||
		state.pending !== undefined ||
		state.status.kind === "needs_resolution";
	if (unsaved) drafts.set(key, state);
	else drafts.delete(key);
}
export const recallDraft = (key: string) => drafts.get(key);
export const forgetDraft = (key: string) => drafts.delete(key);

/** A stable request ID per confirmed action (import, decision, publish) until it succeeds. */
export function requestId(key: string) {
	let id = requests.get(key);
	if (!id) {
		id = crypto.randomUUID();
		requests.set(key, id);
	}
	return id;
}
export const settleRequest = (key: string) => requests.delete(key);

const previews = new Map<string, unknown>();
/** An open import preview, so that a confirmation can be retried after a reconnect. */
export function keepPreview<T>(key: string, preview: T | undefined) {
	if (preview === undefined) previews.delete(key);
	else previews.set(key, preview);
}
export const recallPreview = <T>(key: string) =>
	previews.get(key) as T | undefined;
