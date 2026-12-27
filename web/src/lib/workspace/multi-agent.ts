import type { Attachment } from "../noise/noise-link.ts";
import type { AgentPairStatus } from "./agent-pairing.ts";

export const multiAgentCapability = "multi_agent_v1";
export const backendNames = {
	hermes: "Hermes",
	open_claw: "OpenClaw",
	acp: "ACP",
	open_ai_compatible: "OpenAI Compatible API",
} as const;
export type Backend = keyof typeof backendNames;
export type ProfileFields = {
	username: string;
	display_name: string;
	avatar: string | null;
	about: string;
};
export type Agent = ProfileFields & {
	id: string;
	manual: boolean;
	suggestion: { id: string; about: string } | null;
	status: "active" | "archived" | "deleted";
	revision: string;
	generation: string;
	backend: Backend | null;
	host: string | null;
	online: boolean;
	features: string[];
	commands: string[];
	library?: string | null;
	knowledge_access?: boolean;
};
export type Conversation = {
	id: string;
	title: string;
	channel: string | null;
	dm: string | null;
	members: string[];
	revision: string;
	activity_seq: string;
	archived: boolean;
	pinned: boolean;
	hidden: boolean;
};
export type Intent =
	| { kind: "auto" }
	| { kind: "all" }
	| { kind: "mention"; agents: string[] }
	| { kind: "command"; agent: string; generation: string; name: string };
export type Entry = {
	id: string;
	round: string;
	origin:
		| "owner"
		| "reply"
		| "push"
		| "handoff_summary"
		| "invited"
		| "removed"
		| "silence"
		| "system";
	author: string | null;
	text: string;
	parent: string | null;
	at: number | null;
	attachments: Attachment[];
	has_activity: boolean;
};
type Notice = {
	id: string;
	chat: string;
	agent: string;
	preview: string;
	unread: boolean;
};
export type Choice = "once" | "session" | "deny";
export type Work = {
	delivery: string;
	round: string;
	generation: string;
	chat: string;
	agent: string;
	state:
		| "queued"
		| "reserved"
		| "accepted"
		| "unknown"
		| "answered"
		| "declined"
		| "cancelled"
		| "failed"
		| "released";
	mode: "direct" | "decide" | "handoff";
	at: number | null;
	progress: string | null;
	approval: { id: string; text: string; choices: Choice[] } | null;
};
export type Activity = { id: string; text: string; at: number | null };
export type CategoryChoice =
	| { kind: "existing"; id: string }
	| { kind: "new"; name: string };
export type HandoffDraft = {
	title: string;
	summary: string;
	category: CategoryChoice;
	members: string[];
};
export type Handoff = Omit<HandoffDraft, "category"> & {
	id: string;
	dm: string;
	agent: string;
	revision: string;
	state:
		| "generating"
		| "pending"
		| "created"
		| "cancelled"
		| "expired"
		| "failed";
	manual: boolean;
	category: CategoryChoice | null;
	created_chat: string | null;
	expires_at: number;
};
export type Lifecycle =
	| "disconnect"
	| "archive"
	| "restore"
	| "delete"
	| "revoke";
