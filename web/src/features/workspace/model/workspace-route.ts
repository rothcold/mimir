import type { WorkspaceDirectory } from "../../../lib/workspace/models.ts";
export function workspaceRoute(
	directory: WorkspaceDirectory,
	selected: string,
) {
	const conversation = directory.conversations?.find((c) => c.id === selected);
	const agentRoute =
		directory.roster && /^agents(?:\/([^/]+))?$/.exec(selected);
	const agents = !!agentRoute;
	const agentId = agentRoute?.[1];
	const chat = directory.chats.find((item) => item.id === selected);
	const channelId =
		chat?.channel ??
		(selected ? selected.replace(/^channel\//, "") : "general");
	const channel = conversation?.dm
		? undefined
		: directory.channels.find((item) => item.id === channelId);
	const inbox = selected === "inbox";
	const settings = selected === "settings";
	const archive = selected === "archive";
	const knowledge =
		selected === "knowledge" || selected.startsWith("knowledge/");
	const threadId =
		!inbox && !settings && !archive && !knowledge
			? (conversation?.id ?? chat?.id)
			: undefined;
	return {
		agents,
		agentId,
		conversation,
		chat,
		channel,
		inbox,
		settings,
		archive,
		knowledge,
		threadId,
	};
}
export type WorkspaceRoute = ReturnType<typeof workspaceRoute>;
