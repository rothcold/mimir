import { Users } from "lucide-react";
import { Button } from "../../../components/ui/button.tsx";
import { Badge } from "../../../components/ui/badge.tsx";
import { Dialog } from "../../../components/ui/dialog.tsx";
import { type ReactNode, useEffect, useState } from "react";
import { WorkspaceIcon } from "../../../components/workspace-icon.tsx";
import type { Channel, Chat } from "../../../lib/workspace/models.ts";
import { isPlainLinkClick } from "../../../utils/link-click.ts";

function globalView(selected: string, agents?: boolean) {
	return (
		["inbox", "settings", "archive", "knowledge"].includes(selected) ||
		(!!agents && selected === "agents")
	);
}

export function WorkspaceRail({
	selected,
	total,
	category,
	knowledge,
	agents,
	close,
}: {
	selected: string;
	total: number;
	category?: string;
	knowledge?: boolean;
	agents?: boolean;
	close?: () => void;
}) {
	return (
		<nav className="workspace-rail" aria-label="Workspace views">
			<a
				href={`#channel/${category ?? "general"}`}
				data-active={!globalView(selected, agents)}
				onClick={close}
			>
				<WorkspaceIcon name="workspace" />
				<span>Threads</span>
			</a>
			{/* biome-ignore lint/a11y/useValidAnchor: #inbox is a bookmarkable workspace route. */}
			<a
				href="#inbox"
				aria-label={`Notifications ${total} unread`}
				aria-current={selected === "inbox" ? "page" : undefined}
				onClick={close}
			>
				<WorkspaceIcon name="inbox" />
				<span>Inbox</span>
				{total > 0 && (
					<Badge className="rail-count" aria-hidden="true">
						{total > 99 ? "99+" : String(total).padStart(2, "0")}
					</Badge>
				)}
			</a>
			{globalView(selected, agents) && !close && (
				<a
					href="#archive"
					aria-current={selected === "archive" ? "page" : undefined}
				>
					<WorkspaceIcon name="archive" />
					Archived
				</a>
			)}
			{agents && (
				// biome-ignore lint/a11y/useValidAnchor: workspace hash route
				<a
					href="#agents"
					aria-current={selected === "agents" ? "page" : undefined}
					onClick={close}
				>
					<Users size={18} aria-hidden="true" />
					<span>Agents</span>
				</a>
			)}
			{knowledge && (
				// biome-ignore lint/a11y/useValidAnchor: #knowledge is a bookmarkable workspace route.
				<a
					href="#knowledge"
					aria-current={selected === "knowledge" ? "page" : undefined}
					onClick={close}
				>
					<WorkspaceIcon name="knowledge" />
					<span>Knowledge</span>
				</a>
			)}
		</nav>
	);
}

type NavigationProps = {
	channels: Channel[];
	chats: Chat[];
	unread: Map<string, number>;
	total: number;
	selected: string;
	category?: string;
	knowledge?: boolean;
	agents?: boolean;
	setDrawerOpen: (open: boolean) => void;
	onDesktopCategoryOpen: (id: string) => void;
	onThreadOpen: (thread: Chat, opener: HTMLAnchorElement) => void;
	startThread: (id: string) => void;
	directMessages?: (close: () => void) => ReactNode;
	children: ReactNode;
};

type SidebarProps = Omit<NavigationProps, "setDrawerOpen"> & {
	mobile: boolean;
	collapsed: ReadonlySet<string>;
	close: () => void;
	toggle: (id: string) => void;
};

function ThreadLink({
	thread,
	unread,
	active,
	open,
	close,
}: {
	thread: Chat;
	unread: number | undefined;
	active: boolean;
	open: NavigationProps["onThreadOpen"];
	close: () => void;
}) {
	return (
		<li>
			<a
				href={`#${thread.id}`}
				aria-current={active ? "page" : undefined}
				onClick={(event) => {
					if (isPlainLinkClick(event)) open(thread, event.currentTarget);
					close();
				}}
			>
				<WorkspaceIcon name="thread" />
				<span className="thread-title">{thread.title}</span>
				{unread !== undefined && (
					<Badge className="badge">
						{unread}
						<span className="sr-only"> unread</span>
					</Badge>
				)}
			</a>
		</li>
	);
}

