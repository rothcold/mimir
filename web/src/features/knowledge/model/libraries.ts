import type {
	KnowledgeLibrary,
	KnowledgeOrigin,
	KnowledgeRule,
} from "../../../lib/workspace/knowledge.ts";

/** The global library, the Agent library bound to the current connection, and the others. */
export function groupLibraries(libraries: KnowledgeLibrary[]) {
	return {
		global: libraries.find((library) => library.kind === "global"),
		bound: libraries.find(
			(library) => library.kind === "agent" && library.bound,
		),
		unbound: libraries.filter(
			(library) => library.kind === "agent" && !library.bound,
		),
	};
}

export const shortCommit = (commit: string | null | undefined) =>
	commit ? commit.slice(0, 7) : "";

export function originLabel(origin: KnowledgeOrigin) {
	if (origin.kind === "user") return "You";
	return origin.name ?? "Agent";
}

export const ruleLabels: Record<KnowledgeRule, string> = {
	binary: "Binary file",
	encoding: "Not UTF-8 text",
	mode: "Executable mode",
	symlink: "Symbolic link",
	submodule: "Submodule",
	path: "Unsupported path",
	case_collision: "Name differs only by letter case",
	collision: "Path already exists",
	too_large: "Too large",
	empty_directory: "Empty folders cannot be stored",
	unresolved_link: "Link target not found",
};

export const formatTime = (seconds: number | null | undefined) =>
	seconds == null ? "" : new Date(seconds * 1000).toLocaleString();
export const formatDate = (seconds: number | null | undefined) =>
	seconds == null ? "" : new Date(seconds * 1000).toLocaleDateString();
