import {
	GitCommitHorizontal,
	History as HistoryIcon,
	Pencil,
} from "lucide-react";
import {
	useEffect,
	useLayoutEffect,
	useReducer,
	useRef,
	useState,
} from "react";
import { Markdown } from "../../../components/markdown.tsx";
import { Dialog } from "../../../components/ui/dialog.tsx";
import { Button } from "../../../components/ui/button.tsx";
import { Card } from "../../../components/ui/card.tsx";
import { Input } from "../../../components/ui/input.tsx";
import { Label } from "../../../components/ui/label.tsx";
import { WorkspaceIcon } from "../../../components/workspace-icon.tsx";
import { NoiseError } from "../../../lib/noise/noise-link.ts";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type {
	KnowledgeCommit,
	KnowledgeHunk,
	KnowledgeLibrary,
	KnowledgeReference,
} from "../../../lib/workspace/knowledge.ts";
import { cache, cached, readThrough } from "../../../lib/workspace/offline.ts";
import { failure } from "../../../utils/report.ts";
import { prepareSave, readText, save } from "../api/knowledge-api.ts";
import { attachmentMarkdown, insertText } from "../model/attachment-link.ts";
import {
	draftKey,
	forgetDraft,
	recallDraft,
	rememberDraft,
} from "../model/draft-store.ts";
import { formatTime, originLabel, shortCommit } from "../model/libraries.ts";
import { lineDiff } from "../model/line-diff.ts";
import { baseName, joinPath, parentPath, pathProblem } from "../model/paths.ts";
import {
	type EditorEvent,
	type EditorState,
	editorReducer,
	newFileEditor,
	openEditor,
	type PendingSave,
	publishLabel,
} from "../model/publish-state.ts";
import type { DraftEdit } from "../model/save-plan.ts";
import {
	Commit,
	DiffLines,
	KnowledgePane,
	type OpenView,
	Problem,
	StateBadge,
} from "./knowledge-pane.tsx";

/** Until the file is read there is no editor; the first reload opens it. */
function openingReducer(
	state: EditorState | undefined,
	event:
		| EditorEvent
		| { type: "restore"; draft: EditorState }
		| { type: "refresh"; commit: string; text: string },
): EditorState | undefined {
	if (event.type === "restore") return state ?? event.draft;
	if (event.type === "refresh")
		return !state || state.status.kind === "published"
			? openEditor(event.commit, event.text)
			: state;
	if (state) return editorReducer(state, event);
	return event.type === "reload" ? openEditor(event.commit, event.text) : state;
}

type Loaded = {
	commit: string;
	references: KnowledgeReference[] | null;
};

/** Saves one logical change and maps the receipt onto the editor state. */
async function publish(
	server: WorkspaceClient,
	pending: PendingSave,
	dispatch: (event: EditorEvent) => void,
) {
	dispatch({ type: "save", pending });
	try {
		const result = await save(server, pending);
		if (result.type === "knowledge_saved") {
			dispatch({ type: "saved", commit: result.commit });
			return result.commit;
		}
		if (result.type === "knowledge_needs_resolution")
			dispatch({ type: "needs_resolution", pending: result.pending });
	} catch (error) {
		if (!(error instanceof NoiseError) || error.code === "storage")
			dispatch({ type: "lost" });
		else if (error.code === "conflict")
			dispatch({ type: "conflict", message: error.message });
		else dispatch({ type: "rejected", message: error.message });
	}
	return undefined;
}

