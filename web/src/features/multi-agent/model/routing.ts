import { isApprovalDraft } from "../../../lib/workspace/approval.ts";
import type {
	Agent,
	Intent,
	Conversation,
	Entry,
	Work,
} from "../../../lib/workspace/multi-agent.ts";
export function available(agent: Agent) {
	return (
		agent.status === "active" &&
		agent.backend !== null &&
		agent.features.includes("chat")
	);
}
export function matches(a: Agent, query: string) {
	const term = query.trim().toLowerCase().replace(/^@/, "");
	return (
		a.username.toLowerCase().includes(term) ||
		a.display_name.toLowerCase().includes(term)
	);
}
export function orderedAgents(agents: Agent[], ids: string[]) {
	return agents
		.filter(available)
		.sort((a, b) => Number(ids.includes(b.id)) - Number(ids.includes(a.id)));
}
export function directMessages(conversations: Conversation[]) {
	return conversations
		.filter((c) => c.dm && !c.hidden)
		.sort(
			(a, b) =>
				Number(b.pinned) - Number(a.pinned) ||
				Number(BigInt(b.activity_seq) - BigInt(a.activity_seq)),
		);
}
export const needsMention = "Mention an agent or use @all to send.";
export const needsCommand = "Choose a command and its agent from the / menu.";
export type Routing = {
	members: string[];
	intent: Intent;
	// Only a deliberate “Join on send” choice may add someone to a thread.
	invites?: string[];
};
export function validateRoute(
	{ members, intent, invites }: Routing,
	agents: Agent[],
	text: string,
	starting: boolean,
	{ dm = false, files = false } = {},
) {
	if (isApprovalDraft(text))
		return "Choose an allowed action on a live approval in the work bar.";
	const eligible = agents.filter(available);
	const current = eligible.filter((a) => members.includes(a.id));
	if (!current.length || (starting && current.length !== members.length))
		return "Choose available participants before sending.";
	let recipients = current;
	if (intent.kind === "command") {
		const target = current.find((a) => a.id === intent.agent);
		if (
			!target ||
			target.generation !== intent.generation ||
			!target.features.includes("commands") ||
			!target.commands.includes(intent.name) ||
			text.trimStart().split(/\s/, 1)[0] !== `/${intent.name}`
		)
			return needsCommand;
		recipients = [target];
	} else if (
		text.trimStart().startsWith("/") &&
		(current.length > 1 || intent.kind !== "auto")
	)
		return needsCommand;
	if (intent.kind === "mention") {
		if (
			!intent.agents.length ||
			intent.agents.some((id) => !eligible.some((a) => a.id === id))
		)
			return "A selected agent is unavailable. Review your mentions.";
		// A DM proposal goes to the original agent, never the proposed guests.
		if (!dm) {
			if (
				intent.agents.some(
					(id) => !members.includes(id) && !invites?.includes(id),
				)
			)
				return "A mentioned agent is no longer a participant. Remove or reselect them before sending.";
			if (new Set([...members, ...intent.agents]).size > 16)
				return "Choose up to 16 participants including mentions.";
			recipients = eligible.filter((a) => intent.agents.includes(a.id));
		}
	}
	if (intent.kind === "auto" && current.length > 1) {
		recipients = current.filter((a) => a.features.includes("decide"));
		if (!recipients.length) return needsMention;
	}
	if (files) {
		const unsupported = recipients.find(
			(a) => !a.features.includes("attachments"),
		);
		if (unsupported)
			return `@${unsupported.username} cannot receive files. Change the target or remove the attachments.`;
	}
	return "";
}
export function mentionText(intent: Intent, agents: Agent[], text: string) {
	if (intent.kind === "all") return `@all ${text}`.trimEnd();
	if (intent.kind !== "mention") return text;
	return `${intent.agents.map((id) => `@${agents.find((a) => a.id === id)?.username}`).join(" ")} ${text}`.trimEnd();
}
export function entryKey(e: Entry) {
	return `${e.origin}:${e.id}`;
}
export function isReply(e: Entry) {
	return e.origin === "reply" || e.origin === "push";
}
export function unfinished(w: Work) {
	return ["queued", "unknown", "reserved", "accepted"].includes(w.state);
}
// Changes can contain late replies to an earlier round. IDs alone collide on legacy turns.
export function mergeChanges(previous: Entry[], changes: Entry[]) {
	const merged = previous.slice();
	for (const entry of changes) {
		const current = merged.findIndex((e) => entryKey(e) === entryKey(entry));
		if (current >= 0) {
			merged[current] = entry;
			continue;
		}
		let end = merged.length;
		while (end && merged[end - 1].round !== entry.round) end--;
		merged.splice(end || merged.length, 0, entry);
	}
	return merged;
}
