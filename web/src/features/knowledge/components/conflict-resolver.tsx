import { useCallback, useEffect, useState } from "react";
import { Button } from "../../../components/ui/button.tsx";
import { Card } from "../../../components/ui/card.tsx";
import { Label } from "../../../components/ui/label.tsx";
import { NoiseError } from "../../../lib/noise/noise-link.ts";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type {
	KnowledgeConflict,
	KnowledgeConflictFile,
	KnowledgeConflictKind,
	KnowledgeLibrary,
	KnowledgeLine,
	KnowledgeResolution,
} from "../../../lib/workspace/knowledge.ts";
import { failure } from "../../../utils/report.ts";
import { fileText, readText, resolutionContent } from "../api/knowledge-api.ts";
import {
	assembleRegions,
	type RegionChoice,
	regionText,
} from "../model/conflict-merge.ts";
import { requestId, settleRequest } from "../model/draft-store.ts";
import { shortCommit } from "../model/libraries.ts";
import { lineDiff } from "../model/line-diff.ts";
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
	path: string,
	signal: AbortSignal,
): Promise<Sides> {
	const read = (commit: string) =>
		sideText(server, conflict.library, path, commit, signal);
	return {
		base: await read(conflict.base),
		current: await read(conflict.current),
		candidate: await read(conflict.candidate),
	};
}

/** The text a resolution publishes for one file, or `null` for a deletion. */
async function resolvedText(
	server: WorkspaceClient,
	file: KnowledgeConflictFile,
	sides: Sides,
	signal: AbortSignal,
) {
	const draft = file.draft;
	if (!draft) return undefined;
	if (draft.type === "delete") return null;
	if (draft.type === "current") return sides.current;
	if (draft.type === "candidate") return sides.candidate;
	return fileText(server, draft, signal);
}