function StatusLine({
	state,
	retry,
	reload,
	resolve,
}: {
	state: EditorState;
	retry: () => void;
	reload: () => void;
	resolve: (pending: string) => void;
}) {
	const { status } = state;
	switch (status.kind) {
		case "published":
			return (
				<p className="knowledge-status" data-state="published">
					{status.commit ? (
						<>
							main @ <Commit id={status.commit} />. Your agent and Git clients
							read this version.
						</>
					) : (
						"Nothing is published yet."
					)}
				</p>
			);
		case "saving":
			return (
				<p className="knowledge-status" role="status">
					Saving one commit…
				</p>
			);
		case "unconfirmed":
			return (
				<div className="knowledge-status" data-state="warning" role="alert">
					<p>
						The last save was not confirmed. It may already be published. Retry
						sends the same request, so it cannot publish twice.
					</p>
					<Button type="button" onClick={retry}>
						Retry save
					</Button>
				</div>
			);
		case "stale":
			return (
				<div className="knowledge-status" data-state="warning" role="alert">
					<p>
						{status.message} Nothing was published. Reload to compare your draft
						with the current version; your text is kept.
					</p>
					<Button variant="outline" type="button" onClick={reload}>
						Reload current version
					</Button>
				</div>
			);
		case "rejected":
			return (
				<p className="knowledge-status" data-state="warning" role="alert">
					{status.message} Nothing was published.
				</p>
			);
		case "needs_resolution":
			return (
				<div className="knowledge-status" data-state="danger" role="alert">
					<p>
						main changed while you edited, and both changed the same lines. Your
						change is kept for resolution; nothing was published.
					</p>
					<Button type="button" onClick={() => resolve(status.pending)}>
						Resolve conflicts
					</Button>
				</div>
			);
		default:
			return (
				<p className="knowledge-status" data-state="unpublished">
					You have changes that are not saved. Save creates one commit on main;
					nothing is published until then.
				</p>
			);
	}
}

function PublishBadge({ state }: { state: EditorState }) {
	const label = publishLabel(state.status);
	if (label === "published" && state.status.kind === "published")
		return (
			<span className="knowledge-version">
				<GitCommitHorizontal size={16} aria-hidden="true" />
				Published
				{state.status.commit
					? ` · commit ${shortCommit(state.status.commit)}`
					: ""}
			</span>
		);
	if (label === "needs_resolution")
		return <StateBadge tone="danger">Needs conflict resolution</StateBadge>;
	return <StateBadge tone="warning">Unpublished</StateBadge>;
}

function History({
	server,
	library,
	path,
	head,
}: {
	server: WorkspaceClient;
	library: string;
	path: string;
	head: string | null;
}) {
	const [commits, setCommits] = useState<KnowledgeCommit[]>();
	const [shown, setShown] = useState<{ id: string; hunks: KnowledgeHunk[] }>();
	const [error, setError] = useState("");
	useEffect(() => {
		// Reload after each publish of this file.
		void head;
		const request = new AbortController();
		void server
			.knowledge("knowledge_log", { library, path }, request.signal)
			.then(
				({ page }) => setCommits(page.items.slice(0, 10)),
				(e) => {
					if (!request.signal.aborted) setError(failure(e));
				},
			);
		return () => request.abort();
	}, [server, library, path, head]);
	async function show(commit: KnowledgeCommit) {
		const parent = commit.parents[0];
		if (!parent) return;
		try {
			const { hunks } = await server.knowledge("knowledge_diff", {
				library,
				base: parent,
				head: commit.id,
				path,
			});
			setShown({ id: commit.id, hunks });
		} catch (e) {
			setError(failure(e));
		}
	}
	return (
		<section aria-labelledby="knowledge-history">
			<h2 id="knowledge-history" className="knowledge-subhead">
				Recent commits
			</h2>
			<Problem message={error} />
			{commits?.length === 0 && <p className="hint">No commits yet.</p>}
			<ul className="knowledge-commits">
				{commits?.map((commit) => (
					<li key={commit.id} className="knowledge-commit-row">
						<Commit id={commit.id} />
						<div>
							<p className="knowledge-commit-message">
								{commit.message.split("\n")[0]}
							</p>
							<small className="knowledge-note">
								{commit.pusher ? originLabel(commit.pusher) : commit.author} ·{" "}
								{formatTime(commit.committed_at)}
							</small>
						</div>
						{commit.parents.length > 0 && (
							<Button
								variant="ghost"
								type="button"
								aria-label={`View diff of ${shortCommit(commit.id)}`}
								onClick={() => void show(commit)}
							>
								Diff
							</Button>
						)}
					</li>
				))}
			</ul>
			{shown && (
				<div>
					<p className="eyebrow">Changes in {shortCommit(shown.id)}</p>
					<DiffLines lines={shown.hunks.flatMap((hunk) => hunk.lines)} />
				</div>
			)}
		</section>
	);
}

