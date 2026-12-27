import {
	Breadcrumb,
	BreadcrumbList,
	BreadcrumbItem,
} from "../../../components/ui/breadcrumb.tsx";
import { Button } from "../../../components/ui/button.tsx";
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
	const { inbox, settings, archive, knowledge, channel, chat } = route;
	const { channels, chats } = activeDirectory(directory);
	return (
		<div className="command-bar">
			<a
				className="masthead-brand"
				href={`#channel/${channel?.archived ? "general" : (channel?.id ?? "general")}`}
				aria-label="Mimir workspace"
			>
				<MeridianMark />
				<span>
					mimir<small>Workspace</small>
				</span>
			</a>
			<Breadcrumb className="workspace-path">
				<span className="workspace-path-label" aria-hidden="true">
					{chat ? "Thread" : channel ? "Category" : "Workspace"}
				</span>
				<BreadcrumbList className="workspace-crumbs">
					{route.agents && (
						<BreadcrumbItem aria-current="page">Agents</BreadcrumbItem>
					)}
					{route.conversation?.dm && (
						<BreadcrumbItem aria-current="page">
							Direct messages /{" "}
							{directory.roster?.items.find(
								(a) => a.id === route.conversation?.dm,
							)?.display_name ?? route.conversation.title}
						</BreadcrumbItem>
					)}
					{settings && (
						<BreadcrumbItem aria-current="page">Settings</BreadcrumbItem>
					)}
					{inbox && <BreadcrumbItem aria-current="page">Inbox</BreadcrumbItem>}
					{knowledge && (
						<BreadcrumbItem aria-current="page">Knowledge</BreadcrumbItem>
					)}
					{archive && (
						<BreadcrumbItem aria-current="page">Archived</BreadcrumbItem>
					)}
					{channel && !chat && (
						<>
							<BreadcrumbItem aria-current="page" title={channel.name}>
								{channel.name}
							</BreadcrumbItem>
							<BreadcrumbItem className="directory-crumb" aria-hidden="true">
								/ &nbsp; Directory
							</BreadcrumbItem>
						</>
					)}
					{channel && chat && (
						<>
							<BreadcrumbItem>
								<a
									href={`#channel/${channel.id}`}
									aria-label={`Category: ${channel.name}`}
									title={channel.name}
								>
									{channel.name}
								</a>
							</BreadcrumbItem>
							<BreadcrumbItem className="path-arrow" aria-hidden="true">
								/
							</BreadcrumbItem>
							<BreadcrumbItem
								className="thread-crumb"
								aria-current="page"
								title={chat.title}
							>
								{chat.title}
							</BreadcrumbItem>
						</>
					)}
				</BreadcrumbList>
			</Breadcrumb>
			<WorkspaceSearch
				channels={channels}
				chats={chats}
				directMessages={directory.conversations?.flatMap((c) => {
					if (!c.dm) return [];
					const agent = directory.roster?.items.find((a) => a.id === c.dm);
					return [
						{
							id: c.id,
							title: agent
								? `${agent.display_name} @${agent.username}`
								: c.title,
						},
					];
				})}
				setOpen={setSearchOpen}
				onThreadOpen={rememberThreadOpener}
			/>
			<Button asChild variant="ghost">
				<a
					className="command-settings icon-button quiet"
					href="#settings"
					aria-label="Settings"
					title="Settings"
					aria-current={settings ? "page" : undefined}
				>
					<WorkspaceIcon name="settings" />
				</a>
			</Button>
		</div>
	);
}
