import {
	type AgentPairingCommands,
	agentPairingOutcomes,
} from "./agent-pairing.ts";
import type { Choice } from "./approval.ts";
import type {
	Channel,
	Chat,
	InboxEvent,
	Profile,
	Turn,
	TurnUpdate,
} from "./models.ts";
import {
	type AccountEmailCommands,
	accountEmailOutcomes,
	type InviteCommands,
	inviteOutcomes,
} from "./onboarding.ts";

export type Device = {
	id: string;
	name: string;
	created_at: number;
	expires_at: number;
	kind?: "browser" | "native";
	last_active_at?: number;
};
export type Send = { id: string; text: string; attachments?: string[] };
export type Page<T> = { items: T[]; next: string | null };
export type ProfileValues = Pick<Profile, "owner" | "agent"> & {
	sync: null | {
		backend: string;
		refresh: "refreshed" | "offline" | "timed_out";
		name: boolean;
		avatar: boolean;
	};
};
export type IdentityPatch = {
	name?: string;
	avatar?: { type: "clear" } | { type: "set"; id: string };
};
export type Archived<T extends { archived: 0 | 1 }> = Omit<T, "archived"> & {
	archived: boolean;
};
export type WorkspaceCommands = AccountEmailCommands &
	InviteCommands & {
		categories: [
			{ include_archived: boolean; after?: string | null },
			"categories",
			{ page: Page<Archived<Channel>> },
		];
		threads: [
			{ include_archived: boolean; after?: string | null },
			"threads",
			{ page: Page<Archived<Chat>> },
		];
		history: [
			{ chat: string; after?: string | null },
			"history",
			{ page: Page<Omit<Turn, "updates">> },
		];
		turn_updates: [
			{ chat: string; turn: string; after?: string | null },
			"turn_updates",
			{ page: Page<TurnUpdate> },
		];
		inbox: [
			{ after?: string | null },
			"inbox",
			{ page: Page<Omit<InboxEvent, "unread"> & { unread: boolean }> },
		];
		profile: [object, "profile", { profile: ProfileValues }];
		update_profile: [
			{ owner?: IdentityPatch; agent?: IdentityPatch },
			"profile",
			{ profile: ProfileValues },
		];
		sync_profile: [{ backend?: string }, "profile", { profile: ProfileValues }];
		profile_backends: [
			{ after?: string | null },
			"profile_backends",
			{ page: Page<Profile["backends"][number]> },
		];
		slash_catalog: [
			object,
			"slash_catalog",
			{ catalog: { commands: string[]; skills: string[] } | null },
		];
		devices: [
			{ after?: string | null },
			"devices",
			{ current: string; page: Page<Device> },
		];
		create_category: [{ name: string }, "category_created", { id: string }];
		rename_category: [
			{ id: string; name: string },
			"category_renamed",
			{ name: string },
		];
		archive_category: [
			{ id: string; archived: boolean },
			"archived",
			{ archived: boolean },
		];
		start_thread: [
			{ channel: string; message: Send },
			"thread_started",
			Omit<Chat, "archived"> & { fresh: boolean; sent_at?: number },
		];
		rename_thread: [
			{ id: string; title: string },
			"thread_renamed",
			{ title: string },
		];
		move_thread: [
			{ id: string; channel: string },
			"thread_moved",
			Pick<Chat, "id" | "channel">,
		];
		archive_thread: [
			{ id: string; archived: boolean },
			"archived",
			{ archived: boolean },
		];
		send_turn: [
			{ chat: string; message: Send },
			"turn_sent",
			{ id: string; fresh: boolean; sent_at?: number },
		];
		release_turn: [{ chat: string; id: string }, "ok", object];
		decide_approval: [
			{ chat: string; id: string; choice: Choice },
			"ok",
			object,
		];
		read_thread: [{ chat: string }, "ok", object];
		read_reply: [{ chat: string; id: string }, "ok", object];
		revoke_device: [{ id: string }, "revoked", { current: boolean }];
		logout: [object, "ok", object];
	};
export type Commands = WorkspaceCommands & AgentPairingCommands;
export const outcomes: { [K in keyof Commands]: Commands[K][1] } = {
	...accountEmailOutcomes,
	...inviteOutcomes,
	...agentPairingOutcomes,
	categories: "categories",
	threads: "threads",
	history: "history",
	turn_updates: "turn_updates",
	inbox: "inbox",
	profile: "profile",
	update_profile: "profile",
	sync_profile: "profile",
	profile_backends: "profile_backends",
	slash_catalog: "slash_catalog",
	devices: "devices",
	create_category: "category_created",
	rename_category: "category_renamed",
	archive_category: "archived",
	start_thread: "thread_started",
	rename_thread: "thread_renamed",
	move_thread: "thread_moved",
	archive_thread: "archived",
	send_turn: "turn_sent",
	release_turn: "ok",
	decide_approval: "ok",
	read_thread: "ok",
	read_reply: "ok",
	revoke_device: "revoked",
	logout: "ok",
};
export const reads = new Set<keyof Commands>([
	"categories",
	"threads",
	"history",
	"turn_updates",
	"inbox",
	"profile",
	"profile_backends",
	"slash_catalog",
	"devices",
	"agent_pair_preview",
	"agent_pair_progress",
	"agent_connection",
	"account_email",
	"invites",
]);
export type ConnectionLoss = { uncertain: boolean };
