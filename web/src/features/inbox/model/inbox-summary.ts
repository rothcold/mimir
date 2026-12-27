import type {
	InboxEvent,
	WorkspaceDirectory,
} from "../../../lib/workspace/models.ts";

export function inboxSummary(events: InboxEvent[] | null) {
	const latest = new Map<string, InboxEvent>();
	const unread = new Map<string, number>();
	let total = 0;
	// The first occurrence in the newest-first feed fixes both preview and position.
	for (const event of events ?? []) {
		if (!latest.has(event.chat)) latest.set(event.chat, event);
		if (event.unread) unread.set(event.chat, (unread.get(event.chat) ?? 0) + 1);
		total += event.unread;
	}
	return { latest: events && [...latest.values()], unread, total };
}

export function inboxLabels(directory: WorkspaceDirectory) {
	const channels = new Map(directory.channels.map((c) => [c.id, c.name]));
	const chats = new Map(directory.chats.map((c) => [c.id, c]));
	const conversations = new Map(directory.conversations?.map((c) => [c.id, c]));
	const agents = new Map(directory.roster?.items.map((a) => [a.id, a]));
	return (event: InboxEvent) => {
		const chat = chats.get(event.chat);
		const conversation = conversations.get(event.chat);
		const dm = conversation?.dm;
		const peer = dm ? agents.get(dm) : undefined;
		const responder = event.agent && agents.get(event.agent);
		const category = dm
			? "Direct messages"
			: channels.get(chat?.channel ?? event.channel);
		// Inbox can arrive before the directory or a newly created conversation.
		let title =
			peer?.display_name ||
			chat?.title ||
			conversation?.title ||
			event.title ||
			"Conversation";
		if (responder) {
			const name = `${responder.display_name} @${responder.username}${responder.status === "deleted" ? " · Deleted agent" : ""}`;
			title = responder.id === dm ? name : `${title} · ${name}`;
		}
		return { category, title };
	};
}
