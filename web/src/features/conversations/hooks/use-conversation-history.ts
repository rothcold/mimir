import { useEffect, useState } from "react";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type { Turn } from "../../../lib/workspace/models.ts";
import { failure, type Report } from "../../../utils/report.ts";
import { pending } from "../model/pending.ts";
export function useConversationHistory(
	enabled: boolean,
	chat: string,
	server: WorkspaceClient,
	report: Report,
	newest?: string,
) {
	const [turns, setTurns] = useState<Turn[] | null>(null);
	const [revision, reload] = useState(0);
	// biome-ignore lint/correctness/useExhaustiveDependencies: each successful POST invalidates the current history revision
	useEffect(() => {
		if (!enabled) return;
		const controller = new AbortController();
		let timer: number | undefined;
		let reading = false;
		let unsettled = true;
		const active = () => !controller.signal.aborted && !server.signal.aborted;
		async function read() {
			if (reading || !active()) return;
			reading = true;
			try {
				const rows = await server.history(chat, controller.signal);
				if (!active()) return;
				unsettled = pending(rows);
				setTurns(rows);
			} catch (e) {
				if (active()) report(failure(e));
			} finally {
				reading = false;
				// A Native enqueue or another browser's turn can change an otherwise settled
				// thread without producing an Inbox event. Only poll settled foreground detail.
				if (active() && (unsettled || document.visibilityState === "visible"))
					timer = window.setTimeout(read, unsettled ? 1500 : 4500);
			}
		}
		function onVisibility() {
			if (document.visibilityState === "visible") {
				clearTimeout(timer);
				void read();
			} else if (!unsettled) clearTimeout(timer);
		}
		document.addEventListener("visibilitychange", onVisibility);
		void read();
		return () => {
			controller.abort();
			clearTimeout(timer);
			document.removeEventListener("visibilitychange", onVisibility);
		};
	}, [enabled, chat, server, report, revision, newest]);
	return { turns, invalidate: () => reload((n) => n + 1) };
}
