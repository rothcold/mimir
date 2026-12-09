import { useCallback, useState } from "react";
import {
	ConflictResolver,
	FileEditor,
	ImportPreview,
	KnowledgeNavigation,
	type KnowledgeView,
	LibraryBrowser,
	LibraryList,
	PendingList,
	ProposalReview,
	useKnowledgeLibraries,
} from "../features/knowledge/index.ts";
import type { WorkspaceClient } from "../lib/workspace/client.ts";

export function KnowledgePage({ server }: { server: WorkspaceClient }) {
	const [view, setView] = useState<KnowledgeView>({ name: "libraries" });
	const { libraries, pending, error, reload } = useKnowledgeLibraries(server);
	const open = useCallback(
		(next: KnowledgeView) => {
			// Library heads and pending counts change with every publish.
			if (["libraries", "browse", "pending", "new"].includes(next.name))
				reload();
			setView(next);
		},
		[reload],
	);
	const known = libraries ?? [];
	const back = view.name !== "libraries" && (
		<nav className="knowledge-back" aria-label="Knowledge">
			<button
				type="button"
				className="quiet knowledge-back-link"
				onClick={() => open({ name: "libraries" })}
			>
				← All libraries
			</button>
			<button
				type="button"
				className="quiet knowledge-back-link"
				onClick={() => open({ name: "pending" })}
			>
				Pending{pending?.length ? ` (${pending.length})` : ""}
			</button>
		</nav>
	);
	const body = (() => {
		switch (view.name) {
			case "libraries":
				return (
					<LibraryList
						libraries={libraries}
						pending={pending}
						error={error}
						open={open}
					/>
				);
			case "browse":
				return (
					<LibraryBrowser
						key={view.library}
						server={server}
						library={view.library}
						libraries={known}
						open={open}
					/>
				);
			case "file":
				return (
					<FileEditor
						key={`${view.library}:${view.path}`}
						server={server}
						library={view.library}
						libraries={known}
						path={view.path}
						open={open}
					/>
				);
			case "new":
				return libraries ? (
					<FileEditor
						key={`${view.library}:new:${view.directory}`}
						server={server}
						library={view.library}
						libraries={known}
						directory={view.directory}
						open={open}
					/>
				) : null;
			case "import":
				return (
					<ImportPreview
						key={view.library}
						server={server}
						library={view.library}
						libraries={known}
						open={open}
					/>
				);
			case "pending":
				return (
					<PendingList
						pending={pending}
						libraries={known}
						error={error}
						open={open}
					/>
				);
			case "proposal":
				return (
					<ProposalReview
						key={view.id}
						server={server}
						id={view.id}
						libraries={known}
						open={open}
						changed={reload}
					/>
				);
			case "conflict":
				return (
					<ConflictResolver
						key={view.id}
						server={server}
						id={view.id}
						libraries={known}
						open={open}
						changed={reload}
					/>
				);
		}
	})();
	return (
		<KnowledgeNavigation.Provider value={back}>
			{body}
		</KnowledgeNavigation.Provider>
	);
}
