import { Button } from "../../../components/ui/button.tsx";
import {
	type RefObject,
	useEffect,
	useLayoutEffect,
	useRef,
	useState,
} from "react";
import type {
	useHistoryWindow,
	WindowTurn,
} from "../hooks/use-history-window.ts";
import {
	type TurnActions,
	TurnArticle,
	type TurnArticleContext,
} from "./turn-article.tsx";

type WindowHistory = ReturnType<typeof useHistoryWindow>;
type TurnAnchor = { id: string; offset: number };
function anchorTurn(timeline: HTMLDivElement): TurnAnchor | undefined {
	const top = timeline.getBoundingClientRect().top;
	for (const row of timeline.querySelectorAll<HTMLElement>("[data-turn]")) {
		const bounds = row.getBoundingClientRect();
		if (bounds.bottom > top && row.dataset.turn)
			return { id: row.dataset.turn, offset: bounds.top - top };
	}
}

export function TurnTimeline({
	turns,
	follow,
	onUnreadJump,
	workspace,
	actions,
	history,
}: {
	turns: WindowTurn[] | null;
	follow: RefObject<boolean>;
	onUnreadJump?: () => void;
	workspace: TurnArticleContext;
	actions: TurnActions;
	history?: WindowHistory;
}) {
	const timeline = useRef<HTMLDivElement>(null);
	const before = useRef<TurnAnchor>(undefined);
	const previousTop = useRef(0);
	const [following, setFollowing] = useState(true);
	const atLatest = history?.atLatest;
	const readLatest = history?.showLatest;
	useEffect(() => {
		if (atLatest === false && follow.current) readLatest?.();
	}, [atLatest, follow, readLatest]);
	const setVisible = history?.setVisible;
	const turnIds = history && turns?.map(({ id }) => id).join(" ");
	// Reobserve newly mounted rows, not versions of the same turn.
	useEffect(() => {
		const root = timeline.current;
		if (!root || !setVisible) return;
		const visible = new Set<string>();
		const observer = new IntersectionObserver(
			(entries) => {
				for (const entry of entries) {
					const id = (entry.target as HTMLElement).dataset.turn;
					if (id && entry.isIntersecting) visible.add(id);
					else if (id) visible.delete(id);
				}
				setVisible([...visible].sort());
			},
			{ root },
		);
		for (const row of root.querySelectorAll("[data-turn]"))
			observer.observe(row);
		if (!turnIds) setVisible([]);
		return () => observer.disconnect();
	}, [turnIds, setVisible]);
	useLayoutEffect(() => {
		const el = timeline.current;
		if (!el) return;
		if (!turns) {
			follow.current = true;
			setFollowing(true);
		}
		const anchor = before.current;
		before.current = undefined;
		if (onUnreadJump) {
			const reply = el.querySelector<HTMLElement>(
				".assistant-turn[data-unread]",
			);
			if (reply) {
				reply.focus({ preventScroll: true });
				el.scrollTop +=
					reply.getBoundingClientRect().top -
					el.getBoundingClientRect().top -
					8;
				follow.current =
					el.scrollHeight - el.scrollTop - el.clientHeight <= 1 &&
					atLatest !== false;
				setFollowing(follow.current);
			}
			onUnreadJump();
		} else if (anchor) {
			const row = Array.from(
				el.querySelectorAll<HTMLElement>("[data-turn]"),
			).find((node) => node.dataset.turn === anchor.id);
			if (row)
				el.scrollTop +=
					row.getBoundingClientRect().top -
					el.getBoundingClientRect().top -
					anchor.offset;
		} else if (turns && follow.current && atLatest !== false) {
			if (!following) setFollowing(true);
			el.scrollTop = el.scrollHeight;
		}
		previousTop.current = el.scrollTop;
	}, [turns, following, follow, onUnreadJump, atLatest]);
	function loadOlder() {
		history?.loadOlder(() => {
			if (timeline.current) before.current = anchorTurn(timeline.current);
			follow.current = false;
			setFollowing(false);
		});
	}
	function showLatest() {
		follow.current = true;
		setFollowing(true);
		if (timeline.current && history?.atLatest)
			timeline.current.scrollTop = timeline.current.scrollHeight;
		history?.showLatest();
	}
	const queued = turns?.find((row) => row.state === "queued")?.text;
	return (
		<>
			<div
				id="turns"
				ref={timeline}
				onScroll={(event) => {
					const el = event.currentTarget;
					// Do not let our own positioning re-enable near-bottom following.
					if (el.scrollTop === previousTop.current) return;
					follow.current =
						el.scrollHeight - el.scrollTop - el.clientHeight < 48;
					if (history) setFollowing(follow.current);
					const nearTop =
						el.scrollTop <= 24 && el.scrollTop < previousTop.current;
					previousTop.current = el.scrollTop;
					if (nearTop && history?.hasOlder) loadOlder();
				}}
			>
				{history?.hasOlder && (
					<Button
						variant="ghost"
						className="history-older"
						type="button"
						onClick={loadOlder}
						disabled={history.loadingOlder}
					>
						{history.loadingOlder
							? "Loading earlier messages…"
							: "Load earlier messages"}
					</Button>
				)}
				{turns?.length === 0 && (
					<p className="empty">
						This thread is ready. Send a message when you want Hermes to begin.
					</p>
				)}
				{turns?.map((turn, index) => (
					<TurnArticle
						key={turn.id}
						turn={turn}
						sequence={history ? undefined : String(index + 1).padStart(2, "0")}
						workspace={workspace}
						actions={actions}
						next={queued}
						verified={history?.verified ?? true}
						browse={
							history &&
							turn.has_updates &&
							(turn.answer !== null ||
								(turn.state !== "accepted" && turn.state !== "reserved"))
								? {
										open: history.openedActivity === turn.id,
										toggle: () => history.toggleActivity(turn.id),
									}
								: undefined
						}
					/>
				))}
			</div>
			{history && (!following || !history.atLatest) && (
				<div className="history-latest">
					<Button variant="ghost" type="button" onClick={showLatest}>
						Jump to latest
					</Button>
				</div>
			)}
		</>
	);
}
