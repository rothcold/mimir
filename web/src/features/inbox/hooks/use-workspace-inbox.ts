import { useCallback, useEffect, useMemo, useState } from "react";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type { InboxEvent } from "../../../lib/workspace/models.ts";
import { failure, type Report } from "../../../utils/report.ts";
import { inboxSummary } from "../model/inbox-summary.ts";
import type { BrowserAlerts } from "./use-browser-alerts.ts";
export function useWorkspaceInbox(
	server: WorkspaceClient,
	report: Report,
	alerts: BrowserAlerts,
	thread?: string,
) {
	const [events, setEvents] = useState<InboxEvent[] | null>(null);
	// Only the first successful poll of this visit supplies its markers. The
	// previous poll can predate a new reply or a read on another device.
	const [visit, setVisit] = useState<{
		thread?: string;
		unread?: ReadonlySet<string>;
	}>({ thread });
	if (visit.thread !== thread) setVisit({ thread });
	const [revision, refresh] = useState(0);
	const { capture, fresh } = alerts;
	// biome-ignore lint/correctness/useExhaustiveDependencies: explicit reads invalidate the inbox revision
	useEffect(() => {
		let active = true;
		let timer: number;
		async function poll() {
			try {
				const rows = await server.inbox();
				if (active) {
					capture(rows);
					setEvents(rows);
					if (thread)
						setVisit((current) => {
							if (current.thread !== thread || current.unread) return current;
							const unread = new Set(
								rows
									.filter((e) => e.chat === thread && e.unread)
									.map((e) => e.request),
							);
							return { thread, unread };
						});
				}
			} catch (e) {
				if (active) {
					report(failure(e));
				}
			} finally {
				if (active) timer = window.setTimeout(poll, 4000);
			}
		}
		void poll();
		return () => {
			active = false;
			clearTimeout(timer);
		};
	}, [server, report, revision, capture, thread]);
	const onRead = useCallback(
		async (id: string, chat: string) => {
			try {
				if (server.multiAgent)
					await server.multi({ op: "read", chat, delivery: id });
				else await server.call("read_reply", { chat, id });
				fresh.current.delete(id);
				setEvents(
					(rows) =>
						rows?.map((e) =>
							e.chat === chat && e.request === id ? { ...e, unread: 0 } : e,
						) ?? null,
				);
				refresh((n) => n + 1);
				return true;
			} catch (e) {
				report(failure(e));
				return false;
			}
		},
		[server, report, fresh],
	);
	async function markRead(id: string) {
		try {
			if (server.multiAgent)
				await server.multi({ op: "read_thread", chat: id });
			else await server.call("read_thread", { chat: id });
			setEvents(
				(rows) =>
					rows?.map((e) => (e.chat === id ? { ...e, unread: 0 } : e)) ?? null,
			);
			refresh((n) => n + 1);
		} catch (e) {
			report(failure(e));
		}
	}
	function moveEvents(chat: string, channel: string) {
		setEvents(
			(list) =>
				list?.map((event) =>
					event.chat === chat ? { ...event, channel } : event,
				) ?? null,
		);
		refresh((n) => n + 1);
	}
	const summary = useMemo(() => inboxSummary(events), [events]);
	return {
		events,
		summary,
		unreadAtOpen: visit.unread,
		onRead,
		markRead,
		moveEvents,
	};
}
export type InboxState = ReturnType<typeof useWorkspaceInbox>;
