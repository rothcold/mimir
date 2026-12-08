import type { WorkspaceDirectory } from "../../../lib/workspace/models.ts";
export function workspaceRoute(
	directory: WorkspaceDirectory,
	selected: string,
) {
	const chat = directory.chats.find((item) => item.id === selected);
	const channelId =
		chat?.channel ??
		(selected ? selected.replace(/^channel\//, "") : "general");
	const channel = directory.channels.find((item) => item.id === channelId);
	const inbox = selected === "inbox";
	const settings = selected === "settings";
	const archive = selected === "archive";
	const threadId = !inbox && !settings && !archive ? chat?.id : undefined;
	return { chat, channel, inbox, settings, archive, threadId };
}
export type WorkspaceRoute = ReturnType<typeof workspaceRoute>;
