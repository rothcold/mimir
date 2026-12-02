import {
	type RefObject,
	useEffect,
	useLayoutEffect,
	useRef,
	useState,
} from "react";
import {
	claimWorkspaceRoute,
	workspaceHash,
} from "../../../lib/workspace/browser-route.ts";
import type { Chat } from "../../../lib/workspace/models.ts";
import type { Report } from "../../../utils/report.ts";

type ThreadOpener = { id: string; trigger?: HTMLElement | "plot" };
export type WorkspaceRoot = RefObject<HTMLDivElement | null>;
function restoreCategoryScroll(
	feed: HTMLElement,
	position: { id: string; scrollTop: number } | null,
	category: string | undefined,
) {
	if (position && position.id === category) feed.scrollTop = position.scrollTop;
}

function canRestoreCategory(
	category: string | undefined,
	previous: { category: string; placement: string } | null,
) {
	return (
		previous !== null &&
		(category === previous.category || category === previous.placement)
	);
}

function rowInScrollport(row: HTMLElement, feed: HTMLElement) {
	const bounds = row.getBoundingClientRect();
	const scrollport = feed.getBoundingClientRect();
	return bounds.top >= scrollport.top && bounds.bottom <= scrollport.bottom;
}

function focusCategoryReturn(
	feed: HTMLDivElement,
	heading: HTMLElement | null,
	opening: ThreadOpener | null,
) {
	const trigger = opening?.trigger;
	if (
		trigger instanceof HTMLElement &&
		trigger.isConnected &&
		trigger.getClientRects().length
	) {
		trigger.focus({ preventScroll: true });
		return;
	}
	// Category links remount on return; find the original row or waypoint by its thread ID.
	if (opening && !(trigger instanceof HTMLElement)) {
		const source = trigger === "plot" ? ".directory-plot" : ".category-threads";
		const row = feed.querySelector<HTMLAnchorElement>(
			`${source} a[href="#${CSS.escape(opening.id)}"]`,
		);
		if (row && rowInScrollport(row, feed)) {
			row.focus({ preventScroll: true });
			return;
		}
	}
	heading?.focus({ preventScroll: true });
}

export function useCategoryHistory(
	workspace: WorkspaceRoot,
	routeOwner: string | undefined,
	report: Report,
) {
	const [selected, select] = useState(() => workspaceHash(routeOwner));
	const categoryFeed = useRef<HTMLDivElement>(null);
	const categoryPosition = useRef<{ id: string; scrollTop: number } | null>(
		null,
	);
	const navigationRevision = useRef(0);
	const navigationSourceCategory = useRef<string | null>(null);
	const focusFirstMessage = useRef<string | null>(null);
	useLayoutEffect(() => {
		select(claimWorkspaceRoute(routeOwner));
	}, [routeOwner]);
	useEffect(() => {
		const navigate = () => {
			navigationRevision.current += 1;
			const feed = categoryFeed.current;
			navigationSourceCategory.current = feed?.dataset.category ?? null;
			if (feed?.dataset.category) {
				categoryPosition.current = {
					id: feed.dataset.category,
					scrollTop: feed.scrollTop,
				};
			}
			report("");
			select(claimWorkspaceRoute(routeOwner));
		};
		window.addEventListener("hashchange", navigate);
		return () => window.removeEventListener("hashchange", navigate);
	}, [report, routeOwner]);
	function focusComposer() {
		workspace.current?.querySelector<HTMLElement>("#first-message")?.focus();
	}
	function startThread(id: string) {
		if (selected === `channel/${id}`) focusComposer();
		else focusFirstMessage.current = id;
	}
	return {
		selected,
		categoryFeed,
		categoryPosition,
		navigationRevision,
		navigationSourceCategory,
		focusFirstMessage,
		startThread,
	};
}
export type CategoryHistory = ReturnType<typeof useCategoryHistory>;

export function useThreadFocus(
	workspace: WorkspaceRoot,
	history: CategoryHistory,
	threadId?: string,
	categoryId?: string,
) {
	const { selected, categoryFeed, categoryPosition, navigationSourceCategory } =
		history;
	const threadOpener = useRef<ThreadOpener | null>(null);
	const previousThread = useRef<{
		id: string;
		category: string;
		placement: string;
		opener: ThreadOpener | null;
	} | null>(null);
	const explicitCategory = useRef<string | null>(null);
	const categoryHeading = useRef<HTMLHeadingElement>(null);
	useLayoutEffect(() => {
		const previous = previousThread.current;
		const placed = threadId && categoryId;
		// Moving changes the visible placement, not the history entry that opened this thread.
		if (placed && previous?.id === threadId) {
			previous.placement = categoryId;
			return;
		}
		const explicit = explicitCategory.current;
		previousThread.current = null;
		explicitCategory.current = null;
		if (placed) {
			const opening = threadOpener.current;
			threadOpener.current = null;
			previousThread.current = {
				id: threadId,
				category: navigationSourceCategory.current ?? categoryId,
				placement: categoryId,
				opener: opening?.id === threadId ? opening : null,
			};
			workspace.current
				?.querySelector<HTMLElement>("#thread-heading")
				?.focus({ preventScroll: true });
			return;
		}
		const feed = categoryFeed.current;
		if (!previous || !feed || !canRestoreCategory(categoryId, previous)) return;
		restoreCategoryScroll(feed, categoryPosition.current, categoryId);
		if (explicit !== categoryId)
			focusCategoryReturn(feed, categoryHeading.current, previous.opener);
	}, [
		threadId,
		categoryId,
		workspace,
		categoryFeed,
		categoryPosition,
		navigationSourceCategory,
	]);
	function rememberThreadOpener(
		thread: Chat,
		trigger?: ThreadOpener["trigger"],
	) {
		if (thread.id !== selected)
			threadOpener.current = { id: thread.id, trigger };
	}
	function onDesktopCategoryOpen(id: string) {
		if (threadId && id === categoryId) explicitCategory.current = id;
	}
	return { categoryHeading, rememberThreadOpener, onDesktopCategoryOpen };
}

export function useFirstMessageFocus(
	workspace: WorkspaceRoot,
	history: CategoryHistory,
) {
	const { selected, focusFirstMessage } = history;
	useLayoutEffect(() => {
		if (
			focusFirstMessage.current &&
			selected === `channel/${focusFirstMessage.current}`
		) {
			focusFirstMessage.current = null;
			workspace.current?.querySelector<HTMLElement>("#first-message")?.focus();
		}
	}, [selected, workspace, focusFirstMessage]);
}
