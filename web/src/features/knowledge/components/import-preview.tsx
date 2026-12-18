import { useEffect, useState } from "react";
import { Button } from "../../../components/ui/button.tsx";
import { Card } from "../../../components/ui/card.tsx";
import { Input } from "../../../components/ui/input.tsx";
import { Label } from "../../../components/ui/label.tsx";
import { NoiseError } from "../../../lib/noise/noise-link.ts";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type {
	KnowledgeImportEntry,
	KnowledgeImportPreview,
	KnowledgeLibrary,
} from "../../../lib/workspace/knowledge.ts";
import { failure } from "../../../utils/report.ts";
import {
	keepPreview,
	recallPreview,
	requestId,
	settleRequest,
} from "../model/draft-store.ts";
import { ruleLabels } from "../model/libraries.ts";
import {
	Commit,
	KnowledgePane,
	LibraryBadge,
	type OpenView,
	Problem,
	StateBadge,
} from "./knowledge-pane.tsx";

const maxArchive = 32 * 1024 * 1024;

type Preview = KnowledgeImportPreview & { source: string };

function EntryList({
	title,
	entries,
}: {
	title: string;
	entries: KnowledgeImportEntry[];
}) {
	if (!entries.length) return null;
	return (
		<Card asChild>
			<section className="knowledge-import-group" aria-label={title}>
				<h2 className="knowledge-subhead">
					{title}{" "}
					<small className="knowledge-note">({entries.length} shown)</small>
				</h2>
				<ul className="knowledge-import-entries">
					{entries.map((entry) => (
						<li
							key={`${entry.action}:${entry.path}`}
							className="knowledge-import-entry"
						>
							<code>{entry.path}</code>
							{entry.action === "add" ? (
								entry.rule ? (
									<StateBadge tone="warning">
										{ruleLabels[entry.rule]}
									</StateBadge>
								) : (
									<StateBadge tone="success">New</StateBadge>
								)
							) : (
								<StateBadge
									tone={
										entry.rule === "collision" ||
										entry.rule === "case_collision"
											? "danger"
											: "neutral"
									}
								>
									{entry.rule ? ruleLabels[entry.rule] : "Skipped"}
								</StateBadge>
							)}
						</li>
					))}
				</ul>
			</section>
		</Card>
	);
}

