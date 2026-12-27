import { useState, useEffect, useRef, useLayoutEffect } from "react";
import type { Result } from "../../../lib/workspace/multi-agent.ts";
import { failure } from "../../../utils/report.ts";
import { entryKey, isReply, mergeChanges } from "../model/routing.ts";
import { useAgents } from "./context.ts";

export function useAgentHistory(chat: string, newest?: string) {
	const { server, report } = useAgents();
	const [history, display] = useState<Result<"history">>();
	const latest = useRef(history);
	const [revision, bump] = useState(0);
	const [loading, setLoading] = useState(false);
	const feed = useRef<HTMLDivElement>(null);
	const follow = useRef(true);
	const anchor = useRef<{ height: number; top: number } | null>(null);
	const jump = useRef(false);
	const entries = history?.items ?? [];
	useLayoutEffect(() => {
		const el = feed.current;
		if (!el || !history) return;
		if (jump.current) {
			jump.current = false;
			const target = el.querySelector<HTMLElement>("[data-unread=true]");
			target?.focus({ preventScroll: true });
			target?.scrollIntoView({ block: "start" });
		} else if (anchor.current) {
			el.scrollTop =
				anchor.current.top + el.scrollHeight - anchor.current.height;
			anchor.current = null;
		} else if (follow.current) el.scrollTop = el.scrollHeight;
	}, [history]);
	// biome-ignore lint/correctness/useExhaustiveDependencies: a new notice, send or pagination triggers an immediate read.
	useEffect(() => {
		if (loading || !server.authorized) return;
		const controller = new AbortController();
		const { signal } = controller;
		let timer: number;
		async function poll() {
			try {
				let view = latest.current;
				if (view) {
					const seen = new Set<string>();
					while (true) {
						const delta: Result<"changes" | "reset"> = await server.multi(
							{ op: "changes", chat, since: view.revision },
							signal,
						);
						if (delta.op === "reset") {
							view = undefined;
							break;
						}
						if (delta.more && seen.has(delta.revision))
							throw new Error("History refresh did not advance.");
						seen.add(delta.revision);
						if (delta.revision !== view.revision || delta.items.length)
							view = {
								...view,
								items: mergeChanges(view.items, delta.items),
								revision: delta.revision,
							};
						if (!delta.more) break;
					}
				}
				if (!view) {
					view = await server.multi(
						{ op: "history", chat, older: null },
						signal,
					);
					const wanted = latest.current?.items.length ?? 0;
					while (view.older !== null && view.items.length < wanted) {
						const page: Result<"history"> = await server.multi(
							{ op: "history", chat, older: view.older },
							signal,
						);
						if (page.older === view.older)
							throw new Error("History did not advance.");
						view = {
							...view,
							older: page.older,
							items: [...page.items, ...view.items],
						};
					}
				}
				if (!signal.aborted) {
					latest.current = view;
					display(view);
				}
			} catch (e) {
				if (!signal.aborted) report(failure(e));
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
	}, [server, report, chat, newest, revision, loading]);
	async function older(unread?: ReadonlySet<string>) {
		if (loading || !history) return;
		setLoading(true);
		follow.current = false;
		try {
			let view = history;
			const seen = new Set<string>();
			while (view.older !== null) {
				if (
					unread &&
					view.items.filter((e) => isReply(e) && unread.has(e.id)).length ===
						unread.size
				)
					break;
				if (seen.has(view.older)) throw new Error("History did not advance.");
				seen.add(view.older);
				const page: Result<"history"> = await server.multi({
					op: "history",
					chat,
					older: view.older,
				});
				const keys = new Set(view.items.map(entryKey));
				view = {
					...view,
					items: [
						...page.items.filter((e) => !keys.has(entryKey(e))),
						...view.items,
					],
					older: page.older,
				};
				if (!unread) break;
			}
			if (!feed.current) return;
			if (unread) jump.current = true;
			else
				anchor.current = {
					height: feed.current.scrollHeight,
					top: feed.current.scrollTop,
				};
			latest.current = { ...view };
			display(latest.current);
		} catch (e) {
			report(failure(e));
		} finally {
			setLoading(false);
		}
	}
	return {
		feed,
		entries,
		loaded: !!history,
		more: !!history?.older,
		loading,
		older,
		onScroll() {
			const el = feed.current;
			if (el)
				follow.current = el.scrollHeight - el.clientHeight - el.scrollTop < 48;
		},
		sent() {
			follow.current = true;
			bump((n) => n + 1);
		},
	};
}
