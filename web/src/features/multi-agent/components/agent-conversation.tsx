import { useEffect, useState } from "react";
import { Button } from "../../../components/ui/button.tsx";
import { Input } from "../../../components/ui/input.tsx";
import { Dialog } from "../../../components/ui/dialog.tsx";
import { MessageTime } from "../../../components/message-time.tsx";
import { useSubmit } from "../../../hooks/use-submit.ts";
import type { Profile } from "../../../lib/workspace/models.ts";
import {
	collectPages,
	type Activity,
	type Agent,
	type Conversation,
	type Entry,
} from "../../../lib/workspace/multi-agent.ts";
import { failure } from "../../../utils/report.ts";
import { ReplyBody, ThreadTitle } from "../../conversations/index.ts";
import type { BrowserAlerts, InboxState } from "../../inbox/index.ts";
import { IdentityAvatar } from "../../profile/index.ts";
import { SentAttachments } from "../../media/index.ts";
import { archivedThreadReason } from "../../workspace/index.ts";
import { useAgents } from "../hooks/context.ts";
import { useWork } from "../hooks/use-work.ts";
import { useAgentHistory } from "../hooks/use-agent-history.ts";
import { available, entryKey, isReply, matches } from "../model/routing.ts";
import { AvatarMark, Identity } from "./identity.tsx";
import { AgentComposer } from "./agent-composer.tsx";
import { WorkList, WorkBar } from "./work.tsx";
import { HandoffCard } from "./handoff.tsx";

