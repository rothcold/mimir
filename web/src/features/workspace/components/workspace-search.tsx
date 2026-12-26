import { Dialog } from "../../../components/ui/dialog.tsx";
import { Button } from "../../../components/ui/button.tsx";
import { Input } from "../../../components/ui/input.tsx";
import {
	type KeyboardEvent as ReactKeyboardEvent,
	type RefObject,
	useCallback,
	useEffect,
	useRef,
	useState,
} from "react";
import { WorkspaceIcon } from "../../../components/workspace-icon.tsx";
import type { Channel, Chat } from "../../../lib/workspace/models.ts";
import { isPlainLinkClick } from "../../../utils/link-click.ts";

type DirectLink = Pick<Chat, "id" | "title">;
type SearchProps = {
	directMessages?: DirectLink[];
	channels: Channel[];
	chats: Chat[];
	setOpen: (open: boolean) => void;
	onThreadOpen: (thread: Chat, opener: HTMLButtonElement) => void;
};

type SearchResults = {
	directMessages: DirectLink[];
	groups: Channel[];
	threads: { chat: Chat; category: string | undefined }[];
	label: string;
};

function findWorkspaceMatches(
	channels: Channel[],
	chats: Chat[],
	query: string,
	direct: DirectLink[],
): SearchResults {
	const terms = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
	const matches = (label: string) =>
		terms.every((term) => label.toLowerCase().includes(term));
	const groups = channels.filter((channel) => matches(channel.name));
	const threads = chats
		.map((chat) => ({
			chat,
			category: channels.find((group) => group.id === chat.channel)?.name,
		}))
		.filter(({ chat, category }) => matches(`${chat.title} ${category ?? ""}`));
	const directMessages = direct.filter((d) => matches(d.title));
	const count = threads.length + groups.length + directMessages.length;
	const suffix = count === 1 ? "match" : "matches";
	const label = terms.length
		? `${count} ${suffix}`
		: "Thread titles and categories";
	return { groups, threads, directMessages, label };
}

function resultNavigation(
	event: ReactKeyboardEvent<HTMLUListElement>,
	input: HTMLInputElement | null,
) {
	if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
	const links = [...event.currentTarget.querySelectorAll("a")];
	const active = document.activeElement;
	if (!(active instanceof HTMLAnchorElement)) return;
	const index = links.indexOf(active);
	if (index < 0) return;
	event.preventDefault();
	if (event.key === "ArrowUp" && index === 0) input?.focus();
	else links[index + (event.key === "ArrowDown" ? 1 : -1)]?.focus();
}

function WorkspaceSearchResults({
	matches,
	results,
	input,
	close,
	openThread,
}: {
	matches: SearchResults;
	results: RefObject<HTMLUListElement | null>;
	input: RefObject<HTMLInputElement | null>;
	close: () => void;
	openThread: (chat: Chat) => void;
}) {
	const categories = (
		<>
			<li className="result-group eyebrow">Categories</li>
			{matches.groups.length === 0 && (
				<li className="empty">No matching categories</li>
			)}
			{matches.groups.map((group, index) => (
				<li key={group.id}>
					<a
						href={`#channel/${group.id}`}
						onClick={close}
						data-first={index === 0}
					>
						<span aria-hidden="true" className="hash">
							#
						</span>
						<strong>{group.name}</strong>
						<small>Category</small>
					</a>
				</li>
			))}
		</>
	);
	return (
		<>
			<ul
				ref={results}
				className="search-results"
				onKeyDown={(event) => resultNavigation(event, input.current)}
			>
				{matches.groups.length > 0 && categories}
				<li className="result-group eyebrow">Threads</li>
				{matches.threads.length === 0 && (
					<li className="empty">No matching threads</li>
				)}
				{matches.threads.map(({ chat, category }, index) => (
					<li key={chat.id}>
						<a
							href={`#${chat.id}`}
							data-first={matches.groups.length === 0 && index === 0}
							onClick={(event) => {
								if (isPlainLinkClick(event)) openThread(chat);
								close();
							}}
						>
							<WorkspaceIcon name="thread" />
							<strong>{chat.title}</strong>
							<small>{category}</small>
						</a>
					</li>
				))}
				{!!matches.directMessages.length && (
					<>
						<li className="result-group eyebrow">Direct messages</li>
						{matches.directMessages.map((dm) => (
							<li key={dm.id}>
								<a href={`#${dm.id}`} onClick={close}>
									<WorkspaceIcon name="thread" />
									<strong>{dm.title}</strong>
									<small>DM</small>
								</a>
							</li>
						))}
					</>
				)}
				{matches.groups.length === 0 && categories}
			</ul>
			<p className="search-scope" role="status">
				{matches.label}
				<span aria-hidden="true"> · Select a result to open it.</span>
			</p>
		</>
	);
}

