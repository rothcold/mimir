import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import { pages } from "../../../lib/workspace/client-support.ts";
import type {
	KnowledgeContent,
	KnowledgeFile,
	KnowledgePage,
} from "../../../lib/workspace/knowledge.ts";
import { baseName } from "../model/paths.ts";
import { type PendingSave, saveRequestId } from "../model/publish-state.ts";
import {
	type DraftEdit,
	fitsOneRecord,
	maxTextBytes,
	oversizedPath,
	stagingPlan,
	textBytes,
	wireEdits,
} from "../model/save-plan.ts";

const decoder = new TextDecoder("utf-8", { fatal: true });

export function allPages<T>(
	load: (after: string | undefined) => Promise<KnowledgePage<T>>,
) {
	return pages((after) => load(after ?? undefined));
}

/** Reads text through the chunked Download flow when it did not fit one result. */
export async function downloadText(
	server: WorkspaceClient,
	id: string,
	signal: AbortSignal,
) {
	const result = await server.download(id, false, signal);
	if (!result) throw new Error("The text could not be read.");
	return decoder.decode(await result.blob.arrayBuffer());
}

export async function fileText(
	server: WorkspaceClient,
	file: Pick<KnowledgeFile, "text" | "download">,
	signal: AbortSignal,
) {
	if (file.text !== null) return file.text;
	if (file.download) return downloadText(server, file.download, signal);
	throw new Error("The file has no readable text.");
}

export async function readText(
	server: WorkspaceClient,
	library: string,
	path: string,
	commit: string | undefined,
	signal: AbortSignal,
) {
	const file = await server.knowledge(
		"knowledge_read",
		{ library, path, ...(commit && { commit }) },
		signal,
	);
	return { file, text: await fileText(server, file, signal) };
}

async function stageText(
	server: WorkspaceClient,
	library: string,
	path: string,
	text: string,
) {
	const file = new File([text], baseName(path) || "text.md", {
		type: "text/plain",
	});
	return (await server.knowledgeUpload(library, "text", file)).id;
}

/** Builds one `knowledge_save`, staging large texts first; text never leaves as a second commit. */
export async function prepareSave(
	server: WorkspaceClient,
	library: string,
	base: string | null,
	edits: DraftEdit[],
	previous?: PendingSave,
): Promise<PendingSave> {
	const tooLarge = oversizedPath(edits);
	if (tooLarge) throw new Error(`${tooLarge} is larger than 512 KiB.`);
	const id = saveRequestId({ library, base, edits }, previous);
	const wrap = (changes: PendingSave["request"]["changes"]) => ({
		type: "knowledge_save",
		request: id,
		library,
		...(base !== null && { base }),
		changes,
	});
	const plan = stagingPlan(wrap, edits);
	if (!plan.fits)
		throw new Error(
			"This change is too large to save at once. Save fewer files.",
		);
	const staged = new Map<number, string>();
	for (const index of plan.stage) {
		const edit = edits[index];
		if (edit.op === "write")
			staged.set(index, await stageText(server, library, edit.path, edit.text));
	}
	const { type: _, ...request } = wrap(wireEdits(edits, staged));
	return { library, base, edits, request };
}

export function save(server: WorkspaceClient, pending: PendingSave) {
	return server.knowledge("knowledge_save", pending.request);
}

/** File content for a conflict resolution, staged when it would not fit one record. */
export async function resolutionContent(
	server: WorkspaceClient,
	library: string,
	id: string,
	path: string,
	current: string,
	text: string,
): Promise<KnowledgeContent> {
	if (textBytes(text) > maxTextBytes)
		throw new Error(`${path} is larger than 512 KiB.`);
	const content: KnowledgeContent = { type: "inline", text };
	const request = {
		type: "knowledge_resolve_file",
		id,
		path,
		current,
		resolution: { type: "content", content },
	};
	if (fitsOneRecord(request)) return content;
	return {
		type: "staged",
		upload: await stageText(server, library, path, text),
	};
}
