import {
	AgentContext,
	Agents,
	AgentConversation,
	AgentComposer,
	DirectMessages,
} from "../features/multi-agent/index.ts";
import { type ReactNode, useCallback, useRef, useState } from "react";
import {
	type ComposerDraftProps,
	type ComposerEditorHandle,
	NewThreadComposer,
} from "../features/composer/index.ts";
import {
	type BrowserAlerts,
	type InboxState,
	useBackgroundAlerts,
	useBrowserAlerts,
	useWorkspaceInbox,
} from "../features/inbox/index.ts";
import { useWorkspaceProfile } from "../features/profile/index.ts";
import { useAccountEmail } from "../features/settings/index.ts";
import {
	ArchivePane,
	activeDirectory,
	CategoryMenu,
	CreateCategoryForm,
	type Directory,
	useCategoryHistory,
	useFirstMessageFocus,
	useThreadFocus,
	useWorkspaceDirectory,
	WorkspaceCommandBar,
	WorkspaceNav,
	type WorkspaceRoute,
	workspaceRoute,
} from "../features/workspace/index.ts";
import { useSubmit } from "../hooks/use-submit.ts";
import type { WorkspaceClient } from "../lib/workspace/client.ts";
import type { Report } from "../utils/report.ts";
import { CategoryPage } from "./category-page.tsx";
import { InboxPage } from "./inbox-page.tsx";
import { KnowledgePage } from "./knowledge-page.tsx";
import { SettingsPage } from "./settings-page.tsx";
import { ThreadPage } from "./thread-page.tsx";

type WorkspaceProps = ComposerDraftProps & {
	mediaClient: WorkspaceClient;
	expire: Report;
	changeServer?: () => void;
};

function WorkspacePane({
	config,
	route,
	directory,
	inbox,
	alerts,
	obscured,
	profile,
	expireWorkspace,
	category,
	accountEmail,
}: {
	config: WorkspaceProps;
	route: WorkspaceRoute;
	directory: Directory;
	inbox: InboxState;
	alerts: BrowserAlerts;
	obscured: boolean;
	profile: ReturnType<typeof useWorkspaceProfile>;
	expireWorkspace: Report;
	category: ReactNode;
	accountEmail: ReturnType<typeof useAccountEmail>;
}) {
	const { server, report, mediaClient, changeServer } = config;
	if (route.settings)
		return (
			<SettingsPage
				server={server}
				report={report}
				logout={expireWorkspace}
				changeServer={changeServer}
				profile={profile}
				mediaClient={mediaClient}
				accountEmail={accountEmail}
			/>
		);
	if (route.inbox)
		return (
			<InboxPage
				directory={directory}
				summary={inbox.summary}
				alerts={alerts}
			/>
		);
	if (route.archive) return <ArchivePane {...directory} />;
	if (route.knowledge && server.supportsKnowledge)
		return (
			<KnowledgePage
				server={server}
				agentLabels={
					server.multiAgent
						? new Map(
								directory.roster?.items.flatMap((a) =>
									a.library
										? [
												[
													a.library,
													`${a.display_name} @${a.username} · ${a.knowledge_access ? "Access on" : "Access off"}`,
												] as const,
											]
										: [],
								),
							)
						: undefined
				}
			/>
		);
	if (server.multiAgent && route.agents)
		return (
			<Agents key={location.hash} id={location.hash.slice(1).split("/")[1]} />
		);
	if (server.multiAgent && route.conversation)
		return (
			<AgentConversation
				key={route.conversation.id}
				chat={route.conversation}
				inbox={inbox}
				alerts={alerts}
				obscured={obscured}
				profile={profile.profile}
			/>
		);
	if (!server.multiAgent && route.chat && route.channel)
		return (
			<ThreadPage
				key={route.chat.id}
				chat={route.chat}
				channel={route.channel}
				directory={directory}
				inbox={inbox}
				alerts={alerts}
				obscured={obscured}
				profile={profile.profile}
				config={config}
			/>
		);
	if (route.channel) return category;
	return (
		<section className="pane">
			<div className="pane-head">
				<h1>
					{directory.channels.length ? "Not found" : "Opening workspace…"}
				</h1>
			</div>
		</section>
	);
}

