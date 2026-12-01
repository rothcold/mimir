import { MeridianMark } from "../../../components/orbital.tsx";
import { WorkspaceIcon } from "../../../components/workspace-icon.tsx";
import type { Chat } from "../../../lib/workspace/models.ts";
import type { Directory } from "../hooks/use-workspace-directory.ts";
import type { WorkspaceRoute } from "../model/workspace-route.ts";
import { activeDirectory } from "./workspace-archive.tsx";
import { WorkspaceSearch } from "./workspace-search.tsx";
export function WorkspaceCommandBar({
	route,
	directory,
	setSearchOpen,
	rememberThreadOpener,
}: {
	route: WorkspaceRoute;
	directory: Directory;
	setSearchOpen: (open: boolean) => void;
	rememberThreadOpener: (thread: Chat, trigger: HTMLElement) => void;
}) {
	const { inbox, settings, archive, channel, chat } = route;
	const { channels, chats } = activeDirectory(directory);
	return (
		<div className="command-bar">
			<a
				className="masthead-brand"
				href={`#channel/${channel?.archived ? "general" : (channel?.id ?? "general")}`}
				aria-label="Rothcold workspace"
			>
				<MeridianMark />
				<span>
					rothcold<small>Workspace</small>
				</span>
			</a>
			<nav className="workspace-path" aria-label="Breadcrumb">
				<span className="workspace-path-label" aria-hidden="true">
					{chat ? "Thread" : channel ? "Category" : "Workspace"}
				</span>
				<div className="workspace-crumbs">
					{settings && <span aria-current="page">Settings</span>}
					{inbox && <span aria-current="page">Inbox</span>}
					{archive && <span aria-current="page">Archived</span>}
					{channel && !chat && (
						<>
							<span aria-current="page" title={channel.name}>
								{channel.name}
							</span>
							<span className="directory-crumb" aria-hidden="true">
								/ &nbsp; Directory
							</span>
						</>
					)}
					{channel && chat && (
						<>
							<a
								href={`#channel/${channel.id}`}
								aria-label={`Category: ${channel.name}`}
								title={channel.name}
							>
								{channel.name}
							</a>
							<span className="path-arrow" aria-hidden="true">
								/
							</span>
							<span
								className="thread-crumb"
								aria-current="page"
								title={chat.title}
							>
								{chat.title}
							</span>
						</>
					)}
				</div>
			</nav>
			<WorkspaceSearch
				channels={channels}
				chats={chats}
				setOpen={setSearchOpen}
				onThreadOpen={rememberThreadOpener}
			/>
			<a
				className="command-settings icon-button quiet"
				href="#settings"
				aria-label="Settings"
				title="Settings"
				aria-current={settings ? "page" : undefined}
			>
				<WorkspaceIcon name="settings" />
			</a>
		</div>
	);
}
