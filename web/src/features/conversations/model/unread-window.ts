import {
	type HistoryPage,
	type HistoryWindow,
	latestWindow,
	prependHistory,
} from "../../../lib/workspace/history-window.ts";

// Inbox delivery order can differ from thread order (late finals). Search newest
// to oldest without mounting intermediate pages or sending receipts for them.
export async function unreadWindow(
	unread: ReadonlySet<string>,
	read: (older?: string) => Promise<HistoryPage>,
) {
	const missing = new Set(unread);
	const cursors = new Set<string>();
	let page = await read();
	let window = latestWindow(page);
	let earliest: HistoryWindow | undefined;
	for (;;) {
		for (const row of page.items) {
			if (row.answer !== null && missing.delete(row.id)) earliest = window;
		}
		if (!missing.size || !page.older) return earliest;
		if (cursors.has(page.older)) throw new Error("Repeated history cursor.");
		cursors.add(page.older);
		page = await read(page.older);
		window = prependHistory(window, page);
	}
}