export function WorkspacePage(config: WorkspaceProps) {
	const { server, report, expire } = config;
	const accountEmail = useAccountEmail(server, report);
	const workspace = useRef<HTMLDivElement>(null);
	const expireWorkspace = useCallback(
		(message: string) => {
			if (workspace.current?.isConnected) expire(message);
		},
		[expire],
	);
	const [drawerOpen, setDrawerOpen] = useState(false);
	const [searchOpen, setSearchOpen] = useState(false);
	const obscured = drawerOpen || searchOpen;
	const firstMessage = useRef<ComposerEditorHandle>(null);
	const alerts = useBrowserAlerts(server, report);
	const directory = useWorkspaceDirectory(server, report);
	const active = activeDirectory(directory);
	const history = useCategoryHistory(workspace, server.deviceId, report);
	const route = workspaceRoute(directory, history.selected);
	const focus = useThreadFocus(
		workspace,
		history,
		route.threadId,
		route.channel?.id,
	);
	useFirstMessageFocus(workspace, history);
	const inbox = useWorkspaceInbox(server, report, alerts, route.threadId);
	let profileView: "settings" | "thread" | "other" = "other";
	if (route.settings || route.agents) profileView = "settings";
	else if (route.chat || route.conversation) profileView = "thread";
	const profile = useWorkspaceProfile(server, report, profileView);
	useBackgroundAlerts(inbox.events, history.selected, obscured, alerts.notify);
	const { unread, total } = inbox.summary;
	const submission = useSubmit(report);
	const category = route.channel && (
		<CategoryPage
			key={route.channel.id}
			channel={route.channel}
			directory={directory}
			pairingOrigin={
				route.channel.id === "general" && directory.chats.length === 0
					? server.pairingOrigin
					: undefined
			}
			server={server}
			unread={unread}
			history={history}
			focus={focus}
			menu={
				<CategoryMenu
					channel={route.channel}
					directory={directory}
					server={server}
					report={report}
				/>
			}
			compose={
				server.multiAgent ? (
					<AgentComposer key={route.channel.id} channel={route.channel} />
				) : (
					<NewThreadComposer
						{...config}
						channel={route.channel}
						submission={submission}
						navigation={{
							workspace,
							navigationRevision: history.navigationRevision,
							firstMessage,
						}}
						recordThread={directory.recordThread}
					/>
				)
			}
		/>
	);
	return (
		<AgentContext.Provider
			value={{ ...config, directory, owner: profile.profile?.owner.name }}
		>
			<div
				id="workspace"
				ref={workspace}
				data-global-view={
					route.agents ||
					route.settings ||
					route.inbox ||
					route.archive ||
					(route.knowledge && server.supportsKnowledge)
				}
			>
				<WorkspaceCommandBar
					route={route}
					directory={directory}
					setSearchOpen={setSearchOpen}
					rememberThreadOpener={focus.rememberThreadOpener}
				/>
				<WorkspaceNav
					channels={active.channels}
					chats={active.chats}
					unread={unread}
					total={total}
					agents={server.multiAgent}
					directMessages={
						server.multiAgent
							? (close) => (
									<DirectMessages
										close={close}
										selected={history.selected}
										unread={unread}
									/>
								)
							: undefined
					}
					selected={
						route.agents
							? "agents"
							: route.knowledge
								? "knowledge"
								: history.selected
					}
					category={route.channel?.id}
					knowledge={server.supportsKnowledge}
					setDrawerOpen={setDrawerOpen}
					onDesktopCategoryOpen={focus.onDesktopCategoryOpen}
					onThreadOpen={focus.rememberThreadOpener}
					startThread={history.startThread}
				>
					<CreateCategoryForm
						server={server}
						recordCategory={directory.recordCategory}
						submission={submission}
					/>
				</WorkspaceNav>
				<WorkspacePane
					config={config}
					route={route}
					directory={directory}
					inbox={inbox}
					alerts={alerts}
					obscured={obscured}
					profile={profile}
					expireWorkspace={expireWorkspace}
					category={category}
					accountEmail={accountEmail}
				/>
			</div>
		</AgentContext.Provider>
	);
}