function References({
	references,
}: {
	references: KnowledgeReference[] | null;
}) {
	if (references === null)
		return (
			<p className="hint">
				Attachment links are being rebuilt. Reload later to check them.
			</p>
		);
	if (!references.length) return null;
	return (
		<section aria-labelledby="knowledge-references">
			<h2 id="knowledge-references" className="knowledge-subhead">
				Attachment references
			</h2>
			<ul className="knowledge-references">
				{references.map((reference) => (
					<li key={reference.id}>
						<code>{reference.id.slice(0, 8)}</code>{" "}
						{reference.attachment ? (
							reference.attachment.filename
						) : (
							<StateBadge tone="warning">Invalid reference</StateBadge>
						)}
					</li>
				))}
			</ul>
		</section>
	);
}

function DocumentBody({ path, text }: { path: string; text: string }) {
	if (!text) return <p className="hint">Empty file</p>;
	if (/\.(md|markdown)$/i.test(path)) return <Markdown text={text} />;
	return <pre>{text}</pre>;
}

export function FileEditor({
	server,
	library,
	libraries,
	path,
	directory = "",
	open,
	changed,
}: {
	changed: () => void;
	server: WorkspaceClient;
	library: string;
	libraries: KnowledgeLibrary[];
	path?: string;
	directory?: string;
	open: OpenView;
}) {
	const current = libraries.find((item) => item.id === library);
	const scope = `${server.key}:${server.deviceId}`;
	const key = draftKey(scope, library, path);
	const [state, dispatch] = useReducer(openingReducer, undefined);
	const fileKey = `file:${library}:${path}`;
	const localKey = `draft:${library}:${path ?? ""}`;
	const [draftError, setDraftError] = useState(false);
	const [loaded, setLoaded] = useState<Loaded>();
	const [editingFile, setEditingFile] = useState(!path);
	const [historyOpen, setHistoryOpen] = useState(false);
	const [error, setError] = useState("");
	const [newPath, setNewPath] = useState(directory ? `${directory}/` : "");
	const [action, setAction] = useState<"move" | "delete">();
	const [target, setTarget] = useState(path ?? "");
	const [busy, setBusy] = useState(false);
	const actionPending = useRef<PendingSave>(undefined);
	const textArea = useRef<HTMLTextAreaElement>(null);
	const picker = useRef<HTMLInputElement>(null);
	const [attaching, setAttaching] = useState<string>();
	const [cursor, setCursor] = useState<number>();
	useLayoutEffect(() => {
		// Place the cursor after an inserted attachment link once the text is rendered.
		if (cursor === undefined || !textArea.current) return;
		textArea.current.focus();
		textArea.current.setSelectionRange(cursor, cursor);
		setCursor(undefined);
	}, [cursor]);
	const initialHead = useRef(current?.head ?? null);
	const opening = useRef<AbortController>(undefined);
	useEffect(() => {
		if (!state || state.status.kind === "reading") return;
		const draft =
			state.status.kind === "saving"
				? editorReducer(state, { type: "lost" })
				: state;
		rememberDraft(key, draft);
		const local =
			recallDraft(key) ||
			(!path && newPath && draft.status.kind !== "published")
				? { draft, newPath }
				: undefined;
		void cache(server, localKey, local).then((ok) =>
			setDraftError(!ok && !!local),
		);
	}, [key, state, newPath, localKey, server, path]);
	useEffect(() => {
		const request = new AbortController();
		opening.current = request;
		const { signal } = request;
		void (async () => {
			const saved = await cached<{ draft: EditorState; newPath: string }>(
				server,
				localKey,
			);
			if (signal.aborted) return;
			const draft = recallDraft(key) ?? saved?.draft;
			if (draft || !path) {
				if (!path && saved) setNewPath(saved.newPath);
				dispatch({
					type: "restore",
					draft: draft ?? newFileEditor(initialHead.current),
				});
			}
			if (!path) return;
			try {
				const { file, text } = await readThrough(server, fileKey, async () => {
					const result = await readText(
						server,
						library,
						path,
						undefined,
						signal,
					);
					signal.throwIfAborted();
					return result;
				});
				if (signal.aborted) return;
				setError("");
				setLoaded({ commit: file.commit, references: file.references });
				dispatch({ type: "refresh", commit: file.commit, text });
			} catch (e) {
				if (signal.aborted) return;
				if (e instanceof NoiseError && e.code === "missing") {
					void cache(server, fileKey, undefined);
					setError("This file does not exist at the current version.");
				} else setError(failure(e));
			}
		})();
		return () => request.abort();
	}, [server, library, path, key, fileKey, localKey]);
	const filePath = path ?? newPath;
	const readback =
		state?.status.kind === "reading" ? state.status.commit : undefined;
	useEffect(() => {
		if (!readback) return;
		// A slower open or reconnect must not replace the receipt's version.
		opening.current?.abort();
		if (error) return;
		const request = new AbortController();
		const { signal } = request;
		void (async () => {
			try {
				const result = await readText(
					server,
					library,
					filePath,
					readback,
					signal,
				);
				if (signal.aborted) return;
				const { file, text } = result;
				if (
					file.commit !== readback ||
					file.library !== library ||
					file.path !== filePath
				)
					throw new Error("The response did not match the published file.");
				void cache(server, `file:${library}:${filePath}`, result);
				setLoaded({ commit: file.commit, references: file.references });
				dispatch({ type: "readback", commit: file.commit, text });
				if (!path) open({ name: "file", library, path: filePath });
			} catch (e) {
				if (!signal.aborted) setError(failure(e));
			}
		})();
		return () => request.abort();
	}, [server, library, filePath, path, readback, error, open]);
	const title = path ? baseName(path) : "New text";
	const trail = [
		current?.name ?? "Library",
		...parentPath(filePath).split("/").filter(Boolean),
	];
	if (!state || readback) {
		return (
			<KnowledgePane
				trail={trail}
				title={title}
				meta={
					<span className="knowledge-version" role="status">
						{readback && (
							<>
								Saved at <Commit id={readback} />
							</>
						)}
						{!error && <span>Opening file…</span>}
					</span>
				}
			>
				<Problem
					message={
						readback && error
							? `Could not load the saved file. ${error}`
							: error
					}
				/>
				{readback && error && (
					<Button
						type="button"
						disabled={server.offline}
						onClick={() => setError("")}
					>
						Retry read
					</Button>
				)}
			</KnowledgePane>
		);
	}
	const editing = state;
	const diff = editingFile
		? lineDiff(editing.original, editing.text)
		: undefined;
	const saving = editing.status.kind === "saving" || busy;
	const dirty = editing.text !== editing.original || path === undefined;

	async function saveText(retry: boolean) {
		const problem = pathProblem(filePath);
		if (problem) return setError(problem);
		setError("");
		setBusy(true);
		const edits: DraftEdit[] = [
			{ op: "write", path: filePath, text: editing.text },
		];
		try {
			const pending =
				retry && editing.pending
					? editing.pending
					: await prepareSave(
							server,
							library,
							editing.base,
							edits,
							editing.pending,
						);
			const commit = await publish(server, pending, dispatch);
			if (commit) {
				forgetDraft(key);
				void cache(server, localKey, undefined);
				void cache(server, `file:${library}:${filePath}`, undefined);
				setEditingFile(false);
				changed();
				if (path === undefined) {
					forgetDraft(draftKey(scope, library, filePath));
					void cache(server, `draft:${library}:${filePath}`, undefined);
				}
			}
		} catch (e) {
			setError(failure(e));
		} finally {
			setBusy(false);
		}
	}
	async function reload() {
		if (path === undefined) {
			// A new file only needs the current head as its base.
			try {
				const { commit } = await server.knowledge("knowledge_list", {
					library,
					path: "",
				});
				dispatch({ type: "reload", commit, text: "" });
			} catch (e) {
				setError(failure(e));
			}
			return;
		}
		try {
			const { file, text } = await readText(
				server,
				library,
				path,
				undefined,
				new AbortController().signal,
			);
			setLoaded({ commit: file.commit, references: file.references });
			dispatch({ type: "reload", commit: file.commit, text });
		} catch (e) {
			setError(failure(e));
		}
	}
	async function attach(file: File | undefined) {
		if (!file) return;
		setAttaching(file.name);
		setError("");
		try {
			const attachment = await server.knowledgeUpload(
				library,
				"attachment",
				file,
			);
			const area = textArea.current;
			const text = area?.value ?? editing.text;
			const inserted = insertText(
				text,
				area?.selectionStart ?? text.length,
				area?.selectionEnd ?? text.length,
				attachmentMarkdown(attachment),
			);
			dispatch({ type: "edit", text: inserted.text });
			setCursor(inserted.cursor);
		} catch (e) {
			setError(failure(e));
		} finally {
			setAttaching(undefined);
		}
	}
	async function runAction() {
		if (!path || !action) return;
		const edits: DraftEdit[] =
			action === "delete"
				? [{ op: "delete", path }]
				: [{ op: "move", from: path, to: target }];
		if (action === "move") {
			const problem = pathProblem(target);
			if (problem) return setError(problem);
		}
		setBusy(true);
		setError("");
		try {
			const pending = await prepareSave(
				server,
				library,
				editing.base,
				edits,
				actionPending.current,
			);
			actionPending.current = pending;
			const result = await save(server, pending);
			actionPending.current = undefined;
			if (result.type === "knowledge_needs_resolution")
				return open({ name: "conflict", id: result.pending });
			forgetDraft(key);
			void cache(server, fileKey, undefined);
			changed();
			if (action === "move") open({ name: "file", library, path: target });
			else open({ name: "browse", library });
		} catch (e) {
			// A lost receipt keeps the same request so that a retry cannot apply twice.
			if (e instanceof NoiseError && e.code !== "storage")
				actionPending.current = undefined;
			setError(failure(e));
		} finally {
			setBusy(false);
		}
	}

	return (
		<KnowledgePane
			trail={trail}
			title={title}
			meta={<PublishBadge state={editing} />}
			actions={
				<>
					{path && (
						<Button
							type="button"
							variant="outline"
							disabled={server.offline}
							onClick={() => setHistoryOpen(true)}
						>
							<HistoryIcon size={15} aria-hidden="true" />
							History
						</Button>
					)}
					{editingFile ? (
						<>
							{path && !server.offline && (
								<>
									<Button
										variant="outline"
										type="button"
										disabled={saving || dirty}
										onClick={() =>
											setAction(action === "move" ? undefined : "move")
										}
									>
										Move
									</Button>
									<Button
										variant="destructive"
										type="button"
										disabled={saving || dirty}
										onClick={() =>
											setAction(action === "delete" ? undefined : "delete")
										}
									>
										Delete
									</Button>
								</>
							)}
							<Button
								variant="ghost"
								type="button"
								disabled={saving || !!attaching || (!path && !!editing.pending)}
								onClick={() => {
									setAction(undefined);
									setError("");
									if (!path) {
										forgetDraft(key);
										void cache(server, localKey, undefined);
										return open({ name: "browse", library });
									}
									if (
										!editing.pending &&
										editing.status.kind !== "needs_resolution"
									)
										dispatch({ type: "discard" });
									setEditingFile(false);
								}}
							>
								Cancel
							</Button>
							<Button
								type="button"
								disabled={
									server.offline ||
									saving ||
									!!attaching ||
									!dirty ||
									editing.status.kind === "unconfirmed"
								}
								onClick={() => void saveText(false)}
							>
								Save
							</Button>
						</>
					) : (
						<Button type="button" onClick={() => setEditingFile(true)}>
							<Pencil size={15} aria-hidden="true" />
							Edit
						</Button>
					)}
				</>
			}
		>
			{path && historyOpen && (
				<Dialog
					sheet
					className="knowledge-history-sheet"
					aria-label="File history"
					open={historyOpen}
					onOpenChange={setHistoryOpen}
				>
					<Button
						type="button"
						variant="outline"
						onClick={() => setHistoryOpen(false)}
					>
						Close
					</Button>
					<History
						server={server}
						library={library}
						path={path}
						head={editing.base}
					/>
				</Dialog>
			)}
			{(editingFile || editing.status.kind !== "published") && (
				<StatusLine
					state={editing}
					retry={() => void saveText(true)}
					reload={() => void reload()}
					resolve={(id) => open({ name: "conflict", id })}
				/>
			)}
			{server.offline && (
				<p className="hint">
					Offline · Changes stay on this device. Save when reconnected.
				</p>
			)}
			{draftError && (
				<Problem message="This draft is only in memory. Keep this tab open." />
			)}
			{loaded && loaded.commit !== editing.base && dirty && (
				<p className="hint">
					The published version has changed. Your draft still uses its original
					base.
				</p>
			)}
			<Problem message={error} />
			{editingFile ? (
				<>
					{action && path && (
						<Card asChild>
							<section
								className="knowledge-confirm"
								aria-label="Confirm change"
							>
								{action === "move" ? (
									<>
										<Label htmlFor="knowledge-move" className="gate-field">
											Move to
											<Input
												id="knowledge-move"
												value={target}
												onChange={(event) => setTarget(event.target.value)}
											/>
										</Label>
										<p className="hint">
											Moving creates one commit. Links that point to the old
											path are not changed.
										</p>
									</>
								) : (
									<p>
										Delete <code>{path}</code>? This creates one commit; earlier
										versions stay in the history.
									</p>
								)}
								<div className="settings-actions">
									<Button
										variant={action === "delete" ? "destructive" : "default"}
										type="button"
										disabled={
											server.offline ||
											busy ||
											(action === "move" && target === path)
										}
										onClick={() => void runAction()}
									>
										{action === "delete" ? "Delete file" : "Move file"}
									</Button>
									<Button
										variant="ghost"
										type="button"
										onClick={() => setAction(undefined)}
									>
										Cancel
									</Button>
								</div>
							</section>
						</Card>
					)}
					<p className="eyebrow">
						{editing.base ? (
							<>
								Editing from main @ <Commit id={editing.base} /> · Save creates
								one commit
							</>
						) : (
							"New library · Save creates the first commit"
						)}
					</p>
					<div className="knowledge-editor">
						<div className="knowledge-editor-main">
							{path === undefined && (
								<Label htmlFor="knowledge-path" className="gate-field">
									File path
									<Input
										id="knowledge-path"
										value={newPath}
										disabled={saving}
										placeholder={joinPath(directory, "notes.md")}
										onChange={(event) => setNewPath(event.target.value)}
									/>
								</Label>
							)}
							<div className="knowledge-editor-tools">
								<Input
									ref={picker}
									type="file"
									aria-label="Choose a file to attach"
									hidden
									disabled={saving || attaching !== undefined}
									onChange={(event) => {
										void attach(event.currentTarget.files?.[0]);
										event.currentTarget.value = "";
									}}
								/>
								<Button
									variant="outline"
									type="button"
									disabled={server.offline || saving || attaching !== undefined}
									onClick={() => picker.current?.click()}
								>
									<WorkspaceIcon name="attach" />
									Attach file
								</Button>
								{attaching === undefined ? (
									<p className="hint">
										Inserts a link at the cursor. Up to 25 MiB.
									</p>
								) : (
									<p className="hint" role="status">
										Uploading <bdi>{attaching}</bdi>…
									</p>
								)}
							</div>
							<Label htmlFor="knowledge-text" className="sr-only">
								Text of {filePath || "the new file"}
							</Label>
							<textarea
								ref={textArea}
								id="knowledge-text"
								className="knowledge-text"
								spellCheck={false}
								value={editing.text}
								readOnly={saving}
								onChange={(event) =>
									dispatch({ type: "edit", text: event.target.value })
								}
							/>
						</div>
						<aside className="knowledge-editor-side">
							<Card asChild>
								<section aria-labelledby="knowledge-changes">
									<h2 id="knowledge-changes" className="knowledge-subhead">
										Changes{" "}
										{diff && (diff.added || diff.removed) ? (
											<small className="knowledge-note">
												+{diff.added} −{diff.removed}
											</small>
										) : null}
									</h2>
									{diff ? (
										<DiffLines lines={diff.lines} />
									) : (
										<p className="hint">The change is too large to preview.</p>
									)}
								</section>
							</Card>
						</aside>
					</div>
				</>
			) : (
				<article className="knowledge-reader">
					<DocumentBody path={filePath} text={editing.text} />
				</article>
			)}
			{loaded && <References references={loaded.references} />}
		</KnowledgePane>
	);
}
