import type { Channel, Chat } from "../../../lib/workspace/models.ts";
export function directoryThreads(channel: Channel, chats: Chat[]) {
	return chats.filter(
		(chat) =>
			chat.channel === channel.id && (channel.archived || !chat.archived),
	);
}
