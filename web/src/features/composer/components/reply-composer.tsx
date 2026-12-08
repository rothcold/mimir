import { useEffect, useRef } from "react";
import { useSubmit } from "../../../hooks/use-submit.ts";
import type { Chat, Turn } from "../../../lib/workspace/models.ts";
import { attachmentDraft } from "../../media/index.ts";
import type { ComposerDraftProps } from "../model/composer-draft-props.ts";
import { replyDraft, requestFor } from "../model/draft.ts";
import { literalDraft, saveComposerDraft } from "../model/draft-storage.ts";
import { ComposerActions, sendableDraft } from "./composer-actions.tsx";
import {
	ComposerEditor,
	type ComposerEditorHandle,
} from "./composer-editor.tsx";
export function ReplyComposer({
	chat,
	server,
	drafts,
	turns,
	verifiedHistory,
	attachmentDrafts,
	setAttachmentDrafts,
	report,
	sent,
}: ComposerDraftProps & {
	chat: Chat;
	turns: (Turn & { receipt?: boolean })[] | null;
	verifiedHistory: boolean;
	sent: (kind: "turn" | "approval") => void;
}) {
	const editor = useRef<ComposerEditorHandle>(null);
	const { busy, submit } = useSubmit(report);
	const files = attachmentDraft(
		attachmentDrafts,
		setAttachmentDrafts,
		chat.id,
		server,
		report,
	);
	const localDraft = drafts.get(chat.id);
	const foundPrevious =
		verifiedHistory &&
		!!localDraft &&
		turns?.some(
			(turn) => turn.receipt === undefined && turn.id === localDraft.id,
		);
	useEffect(() => {
		if (!foundPrevious || drafts.get(chat.id) !== localDraft) return;
		drafts.delete(chat.id);
		setAttachmentDrafts((all) => ({ ...all, [chat.id]: [] }));
		editor.current?.clear();
		report("Your previous send was saved. It was not sent again.");
	}, [chat.id, drafts, foundPrevious, localDraft, report, setAttachmentDrafts]);
	const blocked = !turns || busy;
	return (
		<form
			id="compose"
			method="post"
			onSubmit={submit(async (form) => {
				const text = drafts.get(chat.id)?.text ?? "";
				if (blocked || !sendableDraft(text, files)) return;
				const draft = requestFor(text, drafts.get(chat.id) ?? null, files.ids);
				saveComposerDraft(
					drafts,
					chat.id,
					draft,
					literalDraft(drafts.get(chat.id)),
				);
				const kind = await server.send(
					chat.id,
					draft,
					files.entries.flatMap(({ item }) => (item ? [item] : [])),
				);
				// A reopened composer may still hold this draft. Leave the entire request
				// intact so its explicit retry keeps the same ID and attachments.
				if (!form.isConnected || drafts.get(chat.id) !== draft) return;
				drafts.delete(chat.id);
				files.clear();
				editor.current?.clear();
				sent(kind);
			})}
		>
			<span className="dock-label">Reply</span>
			<ComposerEditor
				id="text"
				ref={editor}
				server={server}
				canSuggestApproval={(choice) => {
					const approval = drafts.get(chat.id)?.approval;
					return Boolean(
						approval &&
							turns?.some((turn) =>
								turn.updates.some(
									(item) =>
										item.id === approval && item.choices?.includes(choice),
								),
							),
					);
				}}
				label="Your message"
				placeholder="Write a reply…"
				initialMarkdown={drafts.get(chat.id)?.text ?? ""}
				initialLiteralContent={literalDraft(drafts.get(chat.id))}
				onMarkdownChange={(value, literalContent) => {
					if (value)
						saveComposerDraft(
							drafts,
							chat.id,
							replyDraft(value, drafts.get(chat.id) ?? null, turns ?? []),
							literalContent,
						);
					else drafts.delete(chat.id);
				}}
				blocked={blocked}
				hasAttachments={files.ids.length > 0}
				actions={(limit, formatToggle) => (
					<ComposerActions
						files={files}
						busy={busy}
						blocked={blocked}
						limit={limit}
						formatToggle={formatToggle}
						mode="reply"
					/>
				)}
			/>
		</form>
	);
}
