import { useCallback, useEffect, useState } from "react";
import { Button } from "../../../components/ui/button.tsx";
import { Card } from "../../../components/ui/card.tsx";
import { Label } from "../../../components/ui/label.tsx";
import { NoiseError } from "../../../lib/noise/noise-link.ts";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type {
	KnowledgeChange,
	KnowledgeConflict,
	KnowledgeConflictFile,
	KnowledgeConflictKind,
	KnowledgeConflictPreview,
	KnowledgeDraft,
	KnowledgeHunk,
	KnowledgeLibrary,
	KnowledgeRegionChoice,
	KnowledgeResolution,
} from "../../../lib/workspace/knowledge.ts";
import { failure } from "../../../utils/report.ts";
import {
	allPages,
	fileText,
	readText,
	resolutionContent,
} from "../api/knowledge-api.ts";
import { regionText } from "../model/conflict-merge.ts";
import { requestId, settleRequest } from "../model/draft-store.ts";
import { shortCommit } from "../model/libraries.ts";
import {
	Commit,
	DiffLines,
	KnowledgePane,
	LibraryBadge,
	type OpenView,
	Problem,
	StateBadge,
} from "./knowledge-pane.tsx";

const kindLabels: Record<KnowledgeConflictKind, string> = {
	content: "Both changed the same lines",
	delete_modify: "Deleted on main, modified in this change",
	modify_delete: "Modified on main, deleted in this change",
	add_add: "Both added a file with this name",
};

/** The three versions of one path; `null` where that side has no file. */
type Sides = {
	base: string | null;
	current: string | null;
	candidate: string | null;
};

async function sideText(
	server: WorkspaceClient,
	library: string,
	path: string,
	commit: string,
	signal: AbortSignal,
) {
	try {
		return (await readText(server, library, path, commit, signal)).text;
	} catch (error) {
		if (error instanceof NoiseError && error.code === "missing") return null;
		throw error;
	}
}

async function loadSides(
	server: WorkspaceClient,
	conflict: KnowledgeConflict,
	file: KnowledgeConflictFile,
	signal: AbortSignal,
): Promise<Sides> {
	const read = (commit: string) =>
		sideText(server, conflict.library, file.path, commit, signal);
	return {
		base: await read(conflict.base),
		// The regions were computed against this formal commit.
		current: await read(file.current),
		candidate: await read(conflict.candidate),
	};
}

/** The file text the server stored for a regions or hand-edited draft. */
async function draftText(
	server: WorkspaceClient,
	draft: KnowledgeDraft | null,
	signal: AbortSignal,
) {
	if (draft?.type === "content" || draft?.type === "regions")
		return fileText(server, draft, signal);
	return undefined;
}

