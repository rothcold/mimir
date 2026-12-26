import { useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { CSPProvider } from "@base-ui/react/csp-provider";
import vectors from "../../../server/noise-protocol/vectors/multi-agent-v1.json";
import { NoiseLink } from "../../src/lib/noise/noise-link.ts";
import { WorkspaceClient } from "../../src/lib/workspace/client.ts";
import { WorkspacePage } from "../../src/pages/workspace-page.tsx";
import type { Command, Result } from "../../src/lib/workspace/multi-agent.ts";
import "../../src/assets/app.css";
import "../../src/assets/multi-agent.css";

// Replace the authenticated link at its message boundary. The real WorkspaceClient
// handles status negotiation, operation correlation and pagination.
const calls: Command[] = [];
const errors: string[] = [];
const fixture = { calls, errors, dropConfirmation: false };
const response = (op: string) =>
	structuredClone(vectors.outcomes.find((r) => r.result.op === op)?.result);
const roster = response("roster") as Result<"roster">;
roster.next = null;
roster.default_agent = "a1";
roster.items = roster.items.slice(0, 2).map((a) => ({
	...a,
	avatar: null,
	features: ["chat", "commands", "bio"],
	commands: ["model"],
	status: "active",
}));
const conversations = response("conversations") as Result<"conversations">;
const history = response("history") as Result<"history">;
history.older = null;
history.items[0].attachments = [];
const inbox = response("inbox") as Result<"inbox">;
inbox.next = null;
const proposal = {
	...(response("handoffs") as Result<"handoffs">).items[0],
	state: "pending",
	manual: true,
	members: ["a1", "a2"],
	expires_at: 2147483647,
};
const device = { id: crypto.randomUUID(), expires_at: 2147483647 };
let requested = false;
let approved = false;
function multi(c: Command) {
	calls.push(c);
	switch (c.op) {
		case "roster":
			return roster;
		case "conversations":
			return {
				...conversations,
				items: conversations.items.slice(
					c.after ? 1 : 0,
					c.after ? undefined : 1,
				),
				next: c.after ? null : "9007199254740995",
			};
		case "history":
			return { ...history, items: c.chat === "t1" ? history.items : [] };
		case "changes":
			return { op: c.op, items: [], revision: c.since, more: false };
		case "work":
			return {
				op: c.op,
				next: null,
				items:
					!approved &&
					(!c.chat || c.chat === "t1") &&
					(!c.agent || c.agent === "a2")
						? [
								{
									delivery: "unfinished",
									round: "r1",
									chat: "t1",
									agent: "a2",
									state: "accepted",
									generation: "1",
									mode: "direct",
									at: null,
									progress: null,
									approval: {
										id: "review",
										text: "Review map?",
										choices: ["once", "deny"],
									},
								},
							]
						: [],
			};
		case "resolve":
		case "decide":
			approved = true;
			break;
		case "inbox":
			return inbox;
		case "read":
		case "read_thread":
			for (const n of inbox.items)
				if (
					n.chat === c.chat &&
					(c.op === "read_thread" || n.id === c.delivery)
				)
					n.unread = false;
			break;
		case "send":
			if (c.chat === "dm1") requested = true;
			return { op: "sent", chat: c.chat, round: "new", fresh: true };
		case "start":
			return { op: "sent", chat: "t1", round: "new", fresh: true };
		case "dm":
			return { op: "dm", chat: "dm1" };
		case "handoffs":
			return { op: "handoffs", items: requested ? [proposal] : [], next: null };
		case "confirm_handoff":
			Object.assign(proposal, c.draft, {
				state: "created",
				created_chat: "t1",
			});
			return { op: "handoff", proposal };
		case "handoff_status":
			return { op: "handoff", proposal };
		case "activity":
			return {
				op: "activity",
				items: [{ id: "event", at: null, text: "Map checked" }],
				next: null,
			};
		case "pair_preview":
			return {
				...response("pair_preview"),
				preview: {
					...response("pair_preview")?.preview,
					expires_at: 2147483647,
				},
			};
		case "pair_progress":
			return { op: "pair_progress", status: "connected" };
		case "edit":
			Object.assign(roster.items[0], c.profile, { suggestion: null });
			break;
		case "default_agent":
			roster.default_agent = c.agent;
			break;
		case "members":
			conversations.items[0].members = c.members;
			break;
		case "dm_preferences":
			Object.assign(conversations.items[1], {
				pinned: c.pinned,
				hidden: c.hidden,
			});
			break;
		default:
			break;
	}
	return { op: "ok" };
}
const link = {
	open: true,
	proof: () => new Uint8Array(32),
	close() {},
	async outcome(request: { type: string; command: Command }) {
		switch (request.type) {
			case "status":
				return vectors.statuses.at(-1);
			case "resume_browser":
			case "register_browser":
				return { type: "device", device };
			case "categories":
				return {
					type: "categories",
					page: {
						items: [{ id: "general", name: "General", archived: false }],
						next: null,
					},
				};
			case "profile":
				return {
					type: "profile",
					profile: {
						owner: { name: "You", avatar: null },
						agent: { name: "", avatar: null },
					},
				};
			case "devices":
				return {
					type: "devices",
					current: device.id,
					page: { items: [], next: null },
				};
			case "multi_agent":
				if (
					request.command.op === "confirm_handoff" &&
					fixture.dropConfirmation
				) {
					fixture.dropConfirmation = false;
					multi(request.command);
					throw new Error("synthetic lost response");
				}
				return {
					type: "multi_agent",
					result: structuredClone(multi(request.command)),
				};
			default:
				throw new Error(`Unexpected legacy command: ${request.type}`);
		}
	},
};
NoiseLink.connect = async () => link as unknown as NoiseLink;
const server = new WorkspaceClient({
	backend: {
		id: "fixture",
		label: "Synthetic",
		scope: "fixture",
		path: "/noise",
	},
	pin: "0".repeat(64),
});
const drafts = new Map();
const report = (message: string) => {
	if (message) errors.push(message);
};
function Workspace() {
	const [client, replace] = useState(server);
	useEffect(() => {
		client.onLost(() => {
			const next = new WorkspaceClient(server.selection);
			void next.check().then(() => replace(next));
		});
	}, [client]);
	const [files, setFiles] = useState({});
	return (
		<CSPProvider disableStyleElements>
			<WorkspacePage
				server={client}
				mediaClient={client}
				drafts={drafts}
				attachmentDrafts={files}
				setAttachmentDrafts={setFiles}
				report={report}
				expire={report}
			/>
		</CSPProvider>
	);
}
Object.assign(window, { fixture });
async function start() {
	await server.check({ restore: false });
	await server.enroll({ owner_token: "synthetic" }, "Fixture");
	const root = document.getElementById("root");
	if (root) createRoot(root).render(<Workspace />);
}
void start();