function useSearchShortcut(open: () => void) {
	useEffect(() => {
		function shortcut(event: KeyboardEvent) {
			if (
				event.key.toLowerCase() !== "k" ||
				!(event.ctrlKey || event.metaKey) ||
				event.altKey ||
				event.isComposing ||
				document.querySelector(".nav-drawer[data-open]")
			)
				return;
			event.preventDefault();
			open();
		}
		window.addEventListener("keydown", shortcut);
		return () => window.removeEventListener("keydown", shortcut);
	}, [open]);
}

export function WorkspaceSearch({
	directMessages = [],
	channels,
	chats,
	setOpen,
	onThreadOpen,
}: SearchProps) {
	const [visible, setVisible] = useState(false);
	const trigger = useRef<HTMLButtonElement>(null);
	const input = useRef<HTMLInputElement>(null);
	const results = useRef<HTMLUListElement>(null);
	const [query, setQuery] = useState("");
	const matches = findWorkspaceMatches(channels, chats, query, directMessages);
	const open = useCallback(() => {
		setVisible(true);
		setOpen(true);
	}, [setOpen]);
	useSearchShortcut(open);

	function close() {
		setVisible(false);
		setQuery("");
		setOpen(false);
	}
	return (
		<>
			<Button
				variant="outline"
				className="search-trigger"
				aria-label="Find threads or categories"
				ref={trigger}
				type="button"
				aria-haspopup="dialog"
				aria-keyshortcuts="Control+K Meta+K"
				onClick={open}
			>
				<WorkspaceIcon name="search" />
				<span>Find threads or categories</span>
			</Button>
			<Dialog
				open={visible}
				onOpenChange={(next) => (next ? open() : close())}
				initialFocus={input}
				finalFocus={trigger}
				className="search-dialog"
				aria-label="Find threads or categories"
			>
				<div className="search-panel">
					<div className="controls-head">
						<span className="eyebrow">Workspace query</span>
						<Button
							variant="ghost"
							className="search-close icon-button"
							type="button"
							aria-label="Cancel search"
							onClick={close}
						>
							<WorkspaceIcon name="close" />
						</Button>
					</div>
					<form
						className="search-field"
						onSubmit={(e) => {
							e.preventDefault();
							results.current?.querySelector("a")?.click();
						}}
					>
						<span className="query-icon">
							<WorkspaceIcon name="search" />
						</span>
						<Input
							ref={input}
							aria-label="Filter thread titles and categories"
							placeholder="Filter thread titles and categories…"
							value={query}
							onChange={(e) => setQuery(e.target.value)}
							onKeyDown={(e) => {
								if (e.key === "ArrowDown" && !e.nativeEvent.isComposing) {
									e.preventDefault();
									results.current?.querySelector("a")?.focus();
								}
							}}
						/>
					</form>
					<WorkspaceSearchResults
						matches={matches}
						results={results}
						input={input}
						close={close}
						openThread={(chat) => {
							if (trigger.current) onThreadOpen(chat, trigger.current);
						}}
					/>
				</div>
			</Dialog>
		</>
	);
}