export type PairPreview = {
	code: string;
	backend: Backend;
	host: string;
	features: string[];
	expires_at: number;
	revision: string;
};
type Input = {
	message: { id: string; text: string; attachments: string[] };
	intent: Intent;
};
type Revision = { agent: string; revision: string };
type After = { after: string | null };
export type Confirmation = {
	id: string;
	revision: string;
	draft: HandoffDraft;
};
type Requests = {
	knowledge_access: { agent: string; generation: string; enabled: boolean };
	roster: After;
	conversations: After;
	default_agent: { agent: string | null; revision: string };
	edit: Revision & { profile: ProfileFields; suggestion: string | null };
	refresh_bio: Revision;
	dismiss_bio: Revision & { suggestion: string };
	manage: Revision & { generation: string; action: Lifecycle };
	pair_preview: { code: string };
	pair_progress: { code: string };
	pair_decide: {
		code: string;
		revision: string;
		allow: boolean;
		target: string | null;
		generation: string | null;
		profile: ProfileFields | null;
	};
	dm: { agent: string };
	dm_preferences: { chat: string; pinned: boolean; hidden: boolean };
	members: { chat: string; revision: string; members: string[] };
	start: Input & { channel: string; members: string[] };
	send: Input & { chat: string; revision: string };
	history: { chat: string; older: string | null };
	changes: { chat: string; since: string };
	work: After & { chat: string | null; agent: string | null };
	activity: After & { delivery: string };
	resolve: { delivery: string; generation: string; expected: Work["state"] };
	decide: { delivery: string; request: string; choice: Choice };
	inbox: After;
	read: { chat: string; delivery: string };
	read_thread: { chat: string };
	handoffs: After & { dm: string };
	confirm_handoff: Confirmation;
	cancel_handoff: { id: string; revision: string };
	handoff_status: Confirmation;
};
export type Operation = keyof Requests;
export type Command<K extends Operation = Operation> = {
	[P in K]: Requests[P] & { op: P };
}[K];
type Page<T> = { items: T[]; next: string | null };
type Results = {
	ok: object;
	roster: Page<Agent> & {
		default_agent: string | null;
		revision: string;
		supported?: Backend[];
	};
	conversations: Page<Conversation>;
	pair_preview: { preview: PairPreview };
	pair_progress: { status: AgentPairStatus };
	dm: { chat: string };
	sent: { chat: string; round: string; fresh: boolean };
	history: { items: Entry[]; older: string | null; revision: string };
	changes: { items: Entry[]; revision: string; more: boolean };
	reset: object;
	work: Page<Work>;
	activity: Page<Activity>;
	inbox: Page<Notice>;
	handoffs: Page<Handoff>;
	handoff: { proposal: Handoff };
};
type ResultName = keyof Results;
export type Result<K extends ResultName = ResultName> = {
	[P in K]: Results[P] & { op: P };
}[K];
const outcomes = {
	knowledge_access: "ok",
	roster: "roster",
	conversations: "conversations",
	default_agent: "ok",
	edit: "ok",
	refresh_bio: "ok",
	dismiss_bio: "ok",
	manage: "ok",
	pair_preview: "pair_preview",
	pair_progress: "pair_progress",
	pair_decide: "ok",
	dm: "dm",
	dm_preferences: "ok",
	members: "ok",
	start: "sent",
	send: "sent",
	history: "history",
	changes: "changes",
	work: "work",
	activity: "activity",
	resolve: "ok",
	decide: "ok",
	inbox: "inbox",
	read: "ok",
	read_thread: "ok",
	handoffs: "handoffs",
	confirm_handoff: "handoff",
	cancel_handoff: "handoff",
	handoff_status: "handoff",
} as const satisfies Record<Operation, ResultName>;
export const multiAgentReads = new Set<Operation>([
	"roster",
	"conversations",
	"pair_preview",
	"pair_progress",
	"history",
	"changes",
	"work",
	"activity",
	"inbox",
	"handoffs",
	"handoff_status",
]);
export type ResponseFor<K extends Operation> = Result<
	(typeof outcomes)[K] | (K extends "changes" ? "reset" : never)
>;

