import { isPairingCode } from "./agent-pairing.ts";

export const agentPairingPath = "/connect";
export type AgentPairingRoute =
	| { kind: "management" }
	| { kind: "invalid" }
	| { kind: "request"; code: string; expires: number };

export function takeAgentPairingRoute(): AgentPairingRoute | undefined {
	if (location.pathname !== agentPairingPath || location.search) return;
	const { hash } = location;
	if (!hash) return { kind: "management" };
	// Fragments never reach the edge. Remove the code before rendering or provider navigation.
	history.replaceState(null, "", agentPairingPath);
	const code = hash.startsWith("#pair=") ? hash.slice(6) : "";
	return isPairingCode(code)
		? { kind: "request", code, expires: Math.floor(Date.now() / 1000) + 600 }
		: { kind: "invalid" };
}

export function callbackPairingRoute(
	value: unknown,
): AgentPairingRoute | undefined {
	if (!value || typeof value !== "object" || !("kind" in value)) return;
	if (value.kind === "management") return { kind: "management" };
	if (
		value.kind === "request" &&
		"code" in value &&
		isPairingCode(value.code) &&
		"expires" in value &&
		typeof value.expires === "number" &&
		Number.isSafeInteger(value.expires)
	) {
		const secondsRemaining = value.expires - Date.now() / 1000;
		return secondsRemaining > 0 && secondsRemaining <= 600
			? { kind: "request", code: value.code, expires: value.expires }
			: { kind: "invalid" };
	}
}
