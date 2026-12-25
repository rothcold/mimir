import { useCallback, useEffect, useRef, useState } from "react";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import {
	applyHistoryChanges,
	type HistoryTurn,
	type HistoryWindow,
	prependHistory,
	type ReceiptedTurn,
} from "../../../lib/workspace/history-window.ts";
import type { Turn, TurnUpdate } from "../../../lib/workspace/models.ts";
import type { Report } from "../../../utils/report.ts";
import { unreadWindow } from "../model/unread-window.ts";

export type WindowTurn = Turn & { has_updates?: boolean; receipt?: boolean };
type HistoryView = {
	window?: HistoryWindow;
	receipts: ReceiptedTurn[];
	verified: boolean;
	loadingOlder: boolean;
	findingUnread: boolean;
};
type PendingRead = "latest" | "changes" | "older" | "unread";
type ReaderControls = {
	refresh(): void;
	showLatest(): void;
	loadOlder(beforePrepend: () => void): void;
	findUnread(ids: ReadonlySet<string>, found: () => void): void;
	receipt(): void;
};

function initialView(
	server: WorkspaceClient,
	chat: string,
	enabled: boolean,
): HistoryView {
	return {
		window: enabled ? server.historyCache.get(chat) : undefined,
		receipts: enabled ? server.historyCache.receipts(chat) : [],
		verified: false,
		loadingOlder: false,
		findingUnread: false,
	};
}

function historyEffect(
	server: WorkspaceClient,
	chat: string,
	publish: (view: HistoryView) => void,
	report: Report,
) {
	const interest = new AbortController();
	const { signal } = interest;
	const cache = server.historyCache;
	let window = cache.get(chat);
	let verified = false;
	let timer: ReturnType<typeof setTimeout>;
	let running: PendingRead | undefined;
	let showLatest = !window;
	let refresh = true;
	let beforePrepend: (() => void) | undefined;
	let seek: { ids: ReadonlySet<string>; found: () => void } | undefined;
	const active = () => !signal.aborted && !server.signal.aborted;
	const emit = () => {
		if (active())
			publish({
				window,
				verified,
				loadingOlder: beforePrepend !== undefined,
				findingUnread: seek !== undefined,
				receipts: cache.receipts(chat),
			});
	};
	function schedule(delay: number) {
		clearTimeout(timer);
		if (active() && !running) timer = setTimeout(read, delay);
	}
	async function read() {
		if (!active() || running) return;
		if (seek) running = "unread";
		else if (showLatest || !window) running = "latest";
		else if (beforePrepend && window.older) running = "older";
		else running = "changes";
		if (running !== "older") refresh = false;
		if (running === "latest") showLatest = false;
		try {
			if (running === "unread" && seek) {
				const next = await unreadWindow(seek.ids, (older) => {
					if (!seek || !active())
						throw new DOMException("Cancelled", "AbortError");
					return server.latestHistory(chat, signal, older);
				});
				if (!active() || !seek) return;
				if (!next) return report("The unread reply is no longer available.");
				window = next;
				verified = true;
				cache.reconcile(chat, next.rows);
				seek.found();
			} else if (running === "older" && window?.older) {
				const page = await server.latestHistory(chat, signal, window.older);
				if (!active() || showLatest || !beforePrepend) return;
				const next = prependHistory(window, page);
				beforePrepend?.();
				window = next;
				cache.reconcile(chat, page.items);
			} else if (running === "latest" || !window) {
				const page = await server.latestHistory(chat, signal);
				if (!active()) return;
				window = cache.put(chat, page);
				cache.reconcile(chat, page.items);
				verified = true;
			} else {
				const result = await server.historyChanges(chat, window.since, signal);
				if (!active() || showLatest) return;
				if (result.type === "history_reset") {
					cache.invalidate(chat);
					window = undefined;
					verified = false;
					showLatest = true;
					beforePrepend = undefined;
				} else {
					const since = window.since;
					window = applyHistoryChanges(window, result);
					cache.advance(chat, since, result);
					cache.reconcile(chat, result.items);
					verified = verified || !result.more;
					refresh ||= result.more;
				}
			}
		} catch (error) {
			if (active() && (running !== "unread" || seek))
				report(
					error instanceof Error ? error.message : "Could not read history.",
				);
		} finally {
			if (running === "older") beforePrepend = undefined;
			if (running === "unread") seek = undefined;
			running = undefined;
			if (beforePrepend && !window?.older) beforePrepend = undefined;
			emit();
			const unsettled =
				!window || pendingWindow(window) || cache.receipts(chat).length > 0;
			if (seek || beforePrepend || showLatest || refresh) schedule(0);
			else if (unsettled || document.visibilityState === "visible")
				schedule(unsettled ? 1500 : 4500);
		}
	}
	function onVisibility() {
		if (document.visibilityState === "visible") {
			refresh = true;
			schedule(0);
		} else if (window && !pendingWindow(window) && !cache.receipts(chat).length)
			clearTimeout(timer);
	}
	document.addEventListener("visibilitychange", onVisibility);
	schedule(0);
	return {
		controls: {
			refresh() {
				refresh = true;
				schedule(0);
			},
			findUnread(ids, found) {
				if (seek || running === "unread") return;
				seek = { ids, found };
				beforePrepend = undefined;
				emit();
				schedule(0);
			},
			showLatest() {
				if (seek) {
					seek = undefined;
					emit();
				}
				if (
					running === "latest" ||
					showLatest ||
					(window?.includesLatest && !beforePrepend)
				)
					return;
				showLatest = true;
				beforePrepend = undefined;
				emit();
				schedule(0);
			},
			loadOlder(before: () => void) {
				if (!window?.older || beforePrepend || showLatest || seek) return;
				beforePrepend = before;
				emit();
				schedule(0);
			},
			receipt() {
				seek = undefined;
				beforePrepend = undefined;
				if (window && !window.includesLatest) {
					window = undefined;
					verified = false;
					showLatest = true;
				}
				emit();
				refresh = true;
				schedule(0);
			},
		} satisfies ReaderControls,
		close() {
			interest.abort();
			clearTimeout(timer);
			document.removeEventListener("visibilitychange", onVisibility);
		},
	};
}

