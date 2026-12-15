import {
	ChevronRight,
	FileText,
	Folder,
	FolderOpen,
	GitBranch,
	Plus,
	Search as SearchIcon,
	Upload,
} from "lucide-react";
import { type FormEvent, useEffect, useState } from "react";
import { Button } from "../../../components/ui/button.tsx";
import { Card } from "../../../components/ui/card.tsx";
import { Input } from "../../../components/ui/input.tsx";
import { Label } from "../../../components/ui/label.tsx";
import { Select } from "../../../components/ui/select.tsx";
import { NoiseError } from "../../../lib/noise/noise-link.ts";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type {
	KnowledgeEntry,
	KnowledgeHit,
	KnowledgeLibrary,
} from "../../../lib/workspace/knowledge.ts";
import { readThrough } from "../../../lib/workspace/offline.ts";
import { failure } from "../../../utils/report.ts";
import { allPages } from "../api/knowledge-api.ts";
import { shortCommit } from "../model/libraries.ts";
import { CloneAddress, LibraryFacts } from "./library-list.tsx";
import { baseName } from "../model/paths.ts";
import {
	Commit,
	CopyButton,
	KnowledgePane,
	LibraryBadge,
	type OpenView,
	Problem,
} from "./knowledge-pane.tsx";

type Listing = {
	commit: string | null;
	entries: KnowledgeEntry[];
};

function useListing(
	server: WorkspaceClient,
	library: string,
	path: string,
	commit: string | undefined,
) {
	const [listing, setListing] = useState<Listing>();
	const [error, setError] = useState("");
	useEffect(() => {
		const request = new AbortController();
		const { signal } = request;
		void (async () => {
			try {
				const result = await readThrough<Listing>(
					server,
					`tree:${library}:${path}`,
					async () => {
						let at: string | null = null;
						const entries = await allPages(async (after) => {
							const result = await server.knowledge(
								"knowledge_list",
								{
									library,
									path,
									...(commit && { commit }),
									...(after && { after }),
								},
								signal,
							);
							at = result.commit;
							return result.page;
						});
						return { commit: at, entries };
					},
				);
				if (signal.aborted) return;
				setError("");
				setListing(result);
			} catch (e) {
				if (!signal.aborted) setError(failure(e));
			}
		})();
		return () => request.abort();
	}, [server, library, path, commit]);
	return { listing, error };
}

type DirectoryProps = {
	server: WorkspaceClient;
	library: string;
	commit: string;
	open: OpenView;
	selected?: string;
};

function Subdirectory({ path, ...props }: DirectoryProps & { path: string }) {
	const { listing, error } = useListing(
		props.server,
		props.library,
		path,
		props.commit,
	);
	if (error) return <Problem message={error} />;
	if (!listing) return <p role="status">Loading…</p>;
	return <Directory {...props} entries={listing.entries} />;
}

function Directory({
	entries,
	...props
}: DirectoryProps & { entries: KnowledgeEntry[] }) {
	const { selected, open, library } = props;
	const [expanded, setExpanded] = useState<ReadonlySet<string>>(
		() => new Set(),
	);
	// Back, Forward and search can select a file inside a closed folder.
	useEffect(() => {
		if (!selected) return;
		const folder = entries.find(
			(entry) =>
				entry.kind === "directory" && selected.startsWith(`${entry.path}/`),
		);
		if (folder)
			setExpanded((old) =>
				old.has(folder.path) ? old : new Set(old).add(folder.path),
			);
	}, [entries, selected]);
	return (
		<ul className="knowledge-tree">
			{entries.map((entry) => (
				<li key={entry.path}>
					{entry.kind === "directory" ? (
						<>
							<button
								type="button"
								className="knowledge-tree-item quiet"
								aria-expanded={expanded.has(entry.path)}
								onClick={() =>
									setExpanded((old) => {
										const next = new Set(old);
										if (next.has(entry.path)) next.delete(entry.path);
										else next.add(entry.path);
										return next;
									})
								}
							>
								<ChevronRight size={14} aria-hidden="true" />
								{expanded.has(entry.path) ? (
									<FolderOpen size={16} aria-hidden="true" />
								) : (
									<Folder size={16} aria-hidden="true" />
								)}
								<span>{baseName(entry.path)}/</span>
							</button>
							{expanded.has(entry.path) && (
								<Subdirectory {...props} path={entry.path} />
							)}
						</>
					) : (
						<button
							type="button"
							className="knowledge-tree-item quiet"
							aria-current={selected === entry.path ? "page" : undefined}
							onClick={() => open({ name: "file", library, path: entry.path })}
						>
							<FileText size={16} aria-hidden="true" />
							<span>{baseName(entry.path)}</span>
						</button>
					)}
				</li>
			))}
		</ul>
	);
}

