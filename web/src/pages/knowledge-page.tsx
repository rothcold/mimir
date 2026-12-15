import { useCallback, useEffect, useState } from "react";
import { workspaceHash } from "../lib/workspace/browser-route.ts";
import {
	ConflictResolver,
	FileEditor,
	FileTree,
	knowledgeHash,
	knowledgeRoute,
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
	const [view, setView] = useState(() =>
		knowledgeRoute(workspaceHash(server.deviceId)),
	);
	useEffect(() => {
		const navigate = () =>
			setView(knowledgeRoute(workspaceHash(server.deviceId)));
		window.addEventListener("hashchange", navigate);
		return () => window.removeEventListener("hashchange", navigate);
	}, [server]);
	const { libraries, pending, error, reload } = useKnowledgeLibraries(server);
	const open = useCallback(
		(next: KnowledgeView) => {
			// Library heads and pending counts change with every publish.
			if (["libraries", "browse", "pending", "new"].includes(next.name))
				reload();
			const hash = knowledgeHash(next);
			// A saved or cancelled creation has no remaining editor to go back to.
			if (
				view.name === "new" &&
				(next.name === "file" || next.name === "browse")
			) {
				location.replace(`#${hash}`);
			} else location.hash = hash;
		},
		[reload, view.name],
	);
	const known = libraries ?? [];
	const file = view.name === "file" || view.name === "new" ? view : undefined;
	const tree = file && (
		<FileTree
			key={`${file.library}:${known.find((item) => item.id === file.library)?.head ?? ""}`}
			server={server}
			library={file.library}
			libraries={known}
			open={open}
			selected={file.name === "file" ? file.path : undefined}
		/>
	);
	const back = view.name !== "libraries" && (
		<nav className="knowledge-back" aria-label="Knowledge">
			{file && (
				<button
					type="button"
					className="quiet knowledge-back-link"
					onClick={() => open({ name: "browse", library: file.library })}
				>
					← File tree
				</button>
			)}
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
						key={knowledgeHash(view)}
						changed={reload}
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
						key={knowledgeHash(view)}
						changed={reload}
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
		<KnowledgeNavigation.Provider value={{ back, tree }}>
			{body}
		</KnowledgeNavigation.Provider>
	);
}
