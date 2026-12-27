import { useCallback, useEffect, useState } from "react";
import {
	collectPages,
	type Work,
	type Handoff,
} from "../../../lib/workspace/multi-agent.ts";
import { failure } from "../../../utils/report.ts";
import { unfinished } from "../model/routing.ts";
import { useAgents } from "./context.ts";

export function useWork(chat: string | null, agent: string | null, dm = false) {
	const { server, report } = useAgents();
	const [snapshot, setSnapshot] = useState<{
		server: typeof server;
		work: Work[];
		handoffs: Handoff[];
		chat: string | null;
		agent: string | null;
	}>();
	const [revision, bump] = useState(0);
	const reload = useCallback(() => bump((n) => n + 1), []);
	// biome-ignore lint/correctness/useExhaustiveDependencies: a successful mutation invalidates the previous poll.
	useEffect(() => {
		if (!agent && !chat) return;
		const controller = new AbortController();
		const { signal } = controller;
		let timer: number;
		async function poll() {
			try {
				if (!server.authorized) return;
				const rows = await collectPages((after) =>
					server.multi({ op: "work", agent, chat, after }, signal),
				);
				const proposals =
					dm && chat
						? await collectPages((after) =>
								server.multi({ op: "handoffs", dm: chat, after }, signal),
							)
						: undefined;
				if (!signal.aborted)
					setSnapshot({
						server,
						work: rows.items.filter(
							(w) =>
								(!chat || w.chat === chat) &&
								(!agent || w.agent === agent) &&
								unfinished(w),
						),
						handoffs: proposals?.items ?? [],
						chat,
						agent,
					});
			} catch (error) {
				if (!signal.aborted) {
					setSnapshot(undefined);
					report(failure(error));
				}
			} finally {
				if (!signal.aborted && server.authorized)
					timer = window.setTimeout(poll, 2500);
			}
		}
		void poll();
		return () => {
			controller.abort();
			clearTimeout(timer);
		};
	}, [agent, chat, dm, revision, server, report]);
	const current =
		snapshot?.chat === chat && snapshot.agent === agent ? snapshot : undefined;
	return {
		work:
			server.authorized && current?.server === server
				? current.work
				: undefined,
		handoffs: current?.handoffs ?? [],
		reload,
	};
}