function Search({
	server,
	libraries,
	library,
	open,
}: {
	server: WorkspaceClient;
	libraries: KnowledgeLibrary[];
	library: string;
	open: OpenView;
}) {
	const [query, setQuery] = useState("");
	const [scope, setScope] = useState(library);
	const [hits, setHits] = useState<KnowledgeHit[]>();
	const [next, setNext] = useState<string | null>(null);
	const [searched, setSearched] = useState<{ query: string; scope: string }>();
	const [error, setError] = useState("");
	const [busy, setBusy] = useState(false);
	async function load(after?: string) {
		const words = (after ? searched?.query : query)?.trim() ?? "";
		const where = after ? searched?.scope : scope;
		if (!words) return;
		setBusy(true);
		setError("");
		try {
			const { page } = await server.knowledge("knowledge_search", {
				query: words,
				...(where && where !== "all" && { library: where }),
				...(after && { after }),
			});
			setHits((old) => (after ? [...(old ?? []), ...page.items] : page.items));
			setNext(page.next);
			if (!after) setSearched({ query: words, scope: where ?? "all" });
		} catch (e) {
			setError(
				e instanceof NoiseError && e.code === "rate_limited"
					? "Too many searches. Wait a moment and try again."
					: e instanceof NoiseError && e.code === "limit"
						? "The search took too long. Use more specific words."
						: failure(e),
			);
		} finally {
			setBusy(false);
		}
	}
	const name = (id: string) =>
		libraries.find((library) => library.id === id)?.name ?? "Library";
	const commits = new Map((hits ?? []).map((hit) => [hit.library, hit.commit]));
	return (
		<Card asChild>
			<section className="knowledge-search" aria-label="Search">
				<form
					method="post"
					className="knowledge-search-form"
					onSubmit={(event: FormEvent) => {
						event.preventDefault();
						void load();
					}}
				>
					<Label htmlFor="knowledge-query" className="sr-only">
						Search words
					</Label>
					<Input
						id="knowledge-query"
						type="search"
						value={query}
						placeholder="Search file names and text"
						onChange={(event) => setQuery(event.target.value)}
					/>
					<Select
						id="knowledge-scope"
						value={scope}
						onValueChange={setScope}
						options={[
							{ value: "all", label: "All libraries" },
							...libraries.map((library) => ({
								value: library.id,
								label: library.name,
							})),
						]}
					/>
					<Button
						type="submit"
						disabled={server.offline || busy || !query.trim()}
					>
						<SearchIcon size={16} aria-hidden="true" />
						Search
					</Button>
				</form>
				<Problem message={error} />
				{hits && (
					<p className="eyebrow" role="status">
						{hits.length}
						{next ? "+" : ""} results
						{[...commits].map(
							([id, commit]) => ` · ${name(id)} @ ${shortCommit(commit)}`,
						)}
					</p>
				)}
				{hits?.length === 0 && (
					<p className="hint">
						No file name or text matches “{searched?.query}”.
					</p>
				)}
				{hits && hits.length > 0 && (
					<ul className="items knowledge-hits">
						{hits.map((hit) => (
							<li key={`${hit.library}:${hit.path}:${hit.line ?? "path"}`}>
								<button
									type="button"
									className="knowledge-hit quiet"
									onClick={() =>
										open({ name: "file", library: hit.library, path: hit.path })
									}
								>
									<span className="knowledge-hit-head">
										<code className="knowledge-path">{hit.path}</code>
										<LibraryBadge
											library={libraries.find((l) => l.id === hit.library)}
										/>
										<small className="knowledge-note">
											{hit.line == null ? "Path match" : `L${hit.line}`} ·{" "}
											<Commit id={hit.commit} />
										</small>
									</span>
									{hit.snippet && <span>{hit.snippet}</span>}
								</button>
							</li>
						))}
					</ul>
				)}
				{next && (
					<Button
						variant="outline"
						type="button"
						disabled={busy}
						onClick={() => void load(next)}
					>
						More results
					</Button>
				)}
			</section>
		</Card>
	);
}

type BrowserProps = {
	server: WorkspaceClient;
	library: string;
	libraries: KnowledgeLibrary[];
	open: OpenView;
};

export function FileTree({
	server,
	library,
	libraries,
	open,
	selected,
}: BrowserProps & { selected?: string }) {
	const current = libraries.find((item) => item.id === library);
	const { listing, error } = useListing(server, library, "", undefined);
	return (
		<Card asChild>
			<section className="knowledge-files" aria-label="Files">
				<div className="knowledge-pages-head">
					<h2 className="knowledge-subhead">Pages</h2>
					{listing?.commit && (
						<span className="knowledge-version">
							<GitBranch size={14} aria-hidden="true" />
							main <Commit id={listing.commit} />
						</span>
					)}
				</div>
				<Select
					id="knowledge-library"
					value={library}
					onValueChange={(id) => open({ name: "browse", library: id })}
					options={libraries.map((item) => ({
						value: item.id,
						label: item.name,
					}))}
				/>
				<div className="knowledge-page-tools">
					<Button
						type="button"
						onClick={() => open({ name: "new", library, directory: "" })}
					>
						<Plus size={16} aria-hidden="true" />
						New text
					</Button>
					<Button
						variant="outline"
						type="button"
						disabled={server.offline}
						onClick={() => open({ name: "import", library })}
					>
						<Upload size={15} aria-hidden="true" />
						Import
					</Button>
				</div>
				<Problem message={error} />
				{!listing && !error && <p role="status">Loading…</p>}
				{listing?.commit ? (
					<Directory
						server={server}
						library={library}
						entries={listing.entries}
						commit={listing.commit}
						selected={selected}
						open={open}
					/>
				) : (
					listing &&
					current && (
						<div className="knowledge-clone">
							<p>
								This library is empty. Start with a text file, import a ZIP, or
								clone it with your own Git key.
							</p>
							<div className="knowledge-clone-row">
								<code className="knowledge-clone-url">{current.clone_url}</code>
								<CopyButton text={current.clone_url} label="Copy" />
							</div>
						</div>
					)
				)}
			</section>
		</Card>
	);
}

export function LibraryBrowser(props: BrowserProps) {
	const current = props.libraries.find((item) => item.id === props.library);
	return (
		<KnowledgePane
			trail={[]}
			title={current?.name ?? "Library"}
			meta={current && <LibraryFacts library={current} />}
		>
			<Search {...props} />
			{current?.head && <CloneAddress library={current} />}
		</KnowledgePane>
	);
}