function CategoryGroup({
	channel,
	sidebar,
}: {
	channel: Channel;
	sidebar: SidebarProps;
}) {
	const {
		chats,
		unread,
		collapsed,
		category,
		mobile,
		onDesktopCategoryOpen,
		onThreadOpen,
		selected,
		startThread,
		toggle,
		close,
	} = sidebar;
	const threads = chats.filter((thread) => thread.channel === channel.id);
	const count = threads.reduce(
		(n, thread) => n + (unread.get(thread.id) ?? 0),
		0,
	);
	const expanded = !collapsed.has(channel.id);
	const active = category === channel.id;
	return (
		<div className="nav-group">
			<div className="category-row" data-active={active}>
				<Button
					variant="ghost"
					className="disclose"
					type="button"
					aria-expanded={expanded}
					aria-label={`${expanded ? "Collapse" : "Expand"} ${channel.name}`}
					onClick={() => toggle(channel.id)}
				>
					<WorkspaceIcon name="forward" />
				</Button>
				<a
					href={`#channel/${channel.id}`}
					aria-current={active ? "location" : undefined}
					onClick={(event) => {
						if (!mobile && isPlainLinkClick(event))
							onDesktopCategoryOpen(channel.id);
						if (!expanded) toggle(channel.id);
						close();
					}}
				>
					<span aria-hidden="true" className="hash">
						#
					</span>
					<span className="thread-title">{channel.name}</span>
					{count > 0 && (
						<Badge aria-hidden="true" className="badge">
							{count}
						</Badge>
					)}
				</a>
			</div>
			{expanded && (
				<ul className="thread-links">
					{threads.map((thread) => (
						<ThreadLink
							key={thread.id}
							thread={thread}
							unread={unread.get(thread.id)}
							active={selected === thread.id}
							open={onThreadOpen}
							close={close}
						/>
					))}
					{active && (
						<li>
							<a
								className="start-thread"
								href={`#channel/${channel.id}`}
								onClick={() => {
									close();
									startThread(channel.id);
								}}
							>
								<WorkspaceIcon name="plus" /> New thread
							</a>
						</li>
					)}
				</ul>
			)}
		</div>
	);
}

function WorkspaceSidebar(props: SidebarProps) {
	const { mobile, close, selected, category, total, channels, children } =
		props;
	return (
		<aside className="sidebar" aria-label="Workspace navigation">
			<div className="workspace-brand">
				<strong>Workspace index</strong>
				{mobile && (
					<Button
						variant="ghost"
						className="icon-button"
						type="button"
						onClick={close}
						aria-label="Close navigation"
					>
						<WorkspaceIcon name="close" />
					</Button>
				)}
			</div>
			<WorkspaceRail
				selected={selected}
				category={category}
				total={total}
				agents={props.agents}
				knowledge={props.knowledge}
				close={close}
			/>
			<div className="sidebar-scroll">
				{props.directMessages?.(close)}
				<h2 className="nav-heading">Categories</h2>
				<nav aria-label="Categories">
					{channels.map((channel) => (
						<CategoryGroup key={channel.id} channel={channel} sidebar={props} />
					))}
				</nav>
				{children}
			</div>
			{/* biome-ignore lint/a11y/useValidAnchor: #archive is a bookmarkable workspace route. */}
			<a
				className="archive-link quiet"
				href="#archive"
				aria-current={selected === "archive" ? "page" : undefined}
				onClick={close}
			>
				<WorkspaceIcon name="archive" /> Archived
			</a>
		</aside>
	);
}

export function WorkspaceNav({
	setDrawerOpen,
	...sidebarProps
}: NavigationProps) {
	const { selected, total } = sidebarProps;
	const [collapsed, setCollapsed] = useState<Set<string>>(new Set());
	const [mobile, setMobile] = useState(
		() => matchMedia("(max-width: 760px)").matches,
	);
	const [open, setOpen] = useState(false);
	useEffect(() => {
		const media = matchMedia("(max-width: 760px)");
		const change = () => {
			if (!media.matches) {
				setOpen(false);
				setDrawerOpen(false);
			}
			setMobile(media.matches);
		};
		media.addEventListener("change", change);
		return () => media.removeEventListener("change", change);
	}, [setDrawerOpen]);
	useEffect(() => {
		const close = () => {
			setOpen(false);
			setDrawerOpen(false);
		};
		window.addEventListener("hashchange", close);
		return () => window.removeEventListener("hashchange", close);
	}, [setDrawerOpen]);
	function close() {
		setOpen(false);
		setDrawerOpen(false);
	}
	function toggle(id: string) {
		setCollapsed((old) => {
			const next = new Set(old);
			if (next.has(id)) next.delete(id);
			else next.add(id);
			return next;
		});
	}
	const sidebar = (
		<WorkspaceSidebar
			{...sidebarProps}
			mobile={mobile}
			collapsed={collapsed}
			toggle={toggle}
			close={close}
		/>
	);
	if (!mobile)
		return globalView(selected, sidebarProps.agents) ? (
			<WorkspaceRail
				selected={selected}
				total={total}
				category={sidebarProps.category}
				agents={sidebarProps.agents}
				knowledge={sidebarProps.knowledge}
			/>
		) : (
			sidebar
		);
	return (
		<>
			<Button
				variant="ghost"
				className="mobile-nav"
				aria-label="Workspace"
				type="button"
				aria-haspopup="dialog"
				onClick={() => {
					setOpen(true);
					setDrawerOpen(true);
				}}
			>
				<WorkspaceIcon name="menu" />
				{total > 0 && (
					<Badge className="badge" aria-hidden="true">
						{total}
					</Badge>
				)}
			</Button>
			<Dialog
				sheet
				open={open}
				onOpenChange={(next) => {
					setOpen(next);
					setDrawerOpen(next);
				}}
				className="nav-drawer"
				aria-label="Workspace navigation"
			>
				{sidebar}
			</Dialog>
		</>
	);
}