function FileResolution({
	server,
	conflict,
	path,
	saved,
	stale,
}: {
	server: WorkspaceClient;
	conflict: KnowledgeConflict;
	path: string;
	saved: () => void;
	/** main moved after this file was shown; the server saved nothing. */
	stale: () => void;
}) {
	const [file, setFile] = useState<KnowledgeConflictFile>();
	const [sides, setSides] = useState<Sides>();
	const [choices, setChoices] = useState<(KnowledgeRegionChoice | undefined)[]>(
		[],
	);
	const [manual, setManual] = useState<string>();
	const [version, setVersion] = useState(0);
	const [error, setError] = useState("");
	const [busy, setBusy] = useState(false);
	useEffect(() => {
		// Reload after each resolution so that the server's draft text is shown.
		void version;
		const request = new AbortController();
		const { signal } = request;
		void (async () => {
			try {
				const next = await server.knowledge(
					"knowledge_conflict_file",
					{ id: conflict.id, path },
					signal,
				);
				const texts = await loadSides(server, conflict, next, signal);
				const text = await draftText(server, next.draft, signal);
				setFile(next);
				setSides(texts);
				setChoices(
					next.draft?.type === "regions" &&
						next.draft.choices.length === next.regions.length
						? next.draft.choices
						: next.regions.map(() => undefined),
				);
				if (text !== undefined) setManual(text);
			} catch (e) {
				if (!signal.aborted) setError(failure(e));
			}
		})();
		return () => request.abort();
	}, [server, conflict, path, version]);
	if (error) return <Problem message={error} />;
	if (!file || !sides) return <p role="status">Loading {path}…</p>;
	// Choices apply only to the regions of the formal commit shown.
	const resolve = async (resolution: () => Promise<KnowledgeResolution>) => {
		setBusy(true);
		setError("");
		try {
			await server.knowledge("knowledge_resolve_file", {
				id: conflict.id,
				path,
				current: file.current,
				resolution: await resolution(),
			});
			setVersion((old) => old + 1);
			saved();
		} catch (e) {
			if (e instanceof NoiseError && e.code === "conflict") {
				setVersion((old) => old + 1);
				stale();
			} else setError(failure(e));
		} finally {
			setBusy(false);
		}
	};
	const saveText = (text: string) =>
		resolve(async () => ({
			type: "content",
			content: await resolutionContent(
				server,
				conflict.library,
				conflict.id,
				path,
				file.current,
				text,
			),
		}));
	const chosen = choices.every((choice) => choice !== undefined)
		? (choices as KnowledgeRegionChoice[])
		: undefined;
	const draftLabel = file.draft
		? {
				current: "Resolved: current published version",
				candidate: "Resolved: this change",
				delete: "Resolved: delete the file",
				content: "Resolved: edited by hand",
				regions: "Resolved: chosen regions",
			}[file.draft.type]
		: undefined;
	return (
		<section className="knowledge-conflict-file" aria-label={path}>
			<div className="knowledge-file-head">
				<code className="knowledge-path">{path}</code>
				<StateBadge tone={file.draft ? "success" : "warning"}>
					{draftLabel ?? kindLabels[file.kind]}
				</StateBadge>
			</div>
			{file.kind === "delete_modify" || file.kind === "modify_delete" ? (
				<div className="knowledge-choice">
					<p>
						<code>{path}</code> was{" "}
						{file.kind === "delete_modify"
							? "deleted on main and modified in this change."
							: "modified on main and deleted in this change."}
					</p>
					<div className="settings-actions">
						<Button
							variant="outline"
							type="button"
							disabled={busy}
							onClick={() => void resolve(async () => ({ type: "delete" }))}
						>
							Keep deletion
						</Button>
						<Button
							type="button"
							disabled={busy}
							onClick={() =>
								void resolve(async () => ({
									type: file.kind === "delete_modify" ? "candidate" : "current",
								}))
							}
						>
							Keep modified file
						</Button>
					</div>
				</div>
			) : (
				<>
					{file.regions.map((region, index) => (
						<Card asChild key={`${region.base.start}:${region.current.start}`}>
							<div className="knowledge-region">
								<p className="eyebrow">
									Conflict {index + 1} of {file.regions.length} ·{" "}
									{region.current.count > 1
										? `lines ${region.current.start}–${region.current.start + region.current.count - 1}`
										: `line ${region.current.start}`}
								</p>
								<div className="knowledge-sides">
									{(
										[
											["Base", conflict.base, sides.base, region.base],
											[
												"Current published",
												file.current,
												sides.current,
												region.current,
											],
											[
												"This change",
												conflict.candidate,
												sides.candidate,
												region.candidate,
											],
										] as const
									).map(([label, commit, text, range]) => (
										<div key={label}>
											<p className="eyebrow">
												{label} · {shortCommit(commit)}
											</p>
											<pre className="knowledge-side">
												{text === null ? "(no file)" : regionText(text, range)}
											</pre>
										</div>
									))}
								</div>
								<div className="settings-actions">
									{(["current", "candidate"] as const).map((side) => (
										<Button
											key={side}
											variant={choices[index] === side ? "default" : "outline"}
											type="button"
											aria-pressed={choices[index] === side}
											onClick={() =>
												setChoices((old) =>
													old.map((choice, at) =>
														at === index ? side : choice,
													),
												)
											}
										>
											{side === "current"
												? "Use current published"
												: "Use this change"}
										</Button>
									))}
								</div>
							</div>
						</Card>
					))}
					{file.regions.length > 0 && (
						<p className="hint">
							The server applies your choices and keeps every change outside the
							conflicts from both sides.
						</p>
					)}
					<div className="settings-actions">
						<Button
							variant="outline"
							type="button"
							disabled={busy || sides.current === null}
							onClick={() => void resolve(async () => ({ type: "current" }))}
						>
							Whole file: current published
						</Button>
						<Button
							variant="outline"
							type="button"
							disabled={busy || sides.candidate === null}
							onClick={() => void resolve(async () => ({ type: "candidate" }))}
						>
							Whole file: this change
						</Button>
						{file.regions.length > 0 && (
							<Button
								type="button"
								disabled={busy || !chosen}
								onClick={() =>
									chosen &&
									void resolve(async () => ({
										type: "regions",
										choices: chosen,
									}))
								}
							>
								Save chosen regions
							</Button>
						)}
					</div>
					<Label htmlFor={`knowledge-manual-${path}`} className="gate-field">
						Result · edit by hand
						<textarea
							id={`knowledge-manual-${path}`}
							className="knowledge-text knowledge-manual"
							spellCheck={false}
							value={manual ?? sides.current ?? sides.candidate ?? ""}
							onChange={(event) => setManual(event.target.value)}
						/>
					</Label>
					<div className="settings-actions">
						<Button
							variant="outline"
							type="button"
							disabled={busy}
							onClick={() =>
								void saveText(manual ?? sides.current ?? sides.candidate ?? "")
							}
						>
							Save draft
						</Button>
					</div>
				</>
			)}
		</section>
	);
}

