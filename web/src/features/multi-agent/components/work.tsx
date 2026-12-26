import { useEffect, useState } from "react";
import { MessageTime } from "../../../components/message-time.tsx";
import { Button } from "../../../components/ui/button.tsx";
import { Dialog } from "../../../components/ui/dialog.tsx";
import { useSubmit } from "../../../hooks/use-submit.ts";
import {
	type Activity,
	collectPages,
	type Entry,
	type Result,
	type Work,
} from "../../../lib/workspace/multi-agent.ts";
import { failure } from "../../../utils/report.ts";
import { useAgents } from "../hooks/context.ts";
import { Identity } from "./identity.tsx";

export function ActivityLog({
	delivery,
	progress,
}: {
	delivery: string;
	progress?: string;
}) {
	const { server, report } = useAgents();
	const [open, toggle] = useState(false);
	const [steps, setSteps] = useState<Activity[]>();
	// biome-ignore lint/correctness/useExhaustiveDependencies: a new progress update invalidates the open activity list.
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
	}, [delivery, open, server, report, progress]);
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
function Source({ work: w, entries }: { work: Work; entries: Entry[] }) {
	const { server, report, conversations } = useAgents();
	const [source, setSource] = useState<string>();
	const message = entries.find(
		(e) =>
			e.round === w.round &&
			(e.origin === "owner" || e.origin === "handoff_summary"),
	)?.text;
	useEffect(() => {
		if (message !== undefined) return;
		const controller = new AbortController();
		const { signal } = controller;
		async function find() {
			let older: string | null = null;
			const seen = new Set<string>();
			do {
				const page: Result<"history"> = await server.multi(
					{ op: "history", chat: w.chat, older },
					signal,
				);
				const entry = page.items.find(
					(e) =>
						e.round === w.round &&
						(e.origin === "owner" || e.origin === "handoff_summary"),
				);
				if (entry) {
					setSource(entry.text);
					return;
				}
				older = page.older;
				if (older !== null) {
					if (seen.has(older)) break;
					seen.add(older);
				}
			} while (older !== null);
		}
		void find().catch((e) => {
			if (!signal.aborted) report(failure(e));
		});
		return () => controller.abort();
	}, [w.chat, w.round, message, server, report]);
	const text = message ?? source;
	return (
		<p>
			<a href={`#${w.chat}`}>
				{conversations.find((c) => c.id === w.chat)?.title ?? w.chat}
			</a>{" "}
			·{" "}
			{text === undefined
				? `Round ${w.round}`
				: text.slice(0, 150) || "Attachment"}
			{text && text.length > 150 ? "…" : ""}
		</p>
	);
}
function Task({
	work: w,
	entries,
	reload,
	live,
}: {
	work: Work;
	entries: Entry[];
	reload: () => void;
	live: boolean;
}) {
	const { server, report, agents } = useAgents();
	const { busy, submit } = useSubmit(report);
	const [confirm, setConfirm] = useState(false);
	const [answered, setAnswered] = useState<string>();
	const agent = agents.find((a) => a.id === w.agent);
	const queued = w.state === "queued";
	const approval = w.approval;
	const label = queued ? "Cancel delivery" : "Stop waiting";
	const state =
		w.state === "unknown"
			? "Result unknown"
			: approval
				? "Approval required"
				: queued
					? agent?.online
						? "Queued"
						: "Offline · Queued"
					: w.mode === "decide"
						? "Deciding"
						: "Working";
	const tone =
		w.state === "unknown" || approval
			? "ma-status ma-status-warning"
			: queued && !agent?.online
				? "ma-status ma-status-muted"
				: "ma-status";
	return (
		<div className="ma-task" data-delivery={w.delivery}>
			<strong className={tone}>{state}</strong> {w.progress}
			<Source work={w} entries={entries} />
			{live && w.progress && (
				<ActivityLog delivery={w.delivery} progress={w.progress} />
			)}
			{live && approval && (
				<div className="ma-stack">
					<p>{approval.text}</p>
					<div className="ma-row">
						{approval.choices.map((choice) => (
							<form
								key={choice}
								onSubmit={submit(async () => {
									setAnswered(approval.id);
									try {
										await server.multi({
											op: "decide",
											delivery: w.delivery,
											request: approval.id,
											choice,
										});
									} finally {
										reload();
									}
								})}
							>
								<Button
									type="submit"
									variant={
										choice === "deny"
											? "destructive"
											: choice === "once"
												? "default"
												: "outline"
									}
									disabled={busy || answered === approval.id}
								>
									{
										{
											once: "Allow once",
											session: "Allow for session",
											deny: "Deny",
										}[choice]
									}
								</Button>
							</form>
						))}
					</div>
				</div>
			)}
			<Button type="button" variant="outline" onClick={() => setConfirm(true)}>
				{label}
			</Button>
			<Dialog
				open={confirm}
				onOpenChange={setConfirm}
				className="ma-dialog"
				aria-label={label}
			>
				<h2>
					{label} for @{agent?.username}?
				</h2>
				<Source work={w} entries={entries} />
				<p>
					{queued
						? "Only this unclaimed delivery will be cancelled."
						: "This releases only this delivery. It may still be running on the host. Mimir will not retry it."}
				</p>
				<form
					className="ma-row"
					onSubmit={submit(async () => {
						try {
							await server.multi({
								op: "resolve",
								delivery: w.delivery,
								generation: w.generation,
								expected: w.state,
							});
							setConfirm(false);
						} finally {
							reload();
						}
					})}
				>
					<Button
						variant="outline"
						type="button"
						onClick={() => setConfirm(false)}
					>
						Go back
					</Button>
					<Button type="submit" variant="destructive" disabled={busy}>
						{label}
					</Button>
				</form>
			</Dialog>
		</div>
	);
}
export function WorkList({
	work,
	reload,
	entries = [],
	live = false,
}: {
	work?: Work[];
	reload: () => void;
	entries?: Entry[];
	live?: boolean;
}) {
	const { agents } = useAgents();
	if (!work) return <p>Checking unfinished work…</p>;
	return (
		<div className="ma-stack">
			{!live && <strong>{work.length} unfinished tasks</strong>}
			{[...new Set(work.map((w) => w.agent))].map((id) => {
				const agent = agents.find((a) => a.id === id);
				return (
					<section key={id}>
						{agent && <Identity agent={agent} />}
						{work
							.filter((w) => w.agent === id)
							.map((w) => (
								<Task
									key={`${w.delivery}:${w.generation}:${w.state}`}
									work={w}
									reload={reload}
									entries={entries}
									live={live}
								/>
							))}
					</section>
				);
			})}
		</div>
	);
}
export function WorkBar({
	work,
	reload,
	entries,
}: {
	work?: Work[];
	reload: () => void;
	entries: Entry[];
}) {
	const [open, toggle] = useState(false);
	const { agents } = useAgents();
	if (!work?.length) return null;
	const ids = [...new Set(work.map((w) => w.agent))];
	const count = ids.length;
	const approvals = work.filter((w) => w.approval).length;
	return (
		<div className="ma-work">
			<Button
				variant="ghost"
				type="button"
				aria-expanded={open}
				onClick={() => toggle(!open)}
			>
				{ids
					.slice(0, 3)
					.map(
						(id) =>
							`@${agents.find((a) => a.id === id)?.username ?? "unknown"}`,
					)
					.join(", ")}
				{count > 3 && ` +${count - 3}`} · {work.length}{" "}
				{work.length === 1 ? "task" : "tasks"} · {approvals} pending{" "}
				{approvals === 1 ? "approval" : "approvals"} {open ? "−" : "+"}
			</Button>
			{open && <WorkList work={work} reload={reload} entries={entries} live />}
		</div>
	);
}
