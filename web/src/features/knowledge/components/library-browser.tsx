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
import { failure } from "../../../utils/report.ts";
import { allPages } from "../api/knowledge-api.ts";
import { shortCommit } from "../model/libraries.ts";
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
				setListing({ commit: at, entries });
			} catch (e) {
				if (!signal.aborted) setError(failure(e));
			}
		})();
		return () => request.abort();
	}, [server, library, path, commit]);
	return { listing, error };
}

function Directory({
	server,
	library,
	path,
	commit,
	open,
}: {
	server: WorkspaceClient;
	library: string;
	path: string;
	commit: string;
	open: OpenView;
}) {
	const [expanded, setExpanded] = useState<ReadonlySet<string>>(new Set());
	const { listing, error } = useListing(server, library, path, commit);
	if (error) return <Problem message={error} />;
	if (!listing) return <p role="status">Loading…</p>;
	return (
		<ul className="knowledge-tree">
			{listing.entries.map((entry) => (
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
								<span aria-hidden="true">
									{expanded.has(entry.path) ? "▾" : "▸"}
								</span>
								{baseName(entry.path)}/
							</button>
							{expanded.has(entry.path) && (
								<Directory
									server={server}
									library={library}
									path={entry.path}
									commit={commit}
									open={open}
								/>
							)}
						</>
					) : (
						<button
							type="button"
							className="knowledge-tree-item quiet"
							onClick={() => open({ name: "file", library, path: entry.path })}
						>
							{baseName(entry.path)}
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
					<Button type="submit" disabled={busy || !query.trim()}>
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

export function LibraryBrowser({
	server,
	library,
	libraries,
	open,
}: {
	server: WorkspaceClient;
	library: string;
	libraries: KnowledgeLibrary[];
	open: OpenView;
}) {
	const current = libraries.find((item) => item.id === library);
	const { listing, error } = useListing(server, library, "", undefined);
	return (
		<KnowledgePane
			trail={[current?.name ?? "Library"]}
			title="Browse and search"
		>
			<div className="knowledge-browse">
				<Card asChild>
					<section className="knowledge-files" aria-label="Files">
						<Select
							id="knowledge-library"
							value={library}
							onValueChange={(id) => open({ name: "browse", library: id })}
							options={libraries.map((item) => ({
								value: item.id,
								label: item.name,
							}))}
						/>
						<p className="knowledge-facts">
							{listing?.commit ? (
								<>
									main @ <Commit id={listing.commit} />
								</>
							) : listing ? (
								"Empty library"
							) : null}
						</p>
						<div className="settings-actions">
							<Button
								type="button"
								onClick={() => open({ name: "new", library, directory: "" })}
							>
								New text
							</Button>
							<Button
								variant="outline"
								type="button"
								onClick={() => open({ name: "import", library })}
							>
								Import
							</Button>
						</div>
						<Problem message={error} />
						{listing?.commit ? (
							<Directory
								server={server}
								library={library}
								path=""
								commit={listing.commit}
								open={open}
							/>
						) : (
							listing &&
							current && (
								<div className="knowledge-clone">
									<p>
										This library is empty. Start with a text file, import a ZIP,
										or clone it with your own Git key.
									</p>
									<div className="knowledge-clone-row">
										<code className="knowledge-clone-url">
											{current.clone_url}
										</code>
										<CopyButton text={current.clone_url} label="Copy" />
									</div>
								</div>
							)
						)}
					</section>
				</Card>
				<Search
					server={server}
					libraries={libraries}
					library={library}
					open={open}
				/>
			</div>
		</KnowledgePane>
	);
}