function FileResolution({
	server,
	conflict,
	path,
	saved,
}: {
	server: WorkspaceClient;
	conflict: KnowledgeConflict;
	path: string;
	saved: () => void;
}) {
	const [file, setFile] = useState<KnowledgeConflictFile>();
	const [sides, setSides] = useState<Sides>();
	const [choices, setChoices] = useState<(RegionChoice | undefined)[]>([]);
	const [manual, setManual] = useState<string>();
	const [error, setError] = useState("");
	const [busy, setBusy] = useState(false);
	useEffect(() => {
		const request = new AbortController();
		const { signal } = request;
		void (async () => {
			try {
				const next = await server.knowledge(
					"knowledge_conflict_file",
					{ id: conflict.id, path },
					signal,
				);
				const texts = await loadSides(server, conflict, path, signal);
				setFile(next);
				setSides(texts);
				setChoices(next.regions.map(() => undefined));
				if (next.draft?.type === "content")
					setManual(await fileText(server, next.draft, signal));
			} catch (e) {
				if (!signal.aborted) setError(failure(e));
			}
		})();
		return () => request.abort();
	}, [server, conflict, path]);
	async function resolve(resolution: () => Promise<KnowledgeResolution>) {
		setBusy(true);
		setError("");
		try {
			await server.knowledge("knowledge_resolve_file", {
				id: conflict.id,
				path,
				resolution: await resolution(),
			});
			saved();
		} catch (e) {
			setError(failure(e));
		} finally {
			setBusy(false);
		}
	}
	const saveText = (text: string) =>
		resolve(async () => ({
			type: "content",
			content: await resolutionContent(
				server,
				conflict.library,
				conflict.id,
				path,
				text,
			),
		}));
	if (error) return <Problem message={error} />;
	if (!file || !sides) return <p role="status">Loading {path}…</p>;
	const assembled =
		sides.current !== null && sides.candidate !== null
			? assembleRegions(sides.current, sides.candidate, file.regions, choices)
			: undefined;
	const draftLabel = file.draft
		? {
				current: "Resolved: current published version",
				candidate: "Resolved: this change",
				delete: "Resolved: delete the file",
				content: "Resolved: edited by hand",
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
												conflict.current,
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
					{file.regions.length > 0 &&
						choices.every(Boolean) &&
						assembled === undefined && (
							<p className="knowledge-status" data-state="warning">
								Both sides also changed other lines of this file. Choose a whole
								side or edit the result by hand.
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
						{assembled !== undefined && (
							<Button
								type="button"
								disabled={busy}
								onClick={() => void saveText(assembled)}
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
							value={
								manual ?? assembled ?? sides.current ?? sides.candidate ?? ""
							}
							onChange={(event) => setManual(event.target.value)}
						/>
					</Label>
					<div className="settings-actions">
						<Button
							variant="outline"
							type="button"
							disabled={busy}
							onClick={() =>
								void saveText(
									manual ?? assembled ?? sides.current ?? sides.candidate ?? "",
								)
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

type FinalChange = { path: string; deleted: boolean; lines?: KnowledgeLine[] };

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
	const [preview, setPreview] = useState<FinalChange[]>();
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
			} catch (e) {
				if (!signal?.aborted) setError(failure(e));
			}
		},
		[server, id],
	);
	useEffect(() => {
		const request = new AbortController();
		void load(request.signal);
		return () => request.abort();
	}, [load]);
	async function showPreview() {
		if (!conflict) return;
		setBusy(true);
		setError("");
		try {
			const signal = new AbortController().signal;
			const changes: FinalChange[] = [];
			for (const { path } of conflict.files) {
				const file = await server.knowledge(
					"knowledge_conflict_file",
					{ id, path },
					signal,
				);
				const sides = await loadSides(server, conflict, path, signal);
				const text = await resolvedText(server, file, sides, signal);
				if (text === undefined) continue;
				changes.push(
					text === null
						? { path, deleted: true }
						: {
								path,
								deleted: false,
								lines: lineDiff(sides.current ?? "", text)?.lines,
							},
				);
			}
			setPreview(changes);
		} catch (e) {
			setError(failure(e));
		} finally {
			setBusy(false);
		}
	}
	async function publish() {
		if (!conflict) return;
		const key = `publish:${conflict.id}:${conflict.current}`;
		setBusy(true);
		setError("");
		try {
			const result = await server.knowledge("knowledge_publish_resolution", {
				request: requestId(key),
				id: conflict.id,
				current: conflict.current,
			});
			settleRequest(key);
			changed();
			if (result.type === "knowledge_needs_resolution") {
				setConflict(undefined);
				setSelected(undefined);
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
				setError(
					"main changed while you resolved. Your draft is kept; check each file again before you publish.",
				);
				setPreview(undefined);
				await load();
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
							main moved to {shortCommit(conflict.current)}. Your draft is kept;
							check the files again.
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
											setPreview(undefined);
											void load();
										}}
									/>
								)}
							</div>
						</Card>
					</div>
					{preview && (
						<Card asChild>
							<section aria-label="Final diff">
								<h2 className="knowledge-subhead">
									Final diff against main @ {shortCommit(conflict.current)}
								</h2>
								{preview.map((change) => (
									<div key={change.path}>
										<p className="eyebrow">{change.path}</p>
										{change.deleted ? (
											<p>The file is deleted.</p>
										) : change.lines ? (
											<DiffLines lines={change.lines} />
										) : (
											<p className="hint">
												The change is too large to preview.
											</p>
										)}
									</div>
								))}
							</section>
						</Card>
					)}
					<div className="knowledge-import-foot">
						<p className="hint">
							Each file you resolve is saved as a draft. Resolve every file to
							publish one merge commit on main.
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
								disabled={busy}
								onClick={() => void showPreview()}
							>
								Preview final diff
							</Button>
							<Button
								type="button"
								disabled={busy || !complete}
								onClick={() => void publish()}
							>
								Publish
							</Button>
						</div>
					</div>
				</>
			)}
		</KnowledgePane>
	);
}