function check(ok: unknown): asserts ok {
	if (!ok) throw new Error("Invalid multi-agent response.");
}
const string = (x: unknown) => typeof x === "string";
const nullable = (x: unknown) => x === null || string(x);
const strings = (x: unknown) => Array.isArray(x) && x.every(string);
const bool = (x: unknown) => typeof x === "boolean";
const backend = (x: unknown) => string(x) && Object.hasOwn(backendNames, x);
function validHandoff(p: Handoff) {
	return (
		string(p.id) &&
		string(p.dm) &&
		string(p.agent) &&
		string(p.revision) &&
		[
			"generating",
			"pending",
			"created",
			"cancelled",
			"expired",
			"failed",
		].includes(p.state) &&
		bool(p.manual) &&
		string(p.title) &&
		string(p.summary) &&
		strings(p.members) &&
		nullable(p.created_chat) &&
		Number.isSafeInteger(p.expires_at) &&
		(p.category === null ||
			(p.category.kind === "existing"
				? string(p.category.id)
				: p.category.kind === "new" && string(p.category.name)))
	);
}
export function decodeResult(raw: unknown): Result {
	const r = raw as Result;
	check(r && typeof r === "object" && string(r.op));
	if ("items" in r) check(Array.isArray(r.items));
	switch (r.op) {
		case "ok":
		case "reset":
			break;
		case "roster":
			check(
				nullable(r.next) &&
					nullable(r.default_agent) &&
					string(r.revision) &&
					(r.supported === undefined ||
						(Array.isArray(r.supported) && r.supported.every(backend))) &&
					r.items.every(
						(a) =>
							string(a.id) &&
							string(a.username) &&
							string(a.display_name) &&
							nullable(a.avatar) &&
							string(a.about) &&
							bool(a.manual) &&
							(a.suggestion === null ||
								(string(a.suggestion.id) && string(a.suggestion.about))) &&
							["active", "archived", "deleted"].includes(a.status) &&
							string(a.revision) &&
							string(a.generation) &&
							(a.backend === null || backend(a.backend)) &&
							nullable(a.host) &&
							bool(a.online) &&
							strings(a.features) &&
							strings(a.commands) &&
							(a.library === undefined || nullable(a.library)) &&
							(a.knowledge_access === undefined || bool(a.knowledge_access)),
					),
			);
			break;
		case "conversations":
			check(
				nullable(r.next) &&
					r.items.every(
						(c) =>
							string(c.id) &&
							string(c.title) &&
							nullable(c.channel) &&
							nullable(c.dm) &&
							(c.channel === null) !== (c.dm === null) &&
							strings(c.members) &&
							string(c.revision) &&
							string(c.activity_seq) &&
							/^\d+$/.test(c.activity_seq) &&
							bool(c.archived) &&
							bool(c.pinned) &&
							bool(c.hidden),
					),
			);
			break;
		case "pair_preview": {
			const p = r.preview;
			check(
				string(p.code) &&
					backend(p.backend) &&
					string(p.host) &&
					strings(p.features) &&
					Number.isSafeInteger(p.expires_at) &&
					string(p.revision),
			);
			break;
		}
		case "pair_progress":
			check(
				[
					"waiting",
					"connecting",
					"connected",
					"denied",
					"expired",
					"superseded",
				].includes(r.status),
			);
			break;
		case "dm":
			check(string(r.chat));
			break;
		case "sent":
			check(string(r.chat) && string(r.round) && bool(r.fresh));
			break;
		case "history":
		case "changes":
			check(
				(r.op === "history" ? nullable(r.older) : bool(r.more)) &&
					string(r.revision) &&
					r.items.every(
						(e) =>
							string(e.id) &&
							string(e.round) &&
							[
								"owner",
								"reply",
								"push",
								"handoff_summary",
								"invited",
								"removed",
								"silence",
								"system",
							].includes(e.origin) &&
							nullable(e.author) &&
							string(e.text) &&
							nullable(e.parent) &&
							(e.at === null || Number.isSafeInteger(e.at)) &&
							bool(e.has_activity) &&
							Array.isArray(e.attachments) &&
							e.attachments.every(
								(a) =>
									string(a.id) &&
									string(a.filename) &&
									string(a.mime) &&
									Number.isSafeInteger(a.size) &&
									a.size >= 0 &&
									["image", "audio", "video", "file"].includes(a.kind),
							),
					),
			);
			break;
		case "work":
			check(
				nullable(r.next) &&
					r.items.every(
						(w) =>
							string(w.delivery) &&
							string(w.round) &&
							string(w.generation) &&
							string(w.chat) &&
							string(w.agent) &&
							[
								"queued",
								"reserved",
								"accepted",
								"unknown",
								"answered",
								"declined",
								"cancelled",
								"failed",
								"released",
							].includes(w.state) &&
							["direct", "decide", "handoff"].includes(w.mode) &&
							nullable(w.progress) &&
							(w.at === null || Number.isSafeInteger(w.at)) &&
							(w.approval === null ||
								(string(w.approval.id) &&
									string(w.approval.text) &&
									Array.isArray(w.approval.choices) &&
									w.approval.choices.every((c) =>
										["once", "session", "deny"].includes(c),
									))),
					),
			);
			break;
		case "activity":
			check(
				nullable(r.next) &&
					r.items.every(
						(a) =>
							string(a.id) &&
							string(a.text) &&
							(a.at === null || Number.isSafeInteger(a.at)),
					),
			);
			break;
		case "inbox":
			check(
				nullable(r.next) &&
					r.items.every(
						(n) =>
							string(n.id) &&
							string(n.chat) &&
							string(n.agent) &&
							string(n.preview) &&
							bool(n.unread),
					),
			);
			break;
		case "handoffs":
			check(nullable(r.next) && r.items.every(validHandoff));
			break;
		case "handoff":
			check(validHandoff(r.proposal));
			break;
		default:
			check(false);
	}
	return r;
}
export function decodeMultiAgent<K extends Operation>(op: K, raw: unknown) {
	const r = decodeResult(raw);
	check(r.op === outcomes[op] || (op === "changes" && r.op === "reset"));
	return r as ResponseFor<K>;
}
export async function collectPages<T extends Page<unknown>>(
	read: (after: string | null) => Promise<T>,
) {
	let page = await read(null);
	const items = [...page.items];
	const seen = new Set<string>();
	while (page.next !== null) {
		check(!seen.has(page.next));
		seen.add(page.next);
		page = await read(page.next);
		items.push(...page.items);
	}
	// Each roster page reports the current default and its preference revision.
	return { ...page, items } as T;
}