function Participants({
	chat,
	close,
}: {
	chat: Conversation;
	close: () => void;
}) {
	const { server, agents, refresh, report } = useAgents();
	const [query, search] = useState("");
	const [removing, setRemoving] = useState<Agent>();
	const { busy, submit } = useSubmit(report);
	const { work, reload } = useWork(chat.id, removing?.id ?? null);
	async function save(members: string[]) {
		try {
			await server.multi({
				op: "members",
				chat: chat.id,
				revision: chat.revision,
				members,
			});
			close();
		} finally {
			refresh();
			reload();
		}
	}
	const remaining = chat.members.filter((id) => id !== removing?.id);
	return (
		<Dialog
			open
			onOpenChange={(open) => {
				if (!open) close();
			}}
			className="ma-dialog"
			aria-label="Thread participants"
		>
			{removing ? (
				<>
					<h2>Remove @{removing.username}?</h2>
					<p>
						Only this thread is affected. Participants stay until you remove
						them. Past messages and Activity remain.
					</p>
					{!remaining.length && (
						<p>
							This is the last participant. The thread will be read-only until
							you add someone.
						</p>
					)}
					<WorkList work={work} reload={reload} />
					<form className="ma-row" onSubmit={submit(() => save(remaining))}>
						<Button
							type="button"
							variant="outline"
							onClick={() => setRemoving(undefined)}
						>
							Cancel
						</Button>
						<Button
							type="submit"
							variant="destructive"
							disabled={busy || work?.length !== 0}
						>
							Remove participant
						</Button>
					</form>
				</>
			) : (
				<>
					<h2>Participants</h2>
					<p>
						Participants can read the full history, including earlier messages.
					</p>
					<Input
						type="search"
						aria-label="Find an agent"
						placeholder="Name or username"
						value={query}
						onChange={(e) => search(e.target.value)}
					/>
					{[true, false].map((member) => (
						<section key={String(member)}>
							<h3>{member ? "In this thread" : "Add a participant"}</h3>
							{agents
								.filter(
									(a) =>
										chat.members.includes(a.id) === member &&
										(member || available(a)) &&
										matches(a, query),
								)
								.map((a) => (
									<div key={a.id} className="ma-row">
										<Identity agent={a} />
										{member ? (
											<Button
												type="button"
												variant="outline"
												onClick={() => setRemoving(a)}
											>
												Remove
											</Button>
										) : (
											<form
												onSubmit={submit(() => save([...chat.members, a.id]))}
											>
												<Button
													type="submit"
													disabled={busy || chat.members.length >= 16}
												>
													Add
												</Button>
											</form>
										)}
									</div>
								))}
						</section>
					))}
					<Button type="button" variant="outline" onClick={close}>
						Done
					</Button>
				</>
			)}
		</Dialog>
	);
}
function ActivityLog({ delivery }: { delivery: string }) {
	const { server, report } = useAgents();
	const [open, toggle] = useState(false);
	const [steps, setSteps] = useState<Activity[]>();
	useEffect(() => {
		if (!open) return;
		const controller = new AbortController();
		const { signal } = controller;
		void collectPages((after) =>
			server.multi({ op: "activity", delivery, after }, signal),
		).then(
			(page) => {
				if (!signal.aborted) setSteps(page.items);
			},
			(e) => {
				if (!signal.aborted) report(failure(e));
			},
		);
		return () => controller.abort();
	}, [delivery, open, server, report]);
	return (
		<div className="ma-activity">
			<Button
				type="button"
				variant="ghost"
				aria-expanded={open}
				onClick={() => toggle(!open)}
			>
				Activity {open ? "−" : "+"}
			</Button>
			{open &&
				(steps ? (
					steps.map((step) => (
						<p key={step.id}>
							<MessageTime seconds={step.at ?? undefined} /> {step.text}
						</p>
					))
				) : (
					<p>Loading activity…</p>
				))}
		</div>
	);
}
type ThreadProps = {
	chat: Conversation;
	inbox: InboxState;
	alerts: BrowserAlerts;
	profile?: Profile;
	obscured: boolean;
};
function Message({
	entry: e,
	chat,
	inbox,
	alerts,
	profile,
	obscured,
}: ThreadProps & { entry: Entry }) {
	const { agents, mediaClient, report } = useAgents();
	const agent = agents.find((a) => a.id === e.author);
	const reply = isReply(e);
	if (!reply && e.origin !== "owner" && e.origin !== "handoff_summary")
		return (
			<p className="ma-event">
				{e.origin === "silence" ? "No agents responded" : e.text}
			</p>
		);
	const marked = reply && inbox.unreadAtOpen?.has(e.id);
	return (
		<article
			className="turn"
			data-turn={e.id}
			data-round={e.round}
			data-origin={e.origin}
		>
			<div
				className={agent ? "assistant-turn" : "user-turn"}
				data-unread={marked || undefined}
				tabIndex={marked ? -1 : undefined}
			>
				{agent ? (
					<AvatarMark agent={agent} />
				) : (
					<IdentityAvatar
						identity="owner"
						id={profile?.owner.avatar}
						base={mediaClient}
					/>
				)}
				<p className="speaker">
					<span className="speaker-name">
						{agent
							? `${agent.display_name} @${agent.username}${agent.status === "deleted" ? " · Deleted agent" : ""}`
							: e.author
								? "Agent"
								: profile?.owner.name || "You"}
					</span>
					<span className="turn-index">
						{e.origin === "handoff_summary"
							? "Confirmed summary"
							: reply
								? "Reply"
								: "Message"}
					</span>
					{marked && <span className="turn-index reply-unread">Unread</span>}
					<MessageTime seconds={e.at ?? undefined} />
				</p>
				{reply ? (
					<ReplyBody
						text={e.text}
						id={e.id}
						chat={chat.id}
						read={
							!inbox.unreadAtOpen ||
							!inbox.events?.some(
								(n) => n.chat === chat.id && n.request === e.id && n.unread,
							)
						}
						alert={alerts.fresh.current.has(e.id)}
						obscured={obscured}
						onRead={inbox.onRead}
						notify={alerts.notify}
					/>
				) : (
					<p className="message">{e.text}</p>
				)}
				{!!e.attachments.length && (
					<SentAttachments
						items={e.attachments}
						base={mediaClient}
						report={report}
					/>
				)}
				{e.has_activity && <ActivityLog delivery={e.id} />}
			</div>
		</article>
	);
}
export function AgentConversation(props: ThreadProps) {
	const { chat, inbox } = props;
	const { directory, server, agents, report, refresh } = useAgents();
	const [participants, manage] = useState(false);
	const [controls, setControls] = useState(false);
	const { busy, submit } = useSubmit(report);
	const thread = directory.chats.find((c) => c.id === chat.id);
	const channel = directory.channels.find((c) => c.id === thread?.channel);
	const dm = agents.find((a) => a.id === chat.dm);
	const members = agents.filter((a) =>
		chat.dm ? a.id === chat.dm : chat.members.includes(a.id),
	);
	const notices = inbox.events?.filter((n) => n.chat === chat.id);
	const history = useAgentHistory(chat.id, notices?.[0]?.request);
	const tasks = useWork(chat.id, null, !!chat.dm);
	const reason = thread && channel ? archivedThreadReason(thread, channel) : "";
	const markRead = notices?.some((n) => n.unread)
		? () => void inbox.markRead(chat.id)
		: undefined;
	const firstUnread =
		inbox.unreadAtOpen?.size && history.loaded
			? () => void history.older(inbox.unreadAtOpen)
			: undefined;
	async function preferences(pinned: boolean, hidden: boolean) {
		await server.multi({ op: "dm_preferences", chat: chat.id, pinned, hidden });
		refresh();
	}
	return (
		<section className="conversation ma-chat" aria-labelledby="thread-heading">
			<div className="pane-head">
				{chat.dm ? (
					<>
						<p className="eyebrow">Direct messages</p>
						<h1 id="thread-heading">{dm?.display_name ?? chat.title}</h1>
						<div className="ma-row">
							{dm && dm.status !== "deleted" && (
								<a href={`#agents/${dm.id}`}>@{dm.username}</a>
							)}
							<form
								onSubmit={submit(() => preferences(!chat.pinned, chat.hidden))}
							>
								<Button variant="ghost" type="submit" disabled={busy}>
									{chat.pinned ? "Unpin conversation" : "Pin conversation"}
								</Button>
							</form>
							<form
								onSubmit={submit(() => preferences(chat.pinned, !chat.hidden))}
							>
								<Button variant="ghost" type="submit" disabled={busy}>
									{chat.hidden ? "Show in sidebar" : "Hide from sidebar"}
								</Button>
							</form>
							{firstUnread && (
								<Button type="button" variant="outline" onClick={firstUnread}>
									First unread
								</Button>
							)}
							{markRead && (
								<Button type="button" variant="ghost" onClick={markRead}>
									Mark all read
								</Button>
							)}
						</div>
					</>
				) : (
					thread &&
					channel && (
						<>
							<ThreadTitle
								title={thread.title}
								channel={channel}
								channels={directory.channels.filter((c) => !c.archived)}
								move={async (destination) => {
									const saved = await server.call("move_thread", {
										id: chat.id,
										channel: destination,
									});
									directory.updateThread(chat.id, { channel: saved.channel });
									inbox.moveEvents(chat.id, saved.channel);
								}}
								archive={async (archived) => {
									const saved = await server.call("archive_thread", {
										id: chat.id,
										archived,
									});
									directory.updateThread(chat.id, {
										archived: saved.archived ? 1 : 0,
									});
								}}
								archived={thread.archived}
								archiveReason={reason}
								markRead={markRead}
								firstUnread={firstUnread}
								findingUnread={history.loading}
								setControlsOpen={setControls}
								rename={async (title) => {
									const saved = await server.call("rename_thread", {
										id: chat.id,
										title,
									});
									directory.updateThread(chat.id, { title: saved.title });
								}}
								report={report}
							/>
							<Button
								type="button"
								variant="ghost"
								className="ma-members"
								onClick={() => manage(true)}
							>
								{members.slice(0, 3).map((a) => (
									<AvatarMark key={a.id} agent={a} />
								))}
								{members.length > 3 && `+${members.length - 3}`}{" "}
								{members.length}{" "}
								{members.length === 1 ? "participant" : "participants"}
							</Button>
						</>
					)
				)}
			</div>
			{participants && !chat.dm && (
				<Participants
					key={chat.revision}
					chat={chat}
					close={() => manage(false)}
				/>
			)}
			<div id="turns" ref={history.feed} onScroll={history.onScroll}>
				{history.more && (
					<Button
						variant="ghost"
						className="history-older"
						type="button"
						disabled={history.loading}
						onClick={() => void history.older()}
					>
						Load earlier messages
					</Button>
				)}
				{history.loaded && !history.entries.length && (
					<p className="empty">No messages yet.</p>
				)}
				{history.entries.map((entry) => (
					<Message
						key={entryKey(entry)}
						{...props}
						entry={entry}
						obscured={props.obscured || participants || controls}
					/>
				))}
				{tasks.handoffs.map((p) => (
					<HandoffCard
						key={`${p.id}:${p.revision}`}
						proposal={p}
						reload={tasks.reload}
					/>
				))}
			</div>
			<WorkBar {...tasks} entries={history.entries} />
			{reason ? (
				<p className="archive-notice">{reason}</p>
			) : members.some(available) ? (
				<AgentComposer
					chat={chat}
					sent={() => {
						history.sent();
						tasks.reload();
					}}
				/>
			) : (
				<div className="archive-notice ma-row">
					{dm?.status === "deleted"
						? "Deleted agent · This direct message is read-only."
						: "Read-only · No available participants."}
					{!chat.dm && (
						<Button type="button" onClick={() => manage(true)}>
							Add participants
						</Button>
					)}
				</div>
			)}
		</section>
	);
}
