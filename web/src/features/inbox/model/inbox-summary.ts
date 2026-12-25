import type { InboxEvent } from "../../../lib/workspace/models.ts";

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
