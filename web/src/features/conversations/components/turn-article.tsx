import { Badge } from "../../../components/ui/badge.tsx";
import { Button } from "../../../components/ui/button.tsx";
import {
	Collapsible,
	CollapsibleContent,
	CollapsibleTrigger,
} from "../../../components/ui/collapsible.tsx";
import { useState, useRef } from "react";
import { Markdown } from "../../../components/markdown.tsx";
import { MessageTime } from "../../../components/message-time.tsx";
import { useSubmit } from "../../../hooks/use-submit.ts";
import type { Choice } from "../../../lib/workspace/approval.ts";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type {
	Chat,
	InboxEvent,
	Profile,
	Turn,
	TurnUpdate,
} from "../../../lib/workspace/models.ts";
import type { Report } from "../../../utils/report.ts";
import type { BrowserAlerts } from "../../inbox/index.ts";
import { SentAttachments } from "../../media/index.ts";
import { fallbackName, IdentityAvatar } from "../../profile/index.ts";
import type { WindowTurn } from "../hooks/use-history-window.ts";
import { ReplyBody } from "./reply-body.tsx";

const statuses = {
	queued: "Queued. Waiting to send to Hermes.",
	accepted: "Accepted by Hermes. No reply recorded yet.",
	reserved: "Saved locally. Admission not confirmed.",
	unknown: "Outcome unknown. Later messages in this thread will wait.",
	released: "Stopped waiting. The outcome of this turn is still unknown.",
	answered: "",
};
function Recovery({
	next,
	confirm,
	report,
}: {
	next?: string;
	confirm: () => Promise<void>;
	report: Report;
}) {
	const [open, setOpen] = useState(false);
	const trigger = useRef<HTMLButtonElement>(null);
	const preview = Array.from(next ?? "");
	const suffix = preview.length > 80 ? "…" : "";
	const { busy, submit } = useSubmit(report);
	return (
		<Collapsible className="recovery" open={open} onOpenChange={setOpen}>
			<CollapsibleTrigger ref={trigger} render={<Button variant="ghost" />}>
				Stop waiting and continue in this thread
			</CollapsibleTrigger>
			<CollapsibleContent>
				<form method="post" onSubmit={submit(confirm)}>
					<p>
						This stops waiting for this reply. It does not cancel or retry the
						old task, or approve any command.
					</p>
					{next ? (
						<p>
							When Hermes is available, queued messages will continue in order.
							Next:{" "}
							<q>
								{preview.slice(0, 80).join("")}
								{suffix}
							</q>
						</p>
					) : (
						<p>No messages are queued. You can send your next message here.</p>
					)}
					<div className="rename-actions">
						<Button type="submit" disabled={busy}>
							Confirm and continue
						</Button>
						<Button
							variant="ghost"
							type="button"
							disabled={busy}
							onClick={() => {
								setOpen(false);
								trigger.current?.focus();
							}}
						>
							Cancel
						</Button>
					</div>
				</form>
			</CollapsibleContent>
		</Collapsible>
	);
}
function ActivityList({
	updates,
	agentName,
	agentAvatar,
	mediaClient,
	decide,
}: {
	updates: TurnUpdate[];
	agentName: string;
	agentAvatar?: string | null;
	mediaClient: WorkspaceClient;
	decide?: (id: string, choice: Choice) => void;
}) {
	return (
		<div className="activity-list">
			{updates.map((u) => {
				if (u.kind === "progress" || u.choices?.length)
					return (
						<div key={u.id}>
							<MessageTime seconds={u.recorded_at} />
							<pre
								className={
									u.choices?.length
										? "progress-log approval-prompt"
										: "progress-log"
								}
							>
								{u.text}
							</pre>
							{decide && u.choices && (
								<div className="approval-actions">
									{u.choices.map((c) => (
										<Button
											variant={
												c === "deny"
													? "destructive"
													: c === "once"
														? "default"
														: "outline"
											}
											type="button"
											key={c}
											onClick={() => decide(u.id, c)}
										>
											{
												{
													deny: "Deny",
													session: "Approve for session",
													once: "Approve once",
												}[c]
											}
										</Button>
									))}
								</div>
							)}
						</div>
					);
				return (
					<div key={u.id} className="interim-note">
						<p className="interim-label">
							<IdentityAvatar
								identity="agent"
								id={agentAvatar}
								base={mediaClient}
							/>
							<span>{agentName} · update</span>
							<MessageTime seconds={u.recorded_at} />
						</p>
						<Markdown text={u.text} />
					</div>
				);
			})}
		</div>
	);
}
export type TurnActions = {
	decide: (id: string, choice: Choice) => Promise<void>;
	stopWaiting: (id: string) => Promise<void>;
};

function PendingTurn({
	turn,
	stopWaiting,
	report,
	next,
	verified,
}: Pick<TurnActions, "stopWaiting"> & {
	turn: WindowTurn;
	verified: boolean;
	report: Report;
	next?: string;
}) {
	let status = statuses[turn.state];
	if (turn.state === "accepted" && turn.updates.length > 0)
		status = "Accepted by Hermes. Working…";
	if (turn.receipt === false) status = "Saved. Checking current status…";
	return (
		<>
			<p className="status-line" data-state={turn.state}>
				<small className="turn-status">{status}</small>
			</p>
			{turn.state === "unknown" && verified && (
				<Recovery
					next={next}
					report={report}
					confirm={() => stopWaiting(turn.id)}
				/>
			)}
		</>
	);
}

