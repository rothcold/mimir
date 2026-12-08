import type { RefObject } from "react";
import type { useSubmit } from "../../../hooks/use-submit.ts";
import { message } from "../../../lib/workspace/client.ts";
import type { Channel, Chat } from "../../../lib/workspace/models.ts";
import { attachmentDraft } from "../../media/index.ts";
import type { ComposerDraftProps } from "../model/composer-draft-props.ts";
import { requestFor } from "../model/draft.ts";
import { literalDraft, saveComposerDraft } from "../model/draft-storage.ts";
import { ComposerActions, sendableDraft } from "./composer-actions.tsx";
import {
	ComposerEditor,
	type ComposerEditorHandle,
} from "./composer-editor.tsx";

type CategoryLocation = {
	workspace: RefObject<HTMLDivElement | null>;
	navigationRevision: RefObject<number>;
	firstMessage: RefObject<ComposerEditorHandle | null>;
};

type FirstMessageProps = ComposerDraftProps & {
	channel: Channel;
	submission: ReturnType<typeof useSubmit>;
	navigation: CategoryLocation;
	recordThread: (thread: Omit<Chat, "archived">) => void;
};

export function NewThreadComposer({
	channel,
	server,
	report,
	drafts,
	attachmentDrafts,
	setAttachmentDrafts,
	submission,
	navigation,
	recordThread,
}: FirstMessageProps) {
	const { busy, submit } = submission;
	const { workspace, navigationRevision, firstMessage } = navigation;
	const key = `start/${channel.id}`;
	const firstFiles = attachmentDraft(
		attachmentDrafts,
		setAttachmentDrafts,
		key,
		server,
		report,
	);
	return (
		<form
			data-category={channel.id}
			id="create"
			method="post"
			onSubmit={submit(async () => {
				const text = drafts.get(key)?.text ?? "";
				if (!sendableDraft(text, firstFiles)) return;
				const route = location.hash;
				const submittedAt = navigationRevision.current;
				const draft = requestFor(text, drafts.get(key) ?? null, firstFiles.ids);
				saveComposerDraft(drafts, key, draft, literalDraft(drafts.get(key)));
				const thread = await server.call("start_thread", {
					message: message(draft),
					channel: channel.id,
				});
				if (!workspace.current?.isConnected) return;
				recordThread(thread);
				server.recordTurnReceipt(
					thread.id,
					draft,
					firstFiles.entries.flatMap(({ item }) => (item ? [item] : [])),
					thread,
				);
				if (drafts.get(key) !== draft) return;
				drafts.delete(key);
				firstFiles.clear();
				if (
					workspace.current.querySelector<HTMLElement>("#create")?.dataset
						.category === channel.id
				)
					firstMessage.current?.clear();
				// A round trip through another thread can return to the submitted hash.
				if (
					navigationRevision.current === submittedAt &&
					location.hash === route
				)
					location.hash = thread.id;
			})}
		>
			<span className="dock-label">New thread</span>
			<ComposerEditor
				id="first-message"
				ref={firstMessage}
				server={server}
				label={`New thread in ${channel.name}`}
				placeholder="Write the first message for a new thread…"
				initialMarkdown={drafts.get(key)?.text ?? ""}
				initialLiteralContent={literalDraft(drafts.get(key))}
				onMarkdownChange={(value, literalContent) => {
					if (value)
						saveComposerDraft(
							drafts,
							key,
							requestFor(value, drafts.get(key) ?? null),
							literalContent,
						);
					else drafts.delete(key);
				}}
				blocked={busy}
				hasAttachments={firstFiles.ids.length > 0}
				actions={(limit, formatToggle) => (
					<ComposerActions
						files={firstFiles}
						busy={busy}
						blocked={busy}
						limit={limit}
						formatToggle={formatToggle}
						mode="start"
					/>
				)}
			/>
		</form>
	);
}