export function ImportPreview({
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
	const target = libraries.find((item) => item.id === library);
	const previewKey = `${server.key}:${server.deviceId}\0import\0${library}`;
	const [preview, setPreview] = useState(() =>
		recallPreview<Preview>(previewKey),
	);
	useEffect(() => keepPreview(previewKey, preview), [previewKey, preview]);
	const [done, setDone] = useState<string>();
	const [error, setError] = useState("");
	const [busy, setBusy] = useState(false);
	async function run(work: () => Promise<void>) {
		setBusy(true);
		setError("");
		try {
			await work();
		} catch (e) {
			setError(failure(e));
		} finally {
			setBusy(false);
		}
	}
	async function choose(file: File | undefined) {
		if (!file) return;
		if (file.size > maxArchive)
			return setError("The ZIP archive is larger than 32 MiB.");
		await run(async () => {
			const upload = await server.knowledgeUpload(library, "import", file);
			const result = await server.knowledge("knowledge_import_preview", {
				library,
				upload: upload.id,
			});
			setPreview({ ...result, source: file.name });
		});
	}
	async function more(after: string) {
		if (!preview) return;
		await run(async () => {
			const { page } = await server.knowledge("knowledge_import_entries", {
				preview: preview.preview,
				after,
			});
			setPreview({
				...preview,
				page: {
					items: [...preview.page.items, ...page.items],
					next: page.next,
				},
			});
		});
	}
	async function confirm() {
		if (!preview) return;
		const key = `import:${preview.preview}`;
		await run(async () => {
			try {
				const result = await server.knowledge("knowledge_import_confirm", {
					request: requestId(key),
					preview: preview.preview,
				});
				settleRequest(key);
				setPreview(undefined);
				if (result.type === "knowledge_saved") setDone(result.commit);
			} catch (e) {
				// Only a lost receipt keeps the request ID: a retry returns the original result.
				if (e instanceof NoiseError && e.code !== "storage") settleRequest(key);
				if (e instanceof NoiseError && e.code === "conflict") {
					setPreview(undefined);
					throw new Error(
						"The library changed after the preview. Choose the archive again to preview it against the current version.",
					);
				}
				throw e;
			}
		});
	}
	async function cancel() {
		if (preview)
			await run(async () => {
				await server.knowledge("knowledge_import_cancel", {
					preview: preview.preview,
				});
			});
		setPreview(undefined);
		keepPreview(previewKey, undefined);
		open({ name: "browse", library });
	}
	const entries = preview?.page.items ?? [];
	const added = entries.filter((entry) => entry.action === "add");
	const skipped = entries.filter((entry) => entry.action === "skip");
	const collisions = skipped.filter(
		(entry) => entry.rule === "collision" || entry.rule === "case_collision",
	).length;
	const unresolved = added.filter(
		(entry) => entry.rule === "unresolved_link",
	).length;
	return (
		<KnowledgePane
			trail={[target?.name ?? "Library", "Import"]}
			title="Import preview"
		>
			{done ? (
				<div className="knowledge-status" data-state="published" role="status">
					<p>
						Imported as one commit: main @ <Commit id={done} />.
					</p>
					<Button
						type="button"
						onClick={() => open({ name: "browse", library })}
					>
						Open library
					</Button>
				</div>
			) : (
				<>
					<div className="knowledge-import-head">
						<div>
							<p className="eyebrow">Target library</p>
							<LibraryBadge library={target} />
						</div>
						{preview ? (
							<div>
								<p className="eyebrow">Source</p>
								<p>
									<bdi>{preview.source}</bdi>
								</p>
							</div>
						) : (
							<Label htmlFor="knowledge-zip" className="gate-field">
								ZIP archive of a text folder
								<Input
									id="knowledge-zip"
									type="file"
									accept=".zip,application/zip"
									disabled={busy}
									onChange={(event) =>
										void choose(event.currentTarget.files?.[0])
									}
								/>
							</Label>
						)}
					</div>
					<Problem message={error} />
					{busy && !preview && <p role="status">Uploading and checking…</p>}
					{!preview && (
						<p className="hint">
							The preview lists every path before anything is written. Text,
							folders and relative links are kept; history, configuration and
							binary files are not imported.
						</p>
					)}
					{preview && (
						<>
							<p className="knowledge-import-counts">
								<StateBadge tone="success">
									{preview.files} text files
								</StateBadge>
								<StateBadge tone="neutral">
									{preview.skipped} skipped
								</StateBadge>
								{collisions > 0 && (
									<StateBadge tone="danger">
										{collisions} {collisions === 1 ? "collision" : "collisions"}
									</StateBadge>
								)}
								{unresolved > 0 && (
									<StateBadge tone="warning">
										{unresolved} unresolved{" "}
										{unresolved === 1 ? "link" : "links"}
									</StateBadge>
								)}
							</p>
							<div className="knowledge-import-lists">
								<EntryList title="Files to import" entries={added} />
								<EntryList title="Skipped" entries={skipped} />
							</div>
							{preview.page.next && (
								<Button
									variant="outline"
									type="button"
									disabled={busy}
									onClick={() =>
										preview.page.next && void more(preview.page.next)
									}
								>
									Show more entries
								</Button>
							)}
							<div className="knowledge-import-foot">
								<p className="hint">
									Confirm creates one commit on main
									{preview.base ? (
										<>
											{" "}
											after <Commit id={preview.base} />
										</>
									) : null}
									. Skipped paths are not written; existing files are never
									overwritten. Cancel writes nothing.
								</p>
								<div className="settings-actions">
									<Button
										variant="ghost"
										type="button"
										disabled={busy}
										onClick={() => void cancel()}
									>
										Cancel
									</Button>
									<Button
										type="button"
										disabled={busy || preview.files === 0}
										onClick={() => void confirm()}
									>
										Confirm import
									</Button>
								</div>
							</div>
						</>
					)}
				</>
			)}
		</KnowledgePane>
	);
}