function TurnActivity({
	turn,
	profile,
	mediaClient,
	decide,
	browse,
}: {
	turn: Turn;
	profile: Profile | undefined;
	mediaClient: WorkspaceClient;
	decide: TurnActions["decide"];
	browse?: { open: boolean; toggle: () => void };
}) {
	if (!turn.updates.length && !browse) return null;
	const agentName = profile?.agent.name || fallbackName.agent;
	const activity = (
		<ActivityList
			updates={turn.updates}
			agentName={agentName}
			agentAvatar={profile?.agent.avatar}
			mediaClient={mediaClient}
			decide={turn.answer === null ? decide : undefined}
		/>
	);
	if (browse)
		return (
			<div className="activity-details">
				<Button
					variant="ghost"
					type="button"
					aria-expanded={browse.open}
					onClick={browse.toggle}
				>
					Activity
				</Button>
				{browse.open &&
					(turn.updates.length ? (
						activity
					) : (
						<p className="hint">Checking turn activity…</p>
					))}
			</div>
		);
	if (turn.answer === null) return activity;
	const label = turn.updates.length === 1 ? "update" : "updates";
	return (
		<Collapsible className="activity-details">
			<CollapsibleTrigger render={<Button variant="ghost" />}>
				Activity ({turn.updates.length} {label})
			</CollapsibleTrigger>
			<CollapsibleContent>{activity}</CollapsibleContent>
		</Collapsible>
	);
}

function OwnerTurn({
	turn,
	sequence,
	profile,
	mediaClient,
	report,
}: {
	turn: Turn;
	sequence?: string;
	profile?: Profile;
	mediaClient: WorkspaceClient;
	report: Report;
}) {
	if (!turn.text && !turn.attachments?.length) return null;
	return (
		<div className="user-turn">
			<IdentityAvatar
				identity="owner"
				id={profile?.owner.avatar}
				base={mediaClient}
			/>
			<p className="speaker">
				<span className="speaker-name">
					{profile?.owner.name || fallbackName.owner}
				</span>
				<span className="turn-index">
					Message{sequence && ` / ${sequence}`}
				</span>
				<MessageTime seconds={turn.sent_at} />
			</p>
			{turn.text && <p className="message">{turn.text}</p>}
			{turn.attachments && (
				<SentAttachments
					items={turn.attachments}
					base={mediaClient}
					report={report}
				/>
			)}
		</div>
	);
}

export type TurnArticleContext = {
	chat: Chat;
	profile: Profile | undefined;
	mediaClient: WorkspaceClient;
	events: InboxEvent[];
	unreadAtOpen?: ReadonlySet<string>;
	alerts: BrowserAlerts;
	obscured: boolean;
	onRead: (id: string, chat: string) => Promise<boolean>;
	report: Report;
};

export function TurnArticle({
	turn,
	sequence,
	workspace,
	actions,
	next,
	verified,
	browse,
}: {
	turn: WindowTurn;
	sequence?: string;
	workspace: TurnArticleContext;
	actions: TurnActions;
	next?: string;
	verified: boolean;
	browse?: { open: boolean; toggle: () => void };
}) {
	const {
		chat,
		profile,
		mediaClient,
		events,
		alerts,
		obscured,
		onRead,
		report,
	} = workspace;
	const answered = turn.answer !== null;
	const delivered = answered && !turn.text && !turn.attachments?.length;
	const marked = answered && workspace.unreadAtOpen?.has(turn.id);
	return (
		<article className="turn" data-turn={turn.id}>
			<OwnerTurn
				turn={turn}
				sequence={sequence}
				profile={profile}
				mediaClient={mediaClient}
				report={report}
			/>
			<div
				className="assistant-turn"
				data-unread={marked || undefined}
				tabIndex={marked ? -1 : undefined}
			>
				<IdentityAvatar
					identity="agent"
					id={profile?.agent.avatar}
					base={mediaClient}
				/>
				<p className="speaker">
					<span className="speaker-name">
						{profile?.agent.name || fallbackName.agent}
					</span>
					<span className="turn-index">
						{delivered ? "Delivery" : "Reply"}
						{sequence && ` / ${sequence}`}
					</span>
					{marked && <Badge className="turn-index reply-unread">Unread</Badge>}
					{answered && <MessageTime seconds={turn.answered_at} />}
					{answered && turn.state === "released" && (
						<Badge className="push-tag">
							Late reply after you stopped waiting
						</Badge>
					)}
					{delivered && <Badge className="push-tag">Delivered</Badge>}
				</p>
				<TurnActivity
					turn={turn}
					profile={profile}
					mediaClient={mediaClient}
					decide={actions.decide}
					browse={browse}
				/>
				{turn.answer === null ? (
					<PendingTurn
						turn={turn}
						stopWaiting={actions.stopWaiting}
						report={report}
						next={next}
						verified={verified}
					/>
				) : (
					<ReplyBody
						text={turn.answer}
						id={turn.id}
						chat={chat.id}
						read={
							!workspace.unreadAtOpen ||
							!events.some((event) => event.request === turn.id && event.unread)
						}
						alert={alerts.fresh.current.has(turn.id)}
						obscured={obscured}
						onRead={onRead}
						notify={alerts.notify}
					/>
				)}
			</div>
		</article>
	);
}
