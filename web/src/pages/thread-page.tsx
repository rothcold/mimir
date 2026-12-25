import type { ComposerDraftProps } from "../features/composer/index.ts";
import { Conversation } from "../features/conversations/index.ts";
import type { BrowserAlerts, InboxState } from "../features/inbox/index.ts";
import {
	type Directory,
	directoryThreads,
} from "../features/workspace/index.ts";
import type { WorkspaceClient } from "../lib/workspace/client.ts";
import type { Channel, Chat, Profile } from "../lib/workspace/models.ts";
export function ThreadPage({
	chat,
	channel,
	directory,
	inbox,
	alerts,
	obscured,
	profile,
	config,
}: {
	chat: Chat;
	channel: Channel;
	directory: Directory;
	inbox: InboxState;
	alerts: BrowserAlerts;
	obscured: boolean;
	profile: Profile | undefined;
	config: ThreadWorkspace;
}) {
	const {
		server,
		drafts,
		report,
		mediaClient,
		attachmentDrafts,
		setAttachmentDrafts,
	} = config;
	const events = inbox.events?.filter((event) => event.chat === chat.id) ?? [];
	const index = directoryThreads(channel, directory.chats).findIndex(
		(item) => item.id === chat.id,
	);
	async function move(destination: string) {
		const moved = await server.call("move_thread", {
			id: chat.id,
			channel: destination,
		});
		directory.updateThread(moved.id, { channel: moved.channel });
		inbox.moveEvents(moved.id, moved.channel);
	}
	async function archive(archived: boolean) {
		const saved = await server.call("archive_thread", {
			id: chat.id,
			archived,
		});
		directory.updateThread(chat.id, { archived: saved.archived ? 1 : 0 });
	}
	async function rename(title: string) {
		const saved = await server.call("rename_thread", { id: chat.id, title });
		directory.updateThread(chat.id, { title: saved.title });
	}
	return (
		<Conversation
			events={events}
			unreadAtOpen={inbox.unreadAtOpen}
			alerts={alerts}
			obscured={obscured}
			onRead={inbox.onRead}
			chat={chat}
			sequence={index >= 0 ? String(index + 1).padStart(2, "0") : undefined}
			channel={channel}
			channels={directory.channels.filter((item) => !item.archived)}
			profile={profile}
			mediaClient={mediaClient}
			attachmentDrafts={attachmentDrafts}
			setAttachmentDrafts={setAttachmentDrafts}
			move={move}
			archive={archive}
			markRead={
				events.some((event) => event.unread)
					? () => void inbox.markRead(chat.id)
					: undefined
			}
			server={server}
			drafts={drafts}
			rename={rename}
			report={report}
		/>
	);
}

type ThreadWorkspace = ComposerDraftProps & { mediaClient: WorkspaceClient };
