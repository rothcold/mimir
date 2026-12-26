import type { Attachment } from "../noise/noise-link.ts";

export type Archived = 0 | 1;
export type Chat = {
	activity_seq?: string;
	id: string;
	title: string;
	channel: string;
	archived: Archived;
};
export type Channel = { id: string; name: string; archived: Archived };
export type WorkspaceDirectory = {
	chats: Chat[];
	channels: Channel[];
	roster?: import("./multi-agent.ts").Result<"roster">;
	conversations?: import("./multi-agent.ts").Conversation[];
};
export type InboxEvent = {
	request: string;
	agent?: string;
	chat: string;
	channel: string;
	unread: 0 | 1;
	title: string;
	preview: string;
};
export type Identity = { name: string; avatar: string | null };
export type Profile = {
	owner: Identity;
	agent: Identity;
	backends: (Identity & { id: string; kind: string; updated_at: number })[];
};
export type Draft = {
	id: string;
	text: string;
	approval?: string;
	attachments?: string[];
};
export type TurnUpdate = {
	id: string;
	kind: "progress" | "commentary";
	choices?: ("once" | "session" | "deny")[];
	recorded_at?: number;
	text: string;
};
export type Turn = Pick<Draft, "id" | "text"> & {
	attachments?: Attachment[];
	state:
		| "queued"
		| "accepted"
		| "reserved"
		| "unknown"
		| "released"
		| "answered";
	answer: string | null;
	sent_at?: number;
	answered_at?: number;
	updates: TurnUpdate[];
};
