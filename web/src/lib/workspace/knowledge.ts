import type { Attachment } from "../noise/noise-link.ts";

// Mirrors the knowledge types in server/noise-protocol/src/v1.rs (official Hosted only).
export const knowledgeCapability = "knowledge_base_v1";

export type KnowledgePage<T> = { items: T[]; next: string | null };
export type KnowledgeLibrary = {
	id: string;
	kind: "global" | "agent";
	name: string;
	bound: boolean;
	head: string | null;
	updated_at: number | null;
	clone_url: string;
};
export type KnowledgeEntry = {
	path: string;
	kind: "file" | "directory";
	size: number | null;
};
export type KnowledgeReference = { id: string; attachment: Attachment | null };
export type KnowledgeFile = {
	library: string;
	path: string;
	commit: string;
	size: number;
	text: string | null;
	download: string | null;
	references: KnowledgeReference[] | null;
};
export type KnowledgeHit = {
	library: string;
	path: string;
	commit: string;
	line: number | null;
	snippet: string | null;
};
export type KnowledgeOrigin = { kind: "user" | "agent"; name: string | null };
export type KnowledgeCommit = {
	id: string;
	parents: string[];
	author: string;
	pusher: KnowledgeOrigin | null;
	message: string;
	committed_at: number;
};
export type KnowledgeChange = {
	path: string;
	change: "added" | "modified" | "deleted" | "renamed";
	previous: string | null;
};
export type KnowledgeLines = { start: number; count: number };
export type KnowledgeLine = {
	kind: "context" | "added" | "removed";
	text: string;
};
export type KnowledgeHunk = {
	base: KnowledgeLines;
	head: KnowledgeLines;
	lines: KnowledgeLine[];
};
export type KnowledgeRule =
	| "binary"
	| "encoding"
	| "mode"
	| "symlink"
	| "submodule"
	| "path"
	| "case_collision"
	| "collision"
	| "too_large"
	| "empty_directory"
	| "unresolved_link";
export type KnowledgeImportEntry = {
	path: string;
	action: "add" | "skip";
	rule: KnowledgeRule | null;
};
export type KnowledgePendingItem = {
	id: string;
	library: string;
	kind: "proposal" | "conflict";
	state: "open" | "draft" | "baseline_changed";
	origin: KnowledgeOrigin;
	paths: number;
	created_at: number;
};
export type KnowledgeProposal = {
	id: string;
	library: string;
	origin: KnowledgeOrigin;
	proposal: string;
	/** "" while the library has no formal commit; `result` is then the candidate. */
	current: string;
	result: string | null;
	baseline_changed: boolean;
	created_at: number;
};
export type KnowledgeConflictKind =
	| "content"
	| "delete_modify"
	| "modify_delete"
	| "add_add";
export type KnowledgeConflictPath = {
	path: string;
	kind: KnowledgeConflictKind;
	resolved: boolean;
};
export type KnowledgeConflict = {
	id: string;
	library: string;
	base: string;
	current: string;
	candidate: string;
	files: KnowledgeConflictPath[];
};
export type KnowledgeConflictRegion = {
	base: KnowledgeLines;
	current: KnowledgeLines;
	candidate: KnowledgeLines;
};
export type KnowledgeRegionChoice = "current" | "candidate";
export type KnowledgeDraft =
	| { type: "current" }
	| { type: "candidate" }
	| { type: "delete" }
	| {
			type: "content";
			size: number;
			text: string | null;
			download: string | null;
	  }
	| {
			/** Region choices and the file text the server built from them. */
			type: "regions";
			choices: KnowledgeRegionChoice[];
			size: number;
			text: string | null;
			download: string | null;
	  };
export type KnowledgeConflictFile = {
	id: string;
	path: string;
	kind: KnowledgeConflictKind;
	/** The formal commit these regions were computed against. */
	current: string;
	regions: KnowledgeConflictRegion[];
	draft: KnowledgeDraft | null;
};
/** An unpublished merge commit (parents `current` and `candidate`) built from the draft. */
export type KnowledgeConflictPreview = {
	id: string;
	library: string;
	current: string;
	candidate: string;
	preview: string;
};
export type KnowledgeKey = {
	id: string;
	algorithm: string;
	fingerprint: string;
	comment: string;
	added_at: number;
};
export type KnowledgeHostKey = { algorithm: string; fingerprint: string };
export type KnowledgeKeyState = "none" | "waiting" | "registered" | "failed";
export type KnowledgeAgent = {
	generation: string;
	access: boolean;
	library: string | null;
	key: KnowledgeKeyState;
	updated_at: number | null;
};
export type KnowledgeContent =
	| { type: "inline"; text: string }
	| { type: "staged"; upload: string };
