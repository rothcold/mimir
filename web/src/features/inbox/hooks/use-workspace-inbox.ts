import { useCallback, useEffect, useState } from "react";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type { InboxEvent } from "../../../lib/workspace/models.ts";
import { failure, type Report } from "../../../utils/report.ts";
import type { BrowserAlerts } from "./use-browser-alerts.ts";
export function useWorkspaceInbox(
	server: WorkspaceClient,
	report: Report,
	alerts: BrowserAlerts,
) {
	const [events, setEvents] = useState<InboxEvent[] | null>(null);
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
	}, [server, report, revision, capture]);
	const onRead = useCallback(
		async (id: string, chat: string) => {
			try {
				await server.call("read_reply", { chat, id });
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
			await server.call("read_thread", { chat: id });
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
	return { events, onRead, markRead, moveEvents };
}
export type InboxState = ReturnType<typeof useWorkspaceInbox>;
