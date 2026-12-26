import { useRef, useState } from "react";
import type { Editor } from "@tiptap/core";
import { Button } from "../../../components/ui/button.tsx";
import { Dialog } from "../../../components/ui/dialog.tsx";
import { useSubmit } from "../../../hooks/use-submit.ts";
import { isApprovalDraft } from "../../../lib/workspace/approval.ts";
import type { Channel, Draft } from "../../../lib/workspace/models.ts";
import {
	type Conversation,
	type Intent,
	type Command,
	backendNames,
} from "../../../lib/workspace/multi-agent.ts";
import {
	ComposerEditor,
	ComposerActions,
	composerLimit,
	sendableDraft,
	literalDraft,
	saveComposerDraft,
	type TargetMenu,
	type ComposerEditorHandle,
} from "../../composer/index.ts";
import { attachmentDraft } from "../../media/index.ts";
import { useAgents } from "../hooks/context.ts";
import {
	available,
	validateRoute,
	mentionText,
	orderedAgents,
	matches,
	needsCommand,
	needsMention,
	type Routing,
} from "../model/routing.ts";
import { PickMembers } from "./identity.tsx";

type Selection = Routing & { submission?: Command<"send" | "start"> };
// The session replaces this map on sign-out or a workspace/device change, not reconnect.
const selections = new WeakMap<Map<string, Draft>, Map<string, Selection>>();
type Menu = { kind: "@" | "/"; query: string; from?: number; to?: number };
type Option = {
	label: string;
	group?: string;
	intent: Intent;
	invite?: string;
};
function menuAt(editor: Editor): Menu | undefined {
	const { selection } = editor.state;
	const { $from } = selection;
	if (
		!selection.empty ||
		$from.depth !== 1 ||
		$from.parent.type.name !== "paragraph" ||
		editor.isActive("code")
	)
		return;
	const prefix = $from.parent.textBetween(0, $from.parentOffset, "\n", "\n");
	const mention = prefix.match(/(?:^|\s)@([^\s@]*)$/u);
	if (mention)
		return {
			kind: "@",
			query: mention[1],
			from: $from.pos - mention[1].length - 1,
			to: $from.pos,
		};
	if ($from.index(0) === 0 && /^\/[^\s/]*$/.test(prefix))
		return { kind: "/", query: prefix.slice(1) };
}
export function AgentComposer({
	chat,
	channel,
	sent,
}: {
	chat?: Conversation;
	channel?: Channel;
	sent?: () => void;
}) {
	const {
		server,
		agents,
		roster,
		drafts,
		attachmentDrafts,
		setAttachmentDrafts,
		report,
		refresh,
	} = useAgents();
	const key = chat ? `ma/reply/${chat.id}` : `ma/start/${channel?.id}`;
	let session = selections.get(drafts);
	if (!session) {
		session = new Map();
		selections.set(drafts, session);
	}
	const routes = session;
	const initial = agents.find(
		(a) => a.id === roster?.default_agent && available(a),
	);
	const [selection, setSelection] = useState<Selection>(
		() =>
			routes.get(key) ?? {
				members: initial ? [initial.id] : [],
				intent: { kind: "auto" },
			},
	);
	const { intent, invites } = selection;
	const members = chat
		? chat.dm
			? [chat.dm]
			: chat.members
		: selection.members;
	const [picking, pick] = useState(false);
	const [menu, show] = useState<Menu>();
	const [index, highlight] = useState(0);
	const [hint, setHint] = useState("");
	const editorRef = useRef<ComposerEditorHandle>(null);
	const form = useRef<HTMLFormElement>(null);
	const { busy, submit } = useSubmit(report);
	const files = attachmentDraft(
		attachmentDrafts,
		setAttachmentDrafts,
		key,
		server,
		report,
	);
	const blocked = busy || server.offline;
	function update(next: Selection) {
		routes.set(key, next);
		setSelection(next);
		setHint("");
	}
	function target(intent: Intent, invite?: string) {
		const joining =
			intent.kind === "mention"
				? intent.agents.filter(
						(id) =>
							!members.includes(id) && (id === invite || invites?.includes(id)),
					)
				: undefined;
		update({ members, intent, invites: joining });
	}
	function open(next?: Menu) {
		show(next);
		highlight(0);
	}
	const options: Option[] = [];
	const selected =
		intent.kind === "mention"
			? intent.agents
			: intent.kind === "command"
				? [intent.agent]
				: [];
	const name = (id: string) =>
		agents.find((a) => a.id === id)?.username ?? "unavailable";
	if (menu) {
		if (
			menu.kind === "@" &&
			!chat?.dm &&
			"all".startsWith(menu.query.toLowerCase())
		)
			options.push({
				label: "@all · Everyone in this thread",
				intent: { kind: "all" },
			});
		for (const a of orderedAgents(agents, members)) {
			const member = members.includes(a.id);
			if (menu.kind === "@" && matches(a, menu.query)) {
				const action = member
					? ""
					: chat?.dm
						? " · Propose a thread"
						: " · Join on send";
				options.push({
					label: `${a.display_name} @${a.username}${a.online ? "" : " · Offline"}${a.features.includes("decide") ? "" : " · Mention only"}${action}`,
					invite: member || chat?.dm ? undefined : a.id,
					intent: {
						kind: "mention",
						agents: [
							...new Set([
								...(intent.kind === "mention" ? selected : []),
								a.id,
							]),
						],
					},
				});
			} else if (
				menu.kind === "/" &&
				member &&
				a.features.includes("commands")
			) {
				for (const command of a.commands.filter(
					(n) =>
						!isApprovalDraft(`/${n}`) && n.startsWith(menu.query.toLowerCase()),
				))
					options.push({
						group: `${a.display_name} @${a.username} · ${a.backend && backendNames[a.backend]}`,
						label: `/${command}`,
						intent: {
							kind: "command",
							agent: a.id,
							generation: a.generation,
							name: command,
						},
					});
			}
		}
	}
	function choose(editor: Editor, item: Option) {
		if (blocked || !editor.isEditable || editor.view.composing) return;
		if (item.intent.kind === "command") {
			const first = editor.state.doc.firstChild;
			const command = `/${item.intent.name}`;
			if (first?.type.name === "paragraph") {
				// Each hard break occupies one document position. textContent would
				// fold the next line into the token, deleting arguments on reselect.
				const line = first.textBetween(0, first.content.size, "\n", "\n");
				const token = line.match(/^[ \t]*\/\S*/)?.[0] ?? "";
				editor
					.chain()
					.focus()
					.insertContentAt(
						{ from: 1, to: 1 + token.length },
						command + (!token || line.length === token.length ? " " : ""),
					)
					.run();
			} else {
				editor
					.chain()
					.focus()
					.insertContentAt(0, {
						type: "paragraph",
						content: [{ type: "text", text: command }],
					})
					.run();
			}
		} else if (menu?.from !== undefined && menu.to !== undefined)
			editor
				.chain()
				.focus()
				.deleteRange({ from: menu.from, to: menu.to })
				.run();
		else editor.commands.focus();
		target(item.intent, item.invite);
		open();
	}
	const menuProps: TargetMenu = {
		changed(editor, paste) {
			open(paste ? undefined : menuAt(editor));
		},
		close() {
			open();
		},
		keyDown(editor, event) {
			if (
				!menu ||
				event.isComposing ||
				editor.view.composing ||
				event.keyCode === 229 ||
				event.metaKey ||
				event.ctrlKey ||
				event.shiftKey ||
				event.altKey
			)
				return false;
			if (!["Escape", "Enter", "ArrowUp", "ArrowDown"].includes(event.key))
				return false;
			event.preventDefault();
			if (event.key === "Escape") open();
			else if (event.key === "Enter") {
				if (options[index]) choose(editor, options[index]);
				else open();
			} else if (options.length) {
				const next =
					(index + (event.key === "ArrowUp" ? -1 : 1) + options.length) %
					options.length;
				highlight(next);
				form.current
					?.querySelectorAll(".ma-option")
					[next]?.scrollIntoView({ block: "nearest" });
			}
			return true;
		},
		render(editor) {
			return (
				<>
					{menu && (
						<section
							className="composer-slash-menu ma-menu"
							aria-label={menu.kind === "/" ? "Commands" : "Mentions"}
						>
							{!options.length && <p>No matching agents or commands.</p>}
							{menu.kind === "/" && !!options.length && (
								<p>Selecting a command only fills your draft.</p>
							)}
							{options.map((item, i) => (
								<div key={`${item.group ?? ""}:${item.label}`}>
									{item.group && item.group !== options[i - 1]?.group && (
										<p className="eyebrow">{item.group}</p>
									)}
									<Button
										className="ma-option"
										aria-pressed={index === i}
										type="button"
										variant="ghost"
										onMouseDown={(e) => e.preventDefault()}
										onClick={() => editor && choose(editor, item)}
									>
										{item.label}
									</Button>
								</div>
							))}
						</section>
					)}
					<div className="ma-row ma-routing">
						{!chat && (
							<Button
								type="button"
								variant="outline"
								disabled={blocked}
								onClick={() => pick(true)}
							>
								Participants ·{" "}
								{members.map((id) => `@${name(id)}`).join(", ") || "Choose"}
							</Button>
						)}
						{(["@", "/"] as const).map((kind) => (
							<Button
								type="button"
								disabled={blocked}
								variant="ghost"
								key={kind}
								aria-label={
									kind === "@" ? "Mention an agent" : "Choose command"
								}
								onMouseDown={(e) => e.preventDefault()}
								onClick={() => {
									editor?.commands.focus();
									open({ kind, query: "" });
								}}
							>
								{kind}
							</Button>
						))}
						{intent.kind === "all" && (
							<Button
								type="button"
								variant="secondary"
								disabled={blocked}
								onClick={() => target({ kind: "auto" })}
							>
								@all ×
							</Button>
						)}
						{selected.map((id) => (
							<Button
								type="button"
								key={id}
								variant="secondary"
								disabled={blocked}
								onClick={() =>
									target(
										selected.length === 1
											? { kind: "auto" }
											: {
													kind: "mention",
													agents: selected.filter((k) => k !== id),
												},
									)
								}
							>
								@{name(id)} ×
							</Button>
						))}
						{intent.kind === "command" && members.includes(intent.agent) && (
							<small>Only @{name(intent.agent)} will run this command.</small>
						)}
						{intent.kind === "mention" &&
							selected.some((id) => !members.includes(id)) && (
								<small>
									{chat?.dm
										? "Review a summary before sharing."
										: selected.some(
													(id) =>
														!members.includes(id) && !invites?.includes(id),
												)
											? "Participant removed. Review your mentions."
											: "New participants join on send and can read full history."}
								</small>
							)}
					</div>
				</>
			);
		},
	};
	return (
		<>
			<form
				ref={form}
				id={chat ? "compose" : "create"}
				data-category={channel?.id}
				method="post"
				onSubmit={submit(async () => {
					if (blocked) return;
					const raw = drafts.get(key)?.text ?? "";
					const text = mentionText(intent, agents, raw);
					if (text.length > composerLimit) {
						setHint("Keep the message and mentions within 8,000 characters.");
						return;
					}
					if (!sendableDraft(text, files)) return;
					const issue = validateRoute(
						{ members, intent, invites },
						agents,
						raw,
						!chat,
						{
							dm: !!chat?.dm,
							files: !!files.ids.length,
						},
					);
					if (issue) {
						setHint(issue);
						if (issue === needsCommand || issue === needsMention) {
							form.current
								?.querySelector<HTMLElement>("[contenteditable]")
								?.focus();
							open({ kind: issue === needsCommand ? "/" : "@", query: "" });
						}
						return;
					}
					const previous = selection.submission;
					const input = {
						message: {
							id: previous?.message.id ?? crypto.randomUUID(),
							text,
							attachments: files.ids,
						},
						intent,
					};
					const request: Command<"send" | "start"> = chat
						? { op: "send", chat: chat.id, revision: chat.revision, ...input }
						: { op: "start", channel: channel?.id ?? "", members, ...input };
					if (previous && JSON.stringify(request) !== JSON.stringify(previous))
						throw new Error(
							"The previous send was not confirmed. Review your conversation and edit the draft before sending.",
						);
					const pending = { members, intent, invites, submission: request };
					update(pending);
					const route = location.hash;
					try {
						const result = await server.multi(request);
						refresh();
						if (routes.get(key) !== pending) return;
						routes.delete(key);
						drafts.delete(key);
						files.clear();
						if (!form.current?.isConnected || location.hash !== route) return;
						editorRef.current?.clear();
						setSelection({
							members: initial ? [initial.id] : [],
							intent: { kind: "auto" },
						});
						open();
						if (chat) sent?.();
						else location.hash = result.chat;
					} catch (error) {
						if (!server.signal.aborted && routes.get(key) === pending) {
							update({ members, intent, invites });
							refresh();
							if (
								error instanceof Error &&
								error.message.includes(needsMention)
							) {
								setHint(needsMention);
								open({ kind: "@", query: "" });
							}
						}
						throw error;
					}
				})}
			>
				{hint && (
					<p role="alert" className="ma-hint">
						{hint}
					</p>
				)}
				<ComposerEditor
					ref={editorRef}
					id={chat ? "text" : "first-message"}
					label={chat ? "Reply" : `New thread in ${channel?.name}`}
					placeholder={
						chat
							? "Write a reply…"
							: "Write the first message for a new thread…"
					}
					initialMarkdown={drafts.get(key)?.text ?? ""}
					initialLiteralContent={literalDraft(drafts.get(key))}
					server={server}
					targetMenu={menuProps}
					onMarkdownChange={(value, literal) => {
						saveComposerDraft(
							drafts,
							key,
							{ id: crypto.randomUUID(), text: value },
							literal,
						);
						update({ members, intent, invites });
					}}
					blocked={blocked}
					hasAttachments={
						files.ids.length > 0 ||
						intent.kind === "mention" ||
						intent.kind === "all"
					}
					actions={(limit, formatToggle) => (
						<ComposerActions
							files={files}
							busy={busy}
							blocked={blocked}
							mode={chat ? "reply" : "start"}
							limit={limit}
							formatToggle={formatToggle}
						/>
					)}
				/>
			</form>
			<Dialog
				open={picking}
				onOpenChange={pick}
				className="ma-dialog"
				aria-label="Choose participants"
			>
				<h2>Participants</h2>
				<PickMembers
					ids={members}
					change={(members) =>
						update({
							members,
							intent,
							invites: invites?.filter((id) => !members.includes(id)),
						})
					}
				/>
				<Button type="button" onClick={() => pick(false)}>
					Done
				</Button>
			</Dialog>
		</>
	);
}