function pendingWindow(window: HistoryWindow) {
	return window.rows.some(
		({ state }) => state !== "answered" && state !== "released",
	);
}
const emptyRows: HistoryTurn[] = [];
function liveTurn(row: HistoryTurn) {
	return row.state === "accepted" || row.state === "reserved";
}
type Activity = { row: HistoryTurn; updates: TurnUpdate[]; generation: number };
function useActivity(
	server: WorkspaceClient,
	chat: string,
	rows: HistoryTurn[],
	visible: string[],
	opened: string | undefined,
	generation: number,
	report: Report,
) {
	const [result, setResult] = useState<Map<string, Activity>>(() => new Map());
	const last = useRef(result);
	const detail = rows.find(
		({ has_updates, id }) => has_updates && id === opened,
	);
	const live = rows.find(
		(row) => row.has_updates && visible.includes(row.id) && liveTurn(row),
	);
	useEffect(() => {
		const interest = new AbortController();
		const { signal } = interest;
		let timer: ReturnType<typeof setTimeout>;
		const active = () => !signal.aborted && !server.signal.aborted;
		const requested: HistoryTurn[] = [];
		if (live) requested.push(live);
		if (detail && detail !== live) requested.push(detail);
		const retained = new Map<string, Activity>();
		for (const row of requested) {
			const existing = last.current.get(row.id);
			if (existing?.row === row && !liveTurn(row))
				retained.set(row.id, existing);
		}
		const publish = () => {
			last.current = new Map(retained);
			setResult(last.current);
		};
		publish();
		async function read() {
			for (const row of requested) {
				if (!active()) return;
				if (retained.has(row.id) && !liveTurn(row)) continue;
				try {
					const details = await server.historyActivity(chat, row.id, signal);
					if (!active()) return;
					retained.set(row.id, { row, updates: details, generation });
					publish();
				} catch (error) {
					if (!active()) return;
					if (retained.delete(row.id)) publish();
					report(
						error instanceof Error
							? error.message
							: "Could not read turn activity.",
					);
				}
			}
			if (active() && live) timer = setTimeout(read, 1500);
		}
		if (requested.length) timer = setTimeout(read, 0);
		return () => {
			interest.abort();
			clearTimeout(timer);
		};
	}, [server, chat, detail, live, generation, report]);
	return result;
}

export function useHistoryWindow(
	enabled: boolean,
	chat: string,
	server: WorkspaceClient,
	report: Report,
	newest?: string,
) {
	const [view, setView] = useState(() => initialView(server, chat, enabled));
	const reader = useRef<ReaderControls>(undefined);
	const [visible, setVisible] = useState<string[]>([]);
	const [opened, setOpened] = useState<string>();
	const [activityGeneration, invalidateActivity] = useState(0);
	const activity = useActivity(
		server,
		chat,
		view.verified ? (view.window?.rows ?? emptyRows) : emptyRows,
		visible,
		opened,
		activityGeneration,
		report,
	);
	useEffect(() => {
		if (!enabled) return;
		const reading = historyEffect(server, chat, setView, report);
		reader.current = reading.controls;
		return () => {
			reader.current = undefined;
			reading.close();
		};
	}, [enabled, server, chat, report]);
	useEffect(() => {
		if (newest) reader.current?.refresh();
	}, [newest]);
	const rows = view.window?.rows ?? emptyRows;
	const showReceipts = !view.window || view.window.includesLatest;
	const confirmed = new Set(rows.map(({ id }) => id));
	let turns: WindowTurn[] | null = null;
	if (view.window || view.receipts.length) {
		turns = rows.map((row) => {
			const details = activity.get(row.id);
			return {
				...row,
				updates:
					view.verified &&
					details?.row === row &&
					(!liveTurn(row) || details.generation === activityGeneration)
						? details.updates
						: [],
			};
		});
		if (showReceipts) {
			for (const { fresh, ...row } of view.receipts) {
				if (!confirmed.has(row.id))
					turns.push({ ...row, updates: [], receipt: fresh });
			}
		}
	}
	const observeVisible = useCallback(
		(ids: string[]) =>
			setVisible((previous) =>
				previous.length === ids.length &&
				previous.every((id, index) => id === ids[index])
					? previous
					: ids,
			),
		[],
	);
	const showLatest = useCallback(() => reader.current?.showLatest(), []);
	return {
		turns,
		verified: view.verified,
		hasOlder: Boolean(view.window?.older),
		atLatest: view.window?.includesLatest ?? true,
		loadingOlder: view.loadingOlder,
		findingUnread: view.findingUnread,
		findUnread: (ids: ReadonlySet<string>, found: () => void) =>
			reader.current?.findUnread(ids, found),
		loadOlder: (before: () => void) => reader.current?.loadOlder(before),
		showLatest,
		sent: () => reader.current?.receipt(),
		invalidate: () => {
			invalidateActivity((value) => value + 1);
			reader.current?.refresh();
		},
		setVisible: observeVisible,
		openedActivity: opened,
		toggleActivity: (id: string) =>
			setOpened((previous) => (previous === id ? undefined : id)),
	};
}