export type KnowledgeEdit =
	| { op: "write"; path: string; content: KnowledgeContent }
	| { op: "delete"; path: string }
	| { op: "move"; from: string; to: string };
export type KnowledgeResolution =
	| { type: "current" }
	| { type: "candidate" }
	| { type: "delete" }
	| { type: "content"; content: KnowledgeContent }
	/** One choice per conflict region, in order; the server merges everything else. */
	| { type: "regions"; choices: KnowledgeRegionChoice[] };
export type KnowledgePairChoice =
	| { type: "new" }
	| { type: "existing"; id: string; replace: boolean };
export type KnowledgePublished =
	| { type: "knowledge_saved"; library: string; commit: string }
	| { type: "knowledge_needs_resolution"; library: string; pending: string }
	| { type: "ok" };
export type KnowledgeImportPreview = {
	preview: string;
	library: string;
	base: string | null;
	files: number;
	skipped: number;
	page: KnowledgePage<KnowledgeImportEntry>;
};
export type KnowledgeSaveRequest = {
	request: string;
	library: string;
	base?: string;
	changes: KnowledgeEdit[];
};

type Cursor = { after?: string };
/** Request fields, accepted outcome types and result for each knowledge operation. */
export type KnowledgeCommands = {
	knowledge_libraries: [
		object,
		"knowledge_libraries",
		{ libraries: KnowledgeLibrary[] },
	];
	knowledge_list: [
		{ library: string; path: string; commit?: string } & Cursor,
		"knowledge_entries",
		{
			library: string;
			commit: string | null;
			path: string;
			page: KnowledgePage<KnowledgeEntry>;
		},
	];
	knowledge_read: [
		{ library: string; path: string; commit?: string },
		"knowledge_file",
		KnowledgeFile,
	];
	knowledge_search: [
		{ library?: string; query: string } & Cursor,
		"knowledge_search",
		{ page: KnowledgePage<KnowledgeHit> },
	];
	knowledge_log: [
		{ library: string; path?: string } & Cursor,
		"knowledge_log",
		{ library: string; page: KnowledgePage<KnowledgeCommit> },
	];
	// A `base` of "" means the empty tree (a library without a formal commit).
	knowledge_changes: [
		{ library: string; base: string; head: string } & Cursor,
		"knowledge_changes",
		{
			library: string;
			base: string;
			head: string;
			page: KnowledgePage<KnowledgeChange>;
		},
	];
	knowledge_diff: [
		{ library: string; base: string; head: string; path: string },
		"knowledge_diff",
		{
			library: string;
			base: string;
			head: string;
			path: string;
			hunks: KnowledgeHunk[];
		},
	];
	knowledge_save: [
		KnowledgeSaveRequest,
		"knowledge_saved" | "knowledge_needs_resolution",
		KnowledgePublished,
	];
	knowledge_import_preview: [
		{ library: string; upload: string },
		"knowledge_import_preview",
		KnowledgeImportPreview,
	];
	knowledge_import_entries: [
		{ preview: string } & Cursor,
		"knowledge_import_entries",
		{ preview: string; page: KnowledgePage<KnowledgeImportEntry> },
	];
	knowledge_import_confirm: [
		{ request: string; preview: string },
		"knowledge_saved",
		KnowledgePublished,
	];
	knowledge_import_cancel: [{ preview: string }, "ok", object];
	knowledge_pending: [
		{ library?: string } & Cursor,
		"knowledge_pending",
		{ page: KnowledgePage<KnowledgePendingItem> },
	];
	knowledge_proposal: [{ id: string }, "knowledge_proposal", KnowledgeProposal];
	knowledge_decide_proposal: [
		{
			request: string;
			id: string;
			proposal: string;
			current: string;
			decision: "approve" | "reject";
		},
		"knowledge_saved" | "knowledge_needs_resolution" | "ok",
		KnowledgePublished,
	];
	knowledge_conflict: [{ id: string }, "knowledge_conflict", KnowledgeConflict];
	knowledge_conflict_file: [
		{ id: string; path: string },
		"knowledge_conflict_file",
		KnowledgeConflictFile,
	];
	knowledge_resolve_file: [
		{
			id: string;
			path: string;
			current: string;
			resolution: KnowledgeResolution;
		},
		"ok",
		object,
	];
	knowledge_conflict_preview: [
		{ id: string },
		"knowledge_conflict_preview",
		KnowledgeConflictPreview,
	];
	knowledge_publish_resolution: [
		{ request: string; id: string; current: string; preview: string },
		"knowledge_saved" | "knowledge_needs_resolution" | "ok",
		KnowledgePublished,
	];
	knowledge_dismiss: [{ id: string }, "ok", object];
	knowledge_keys: [
		object,
		"knowledge_keys",
		{ keys: KnowledgeKey[]; host_keys: KnowledgeHostKey[] },
	];
	knowledge_add_key: [
		{ request: string; public_key: string },
		"knowledge_key_added",
		{ key: KnowledgeKey },
	];
	knowledge_remove_key: [{ id: string }, "ok", object];
	knowledge_pair_libraries: [
		{ user_code: string },
		"knowledge_pair_libraries",
		{ user_code: string; libraries: KnowledgeLibrary[] },
	];
	knowledge_agent: [object, "knowledge_agent", KnowledgeAgent];
	knowledge_set_agent_access: [
		{ generation: string; enabled: boolean },
		"ok",
		object,
	];
	knowledge_regenerate_agent_key: [{ generation: string }, "ok", object];
};

