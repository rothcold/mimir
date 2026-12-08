import type { InboxState } from "../hooks/use-workspace-inbox.ts";
export function unreadCounts(events: InboxState["events"]) {
	const unread = new Map<string, number>();
	let total = 0;
	for (const event of events ?? []) {
		if (event.unread) unread.set(event.chat, (unread.get(event.chat) ?? 0) + 1);
		total += event.unread;
	}
	return { unread, total };
}
