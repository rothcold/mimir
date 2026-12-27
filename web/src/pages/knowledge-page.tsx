import {
	BookOpen,
	ChevronRight,
	FolderTree,
	GitPullRequest,
} from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { Button } from "../components/ui/button.tsx";
import { workspaceHash } from "../lib/workspace/browser-route.ts";
import {
	ConflictResolver,
	FileEditor,
	FileTree,
	knowledgeHash,
	knowledgeRoute,
	ImportPreview,
	type KnowledgeView,
	LibraryBrowser,
	LibraryList,
	PendingList,
	ProposalReview,
	useKnowledgeLibraries,
} from "../features/knowledge/index.ts";
import type { WorkspaceClient } from "../lib/workspace/client.ts";

export function KnowledgePage({
	server,
	agentLabels,
}: {
	server: WorkspaceClient;
	agentLabels?: ReadonlyMap<string, string>;
}) {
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
	const directory =
		view.name === "file" || view.name === "new" || view.name === "browse"
			? view
			: undefined;
	const library = known.find((item) => item.id === directory?.library);
	const back = view.name !== "libraries" && (
		<nav className="knowledge-back" aria-label="Knowledge">
			<Button
				type="button"
				variant="ghost"
				aria-label="← All libraries"
				onClick={() => open({ name: "libraries" })}
			>
				<BookOpen size={17} aria-hidden="true" />
				All libraries
			</Button>
			{directory && directory.name !== "browse" && (
				<>
					<ChevronRight size={14} aria-hidden="true" />
					<Button
						type="button"
						variant="ghost"
						aria-label="← File tree"
						onClick={() => open({ name: "browse", library: directory.library })}
					>
						<FolderTree size={16} aria-hidden="true" />
						File tree
					</Button>
				</>
			)}
			{view.name !== "pending" && (
				<Button
					type="button"
					className="knowledge-pending-link"
					variant="ghost"
					onClick={() => open({ name: "pending" })}
				>
					<GitPullRequest size={16} aria-hidden="true" />
					Pending{pending?.length ? ` (${pending.length})` : ""}
				</Button>
			)}
		</nav>
	);
	const body = (() => {
		switch (view.name) {
			case "libraries":
				return (
					<LibraryList
						agentLabels={agentLabels}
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
		<div
			className={`pane knowledge-workspace${directory ? " knowledge-split" : ""}`}
			data-view={view.name}
		>
			{directory && (
				<aside className="knowledge-sidebar">
					<FileTree
						key={`${directory.library}:${library?.head ?? ""}`}
						server={server}
						library={directory.library}
						libraries={known}
						open={open}
						selected={directory.name === "file" ? directory.path : undefined}
					/>
				</aside>
			)}
			{back}
			{body}
		</div>
	);
}
