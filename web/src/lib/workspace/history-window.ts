import type { Turn, TurnUpdate } from "./models.ts";

export type HistoryTurn = Omit<Turn, "updates"> & {
	order_seq: string;
	has_updates: boolean;
};
export type HistoryPage = {
	items: HistoryTurn[];
	older: string | null;
	since: string;
};
export type HistoryDelta = {
	type: "history_changes";
	items: HistoryTurn[];
	since: string;
	more: boolean;
};
export type HistoryWindow = {
	rows: HistoryTurn[];
	older: string | null;
	since: string;
	includesLatest: boolean;
};
export type ReceiptedTurn = Omit<Turn, "updates"> & { fresh: boolean };

const KiB = 1024;
const pageSize = 20;
const cachePages = 6;
const cacheBudget = 2048 * KiB;
const receiptBudget = 512 * KiB;
const viewRows = 8 * pageSize;
const viewBudget = 4096 * KiB;
const encoder = new TextEncoder();
const bytes = (value: unknown) => encoder.encode(JSON.stringify(value)).length;

// The server's insertion order can exceed JS's exact integer range.
function compareSequence(a: string, b: string) {
	const lengthDifference = a.length - b.length;
	if (lengthDifference !== 0) return lengthDifference;
	if (a === b) return 0;
	return a < b ? -1 : 1;
}
function validateItems(items: HistoryTurn[]) {
	if (
		items.length > pageSize ||
		new Set(items.map(({ id }) => id)).size !== items.length ||
		items.some(
			({ order_seq, has_updates }) =>
				typeof order_seq !== "string" ||
				!/^[1-9][0-9]{0,19}$/.test(order_seq) ||
				typeof has_updates !== "boolean",
		)
	)
		throw new Error("Invalid Noise history window.");
}

export function latestWindow(page: HistoryPage): HistoryWindow {
	validateItems(page.items);
	return {
		rows: page.items,
		older: page.older,
		since: page.since,
		includesLatest: true,
	};
}

function boundWindow(
	window: HistoryWindow,
	rows: HistoryTurn[],
): HistoryWindow {
	let size = 0;
	const limit = rows.findIndex((row, index) => {
		size += bytes(row) + 1;
		return index >= viewRows || size > viewBudget;
	});
	return limit < 0
		? { ...window, rows }
		: {
				...window,
				rows: rows.slice(0, limit),
				includesLatest: false,
			};
}

export function prependHistory(
	window: HistoryWindow,
	page: HistoryPage,
): HistoryWindow {
	validateItems(page.items);
	if (page.older !== null && page.older === window.older)
		throw new Error("Noise history did not advance its earlier-page cursor.");
	const seen = new Set(window.rows.map(({ id }) => id));
	const earlier = page.items.filter(({ id }) => !seen.has(id));
	return boundWindow({ ...window, older: page.older }, [
		...earlier,
		...window.rows,
	]);
}

export function applyHistoryChanges(
	window: HistoryWindow,
	delta: HistoryDelta,
): HistoryWindow {
	validateItems(delta.items);
	if (delta.more && delta.since === window.since)
		throw new Error("Noise history did not advance its change cursor.");
	const changes = new Map(delta.items.map((row) => [row.id, row]));
	const nextWindow = { ...window, since: delta.since };
	if (!changes.size) return nextWindow;
	const rows = window.rows.map((row) => {
		const change = changes.get(row.id);
		if (!change) return row;
		if (change.order_seq !== row.order_seq)
			throw new Error("Noise history changed a turn's insertion order.");
		changes.delete(row.id);
		return change;
	});
	if (window.includesLatest) {
		const tail = rows.at(-1)?.order_seq;
		rows.push(
			...[...changes.values()]
				.filter(
					({ order_seq }) =>
						tail === undefined || compareSequence(order_seq, tail) > 0,
				)
				.sort((a, b) => compareSequence(a.order_seq, b.order_seq)),
		);
	}
	return boundWindow(nextWindow, rows);
}

// One cache instance per authorized WorkspaceClient generation. Only projections
// and receipted owner rows are retained here, never live TurnUpdates or file bytes.
export class HistoryCache {
	#pages = new Map<string, { window: HistoryWindow; size: number }>();
	#pageBytes = 0;
	#receipts = new Map<
		string,
		{ chat: string; row: ReceiptedTurn; size: number }
	>();
	#receiptBytes = 0;

	get(chat: string) {
		const entry = this.#pages.get(chat);
		if (!entry) return;
		this.#pages.delete(chat);
		this.#pages.set(chat, entry);
		return entry.window;
	}
	put(chat: string, page: HistoryPage) {
		const window = latestWindow(page);
		this.#store(chat, window, bytes(window));
		return window;
	}
	advance(chat: string, since: string, delta: HistoryDelta) {
		const entry = this.#pages.get(chat);
		if (!entry || entry.window.since !== since) return;
		const window = applyHistoryChanges(entry.window, delta);
		const size = bytes(window);
		// The old cursor is valid only while its whole initial range is retained.
		// Ask for a new latest page instead of trimming away that boundary.
		if (window.rows.length > pageSize || size > 512 * KiB)
			this.invalidate(chat);
		else this.#store(chat, window, size);
	}
	#store(chat: string, window: HistoryWindow, size: number) {
		this.invalidate(chat);
		this.#pages.set(chat, { window, size });
		this.#pageBytes += size;
		while (this.#pages.size > cachePages || this.#pageBytes > cacheBudget) {
			const oldest = this.#pages.keys().next().value;
			if (oldest === undefined) break;
			this.invalidate(oldest);
		}
	}
	invalidate(chat: string) {
		const previous = this.#pages.get(chat);
		if (previous) {
			this.#pages.delete(chat);
			this.#pageBytes -= previous.size;
		}
	}
	recordReceipt(chat: string, row: ReceiptedTurn) {
		this.#deleteReceipt(row.id);
		const size = bytes(row);
		this.#receipts.set(row.id, { chat, row, size });
		this.#receiptBytes += size;
		while (
			this.#receipts.size > pageSize ||
			this.#receiptBytes > receiptBudget
		) {
			const oldest = this.#receipts.keys().next().value;
			if (oldest === undefined) break;
			this.#deleteReceipt(oldest);
		}
	}
	#deleteReceipt(id: string) {
		const previous = this.#receipts.get(id);
		if (previous) {
			this.#receipts.delete(id);
			this.#receiptBytes -= previous.size;
		}
	}
	receipts(chat: string) {
		return [...this.#receipts.values()]
			.filter((item) => item.chat === chat)
			.map(({ row }) => row);
	}
	reconcile(chat: string, turns: HistoryTurn[]) {
		for (const turn of turns)
			if (this.#receipts.get(turn.id)?.chat === chat)
				this.#deleteReceipt(turn.id);
	}
	clear() {
		this.#pages.clear();
		this.#pageBytes = 0;
		this.#receipts.clear();
		this.#receiptBytes = 0;
	}
}

export function retainLiveActivity(updates: TurnUpdate[]) {
	// Preserve live approval choices while retaining only a bounded recent activity tail.
	const keep = new Set<TurnUpdate>();
	let size = 0;
	for (const choicesOnly of [true, false]) {
		for (let index = updates.length - 1; index >= 0; index--) {
			const update = updates[index];
			if (choicesOnly && !update.choices?.length) continue;
			if (keep.has(update)) continue;
			const itemBytes = bytes(update);
			if (keep.size >= 24 || size + itemBytes > 256 * KiB) break;
			keep.add(update);
			size += itemBytes;
		}
	}
	return updates.filter((update) => keep.has(update));
}