// Phase C results are not fixed by the contract beyond these outcome types.
const published = ["knowledge_saved", "knowledge_needs_resolution", "ok"];
export const knowledgeOutcomes: {
	[K in keyof KnowledgeCommands]: readonly string[];
} = {
	knowledge_libraries: ["knowledge_libraries"],
	knowledge_list: ["knowledge_entries"],
	knowledge_read: ["knowledge_file"],
	knowledge_search: ["knowledge_search"],
	knowledge_log: ["knowledge_log"],
	knowledge_changes: ["knowledge_changes"],
	knowledge_diff: ["knowledge_diff"],
	knowledge_save: ["knowledge_saved", "knowledge_needs_resolution"],
	knowledge_import_preview: ["knowledge_import_preview"],
	knowledge_import_entries: ["knowledge_import_entries"],
	knowledge_import_confirm: ["knowledge_saved"],
	knowledge_import_cancel: ["ok"],
	knowledge_pending: ["knowledge_pending"],
	knowledge_proposal: ["knowledge_proposal"],
	knowledge_decide_proposal: published,
	knowledge_conflict: ["knowledge_conflict"],
	knowledge_conflict_file: ["knowledge_conflict_file"],
	knowledge_resolve_file: ["ok"],
	knowledge_conflict_preview: ["knowledge_conflict_preview"],
	knowledge_publish_resolution: published,
	knowledge_dismiss: ["ok"],
	knowledge_keys: ["knowledge_keys"],
	knowledge_add_key: ["knowledge_key_added"],
	knowledge_remove_key: ["ok"],
	knowledge_pair_libraries: ["knowledge_pair_libraries"],
	knowledge_agent: ["knowledge_agent"],
	knowledge_set_agent_access: ["ok"],
	knowledge_regenerate_agent_key: ["ok"],
};
export const knowledgeReads = new Set<keyof KnowledgeCommands>([
	"knowledge_libraries",
	"knowledge_list",
	"knowledge_read",
	"knowledge_search",
	"knowledge_log",
	"knowledge_changes",
	"knowledge_diff",
	"knowledge_import_entries",
	"knowledge_pending",
	"knowledge_proposal",
	"knowledge_conflict",
	"knowledge_conflict_file",
	"knowledge_conflict_preview",
	"knowledge_keys",
	"knowledge_pair_libraries",
	"knowledge_agent",
]);
