import type { KnowledgeSaveRequest } from "../../../lib/workspace/knowledge.ts";
import type { DraftEdit } from "./save-plan.ts";

/** A prepared save. After a lost receipt it is resent unchanged, with the same request ID. */
export type PendingSave = {
	library: string;
	base: string | null;
	edits: DraftEdit[];
	request: KnowledgeSaveRequest;
};

export type PublishStatus =
	| { kind: "published"; commit: string | null }
	| { kind: "unpublished" }
	| { kind: "saving" }
	/** The save is confirmed, but main may have merged in changes from another client. */
	| { kind: "reading"; commit: string }
	/** The receipt was lost; the server may have published. Retry resends the same request. */
	| { kind: "unconfirmed" }
	/** The base is not in the formal history any more; nothing was written. */
	| { kind: "stale"; message: string }
	| { kind: "rejected"; message: string }
	| { kind: "needs_resolution"; pending: string };

export type EditorState = {
	base: string | null;
	original: string;
	text: string;
	pending?: PendingSave;
	status: PublishStatus;
};

export type EditorEvent =
	| { type: "edit"; text: string }
	| { type: "save"; pending: PendingSave }
	| { type: "saved"; commit: string }
	| { type: "readback"; commit: string; text: string }
	| { type: "needs_resolution"; pending: string }
	| { type: "lost" }
	| { type: "conflict"; message: string }
	| { type: "rejected"; message: string }
	| { type: "reload"; commit: string | null; text: string }
	| { type: "discard" };

/** The three states the user distinguishes; saving states count as unpublished. */
export function publishLabel(status: PublishStatus) {
	if (status.kind === "published" || status.kind === "reading")
		return "published";
	if (status.kind === "needs_resolution") return "needs_resolution";
	return "unpublished";
}

export function openEditor(
	base: string | null,
	text: string,
	pending?: PendingSave,
): EditorState {
	return {
		base,
		original: text,
		text,
		status: { kind: "published", commit: base },
		...(pending && { pending, status: { kind: "unconfirmed" } }),
	};
}

export function newFileEditor(base: string | null): EditorState {
	return { base, original: "", text: "", status: { kind: "unpublished" } };
}

const sameInput = (pending: PendingSave, other: Omit<PendingSave, "request">) =>
	pending.library === other.library &&
	pending.base === other.base &&
	JSON.stringify(pending.edits) === JSON.stringify(other.edits);

/** Reuses the pending request ID only for identical input. */
export function saveRequestId(
	input: Omit<PendingSave, "request">,
	previous: PendingSave | undefined,
	uuid: () => string = () => crypto.randomUUID(),
) {
	return previous && sameInput(previous, input)
		? previous.request.request
		: uuid();
}

export function editorReducer(
	state: EditorState,
	event: EditorEvent,
): EditorState {
	if (event.type === "readback") {
		return state.status.kind === "reading" &&
			state.status.commit === event.commit
			? openEditor(event.commit, event.text)
			: state;
	}
	if (state.status.kind === "reading") return state;
	switch (event.type) {
		case "edit": {
			if (state.status.kind === "saving" || event.text === state.text)
				return state;
			const clean = event.text === state.original && state.base !== null;
			return {
				...state,
				text: event.text,
				// A changed draft is a new logical change with a new request ID.
				pending: undefined,
				status: clean
					? { kind: "published", commit: state.base }
					: { kind: "unpublished" },
			};
		}
		case "save":
			return { ...state, pending: event.pending, status: { kind: "saving" } };
		case "saved":
			return {
				...state,
				pending: undefined,
				status: { kind: "reading", commit: event.commit },
			};
		case "needs_resolution":
			return {
				...state,
				pending: undefined,
				status: { kind: "needs_resolution", pending: event.pending },
			};
		case "lost":
			return { ...state, status: { kind: "unconfirmed" } };
		case "conflict":
			return {
				...state,
				pending: undefined,
				status: { kind: "stale", message: event.message },
			};
		case "rejected":
			return {
				...state,
				pending: undefined,
				status: { kind: "rejected", message: event.message },
			};
		case "reload":
			return {
				...state,
				base: event.commit,
				original: event.text,
				pending: undefined,
				status:
					state.text === event.text
						? { kind: "published", commit: event.commit }
						: { kind: "unpublished" },
			};
		case "discard":
			return {
				...state,
				text: state.original,
				pending: undefined,
				status: { kind: "published", commit: state.base },
			};
	}
}