/** The merge commit publishing would make, with every path it changes on main. */
type Review = KnowledgeConflictPreview & { changes: KnowledgeChange[] };

const changeLabels: Record<KnowledgeChange["change"], string> = {
	added: "Added",
	modified: "Modified",
	deleted: "Deleted",
	renamed: "Renamed",
};

export function ConflictResolver({
	server,
	id,
	libraries,
	open,
	changed,
}: {
	server: WorkspaceClient;
	id: string;
	libraries: KnowledgeLibrary[];
	open: OpenView;
	changed: () => void;
}) {
	const [conflict, setConflict] = useState<KnowledgeConflict>();
	const [selected, setSelected] = useState<string>();
	const [review, setReview] = useState<Review>();
	const [reviewed, setReviewed] = useState<string>();
	const [hunks, setHunks] = useState<KnowledgeHunk[]>();
	const [renewed, setRenewed] = useState(false);
	const [moved, setMoved] = useState(false);
	const [error, setError] = useState("");
	const [busy, setBusy] = useState(false);
	const [done, setDone] = useState<string>();
	const [dismissing, setDismissing] = useState(false);
	const load = useCallback(
		async (signal?: AbortSignal) => {
			try {
				const next = await server.knowledge(
					"knowledge_conflict",
					{ id },
					signal,
				);
				setConflict((old) => {
					if (old && old.current !== next.current) setMoved(true);
					return next;
				});
				setSelected(
					(old) =>
						old ??
						next.files.find((f) => !f.resolved)?.path ??
						next.files[0]?.path,
				);
				return next;
			} catch (e) {
				if (!signal?.aborted) setError(failure(e));
				return undefined;
			}
		},
		[server, id],
	);
	useEffect(() => {
		const request = new AbortController();
		void load(request.signal);
		return () => request.abort();
	}, [load]);
	useEffect(() => {
		if (!review || !reviewed) return;
		const request = new AbortController();
		void server
			.knowledge(
				"knowledge_diff",
				{
					library: review.library,
					base: review.current,
					head: review.preview,
					path: reviewed,
				},
				request.signal,
			)
			.then(
				(result) => setHunks(result.hunks),
				(e) => {
					if (!request.signal.aborted) setError(failure(e));
				},
			);
		return () => request.abort();
	}, [server, review, reviewed]);
	function forgetReview() {
		setReview(undefined);
		setReviewed(undefined);
		setHunks(undefined);
	}
	/** Builds the merge commit publishing would make and lists every path it changes. */
	async function loadReview() {
		forgetReview();
		const preview = await server.knowledge("knowledge_conflict_preview", {
			id,
		});
		const changes = await allPages(
			async (after) =>
				(
					await server.knowledge("knowledge_changes", {
						library: preview.library,
						base: preview.current,
						head: preview.preview,
						...(after && { after }),
					})
				).page,
		);
		// The preview is built on the newest main; show the conflict at the same commit.
		if (preview.current !== conflict?.current) await load();
		setReview({ ...preview, changes });
		setReviewed(changes[0]?.path);
	}
	async function showReview() {
		setBusy(true);
		setError("");
		setRenewed(false);
		try {
			await loadReview();
		} catch (e) {
			setError(failure(e));
			// main moved: choices made on the older main expired; show what to resolve again.
			if (e instanceof NoiseError && e.code === "conflict") await load();
		} finally {
			setBusy(false);
		}
	}
	async function publish() {
		if (!conflict || !review) return;
		const key = `publish:${conflict.id}:${review.current}:${review.preview}`;
		setBusy(true);
		setError("");
		try {
			const result = await server.knowledge("knowledge_publish_resolution", {
				request: requestId(key),
				id: conflict.id,
				current: review.current,
				preview: review.preview,
			});
			settleRequest(key);
			changed();
			if (result.type === "knowledge_needs_resolution") {
				setConflict(undefined);
				setSelected(undefined);
				forgetReview();
				return open({ name: "conflict", id: result.pending });
			}
			setDone(
				result.type === "knowledge_saved"
					? `Published. main @ ${shortCommit(result.commit)}.`
					: "Published.",
			);
		} catch (e) {
			if (e instanceof NoiseError && e.code !== "storage") settleRequest(key);
			if (e instanceof NoiseError && e.code === "conflict") {
				// main or a draft changed: the reviewed result is no longer what would publish.
				forgetReview();
				setError(
					"main or a resolution changed after your review. Nothing was published. Review the new result, then publish again.",
				);
				const next = await load();
				if (next?.files.every((file) => file.resolved)) {
					try {
						await loadReview();
						setRenewed(true);
					} catch (again) {
						setError(failure(again));
					}
				}
			} else setError(failure(e));
		} finally {
			setBusy(false);
		}
	}
	async function dismiss() {
		setBusy(true);
		try {
			await server.knowledge("knowledge_dismiss", { id });
			changed();
			open({ name: "pending" });
		} catch (e) {
			setError(failure(e));
		} finally {
			setBusy(false);
		}
	}
	const library = libraries.find((item) => item.id === conflict?.library);
	const resolved = conflict?.files.filter((file) => file.resolved).length ?? 0;
	const complete = Boolean(conflict && resolved === conflict.files.length);
	const conflicted = new Set(conflict?.files.map((file) => file.path));
	// Only a result built on the main shown here can be published.
	const shown =
		review && conflict && review.current === conflict.current
			? review
			: undefined;
	return (
		<KnowledgePane trail={["Pending", "Conflict"]} title="Resolve conflicts">
			<Problem message={error} />
			{!conflict && !error && <p role="status">Loading conflict…</p>}
			{done && (
				<div className="knowledge-status" data-state="published" role="status">
					<p>{done}</p>
					<Button type="button" onClick={() => open({ name: "pending" })}>
						Back to pending
					</Button>
				</div>
			)}
			{conflict && !done && (
				<>
					{moved && (
						<p className="knowledge-status" data-state="warning" role="alert">
							main moved to {shortCommit(conflict.current)}. Whole-file choices
							are kept; resolve files with region choices or edited text again.
						</p>
					)}
					<dl className="hermes-connection-facts knowledge-proposal-facts">
						<div>
							<dt>Library</dt>
							<dd>
								<LibraryBadge library={library} />
							</dd>
						</div>
						<div>
							<dt>Base</dt>
							<dd>
								<Commit id={conflict.base} />
							</dd>
						</div>
						<div>
							<dt>Current published</dt>
							<dd>
								main @ <Commit id={conflict.current} />
							</dd>
						</div>
						<div>
							<dt>This change</dt>
							<dd>
								<Commit id={conflict.candidate} />
							</dd>
						</div>
					</dl>
					<div className="knowledge-review">
						<Card asChild>
							<section aria-label="Conflicting files">
								<h2 className="knowledge-subhead">
									Conflicting files · {resolved} of {conflict.files.length}{" "}
									resolved
								</h2>
								<ul className="knowledge-changes">
									{conflict.files.map((file) => (
										<li key={file.path}>
											<button
												type="button"
												className="knowledge-tree-item quiet"
												aria-pressed={selected === file.path}
												onClick={() => setSelected(file.path)}
											>
												<code>{file.path}</code>
												<small className="knowledge-note">
													{file.resolved ? "Resolved" : kindLabels[file.kind]}
												</small>
											</button>
										</li>
									))}
								</ul>
							</section>
						</Card>
						<Card asChild>
							<div>
								{selected && (
									<FileResolution
										key={`${conflict.current}:${selected}`}
										server={server}
										conflict={conflict}
										path={selected}
										saved={() => {
											forgetReview();
											setError("");
											void load();
										}}
										stale={() => {
											forgetReview();
											setError(
												"The library changed before this file was saved. Nothing was saved; review the file again.",
											);
											void load();
										}}
									/>
								)}
							</div>
						</Card>
					</div>
					{shown && (
						<div className="knowledge-review">
							<Card asChild>
								<section aria-label="Final result">
									<h2 className="knowledge-subhead">
										Final result · {shown.changes.length} changed{" "}
										{shown.changes.length === 1 ? "file" : "files"}
									</h2>
									<p className="hint">
										main @ {shortCommit(shown.current)} → merge{" "}
										{shortCommit(shown.preview)}
									</p>
									<ul className="knowledge-changes">
										{shown.changes.map((change) => (
											<li key={change.path}>
												<button
													type="button"
													className="knowledge-tree-item quiet"
													aria-pressed={reviewed === change.path}
													onClick={() => {
														setHunks(undefined);
														setReviewed(change.path);
													}}
												>
													<StateBadge
														tone={
															change.change === "deleted"
																? "danger"
																: change.change === "added"
																	? "success"
																	: "neutral"
														}
													>
														{changeLabels[change.change]}
													</StateBadge>
													<code>
														{change.previous
															? `${change.previous} → ${change.path}`
															: change.path}
													</code>
													<small className="knowledge-note">
														{conflicted.has(change.path) ||
														(change.previous !== null &&
															conflicted.has(change.previous))
															? "Resolved by you"
															: "Merged automatically"}
													</small>
												</button>
											</li>
										))}
									</ul>
								</section>
							</Card>
							<Card asChild>
								<section aria-label="Final diff">
									{reviewed && (
										<p className="eyebrow">
											{reviewed} · main {shortCommit(shown.current)} → merge{" "}
											{shortCommit(shown.preview)}
										</p>
									)}
									{hunks ? (
										<DiffLines lines={hunks.flatMap((hunk) => hunk.lines)} />
									) : (
										reviewed && <p role="status">Loading diff…</p>
									)}
								</section>
							</Card>
						</div>
					)}
					<div className="knowledge-import-foot">
						<p className="hint">
							{shown
								? "Publishing makes main exactly the result above. If main or a resolution changes first, nothing is published and you review again."
								: "Each file you resolve is saved as a draft. Resolve every file, then review the final result to publish one merge commit on main."}
						</p>
						<div className="settings-actions">
							{dismissing ? (
								<>
									<Button
										variant="destructive"
										type="button"
										disabled={busy}
										onClick={() => void dismiss()}
									>
										Confirm discard
									</Button>
									<Button
										variant="ghost"
										type="button"
										onClick={() => setDismissing(false)}
									>
										Keep
									</Button>
								</>
							) : (
								<Button
									variant="ghost"
									type="button"
									disabled={busy}
									onClick={() => setDismissing(true)}
								>
									Discard change
								</Button>
							)}
							<Button
								variant="outline"
								type="button"
								disabled={busy || !complete}
								onClick={() => void showReview()}
							>
								{shown ? "Review again" : "Review final result"}
							</Button>
							<Button
								type="button"
								disabled={busy || !complete || !shown}
								onClick={() => void publish()}
							>
								{renewed ? "Publish new result" : "Publish"}
							</Button>
						</div>
					</div>
				</>
			)}
		</KnowledgePane>
	);
}
