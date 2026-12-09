import type { KnowledgePairChoice } from "./knowledge.ts";

export const agentPairingCapability = "agent_pairing_v1";

export const normalizePairingCode = (value: string) => {
	const normalized = value.trim().toUpperCase();
	return /^[A-HJ-NP-Z2-9]{8}$/.test(normalized)
		? `${normalized.slice(0, 4)}-${normalized.slice(4)}`
		: normalized;
};

export const isPairingCode = (value: unknown): value is string =>
	typeof value === "string" &&
	/^[A-HJ-NP-Z2-9]{4}-[A-HJ-NP-Z2-9]{4}$/.test(value);

export type AgentPairPreview = {
	instance_name: string;
	platform: "hermes";
	user_code: string;
	expires_at: number;
	workspace: string;
	replacing: boolean;
	generation: string;
};
export type AgentPairStatus =
	| "waiting"
	| "connecting"
	| "connected"
	| "denied"
	| "expired"
	| "superseded";
export type AgentPresence =
	| "disconnected"
	| "waiting"
	| "connecting"
	| "connected"
	| "offline";
export type AgentConnection = {
	presence?: AgentPresence;
	source_ip?: string;
	generation: string;
	bound: boolean;
	instance_name: string | null;
	last_seen: number | null;
};

export type AgentPairingCommands = {
	agent_pair_preview: [
		{ user_code: string },
		"agent_pair_preview",
		AgentPairPreview,
	];
	agent_pair_decide: [
		{
			user_code: string;
			generation: string;
			decision: "allow" | "deny";
			/** Required to allow when the server advertises `knowledge_base_v1`. */
			library?: KnowledgePairChoice;
		},
		"ok",
		object,
	];
	agent_pair_progress: [
		{ user_code: string },
		"agent_pair_progress",
		{ status: AgentPairStatus },
	];
	agent_pair_cancel: [{ user_code: string }, "ok", object];
	agent_connection: [object, "agent_connection", AgentConnection];
	agent_disconnect: [{ generation: string }, "ok", object];
};
export const agentPairingOutcomes = {
	agent_pair_preview: "agent_pair_preview",
	agent_pair_decide: "ok",
	agent_pair_progress: "agent_pair_progress",
	agent_pair_cancel: "ok",
	agent_connection: "agent_connection",
	agent_disconnect: "ok",
} as const;
