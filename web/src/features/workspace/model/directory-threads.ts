import type {
	Channel,
	Chat,
	WorkspaceDirectory,
} from "../../../lib/workspace/models.ts";

export type ThreadPatch = Partial<Pick<Chat, "title" | "channel" | "archived">>;

export function patchDirectoryThread(
	directory: WorkspaceDirectory,
	id: string,
	patch: ThreadPatch,
): WorkspaceDirectory {
	const chats = directory.chats.map((chat) =>
		chat.id === id ? { ...chat, ...patch } : chat,
	);
	if (!directory.conversations) return { ...directory, chats };
	const { archived, ...fields } = patch;
	const conversations = directory.conversations.map((c) =>
		c.id === id && c.channel !== null
			? {
					...c,
					...fields,
					archived: archived === undefined ? c.archived : !!archived,
				}
			: c,
	);
	return { ...directory, chats, conversations };
}

export function directoryThreads(channel: Channel, chats: Chat[]) {
	return chats.filter(
		(chat) =>
			chat.channel === channel.id && (channel.archived || !chat.archived),
	);
}
