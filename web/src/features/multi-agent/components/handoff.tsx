import { NoiseError } from "../../../lib/noise/noise-link.ts";
import { useEffect, useState, useRef } from "react";
import { Button } from "../../../components/ui/button.tsx";
import { Input } from "../../../components/ui/input.tsx";
import { Select } from "../../../components/ui/select.tsx";
import { useSubmit } from "../../../hooks/use-submit.ts";
import type {
	Handoff,
	Confirmation,
	HandoffDraft,
} from "../../../lib/workspace/multi-agent.ts";
import { failure } from "../../../utils/report.ts";
import { useAgents } from "../hooks/context.ts";
import { available } from "../model/routing.ts";
import { PickMembers } from "./identity.tsx";

const pending = new WeakMap<object, Map<string, Confirmation>>();
export function HandoffCard({
	proposal: p,
	reload,
}: {
	proposal: Handoff;
	reload: () => void;
}) {
	const { directory, agents, server, drafts, refresh, report } = useAgents();
	const { busy, submit } = useSubmit(report);
	const root = useRef<HTMLDivElement>(null);
	const [recover, setRecover] = useState(() => pending.get(drafts)?.get(p.id));
	const initial = recover?.draft ?? p;
	const [title, setTitle] = useState(initial.title);
	const [summary, setSummary] = useState(initial.summary);
	const [category, select] = useState(
		initial.category?.kind === "existing" ? initial.category.id : "",
	);
	const [name, rename] = useState(
		initial.category?.kind === "new" ? initial.category.name : "",
	);
	const [creating, create] = useState(initial.category?.kind === "new");
	const [members, change] = useState([
		...new Set([p.agent, ...initial.members]),
	]);
	const [editing, setEditing] = useState(false);
	const options = directory.channels
		.filter((c) => !c.archived)
		.map((c) => ({ value: c.id, label: c.name }));
	const locked = busy || !!recover || !server.authorized;
	const selectedCategory = options.some((c) => c.value === category);
	const tooLong =
		[...title.trim()].length > 80 ||
		[...summary.trim()].length > 8000 ||
		(creating && [...name.trim()].length > 80);
	const valid =
		!tooLong &&
		title.trim() &&
		summary.trim() &&
		members.length > 1 &&
		members.length <= 16 &&
		members.includes(p.agent) &&
		members.every((id) => agents.some((a) => a.id === id && available(a))) &&
		(creating ? name.trim() : selectedCategory);
	const source = agents.find((a) => a.id === p.agent)?.display_name;
	const [error, setError] = useState("");
	const started = useRef(false);
	useEffect(() => {
		const leave = () => pending.get(drafts)?.delete(p.id);
		window.addEventListener("hashchange", leave);
		return () => window.removeEventListener("hashchange", leave);
	}, [drafts, p.id]);
	// A receipt can be lost while the device reconnects. Query with the exact submitted draft, never confirm again.
	useEffect(() => {
		if (!server.authorized || !recover || started.current) return;
		const controller = new AbortController();
		const { signal } = controller;
		async function verify(input: Confirmation) {
			try {
				const { proposal } = await server.multi(
					{ op: "handoff_status", ...input },
					signal,
				);
				if (signal.aborted || pending.get(drafts)?.get(p.id) !== input) return;
				if (
					proposal.state === "created" &&
					proposal.created_chat &&
					root.current?.isConnected &&
					location.hash === `#${p.dm}`
				) {
					directory.refreshDirectory();
					location.hash = proposal.created_chat;
				} else setError("Creation was not confirmed. Review this proposal.");
			} catch (e) {
				if (!signal.aborted && !server.signal.aborted)
					setError(`Could not verify this confirmation. ${failure(e)}`);
			} finally {
				if (!signal.aborted && !server.signal.aborted) {
					pending.get(drafts)?.delete(p.id);
					setRecover(undefined);
				}
			}
		}
		void verify(recover);
		return () => controller.abort();
	}, [server, recover, drafts, p.dm, p.id, directory.refreshDirectory]);
	async function confirm() {
		if (
			!valid ||
			locked ||
			started.current ||
			p.expires_at * 1000 <= Date.now()
		)
			return;
		const draft: HandoffDraft = {
			title: title.trim(),
			summary: summary.trim(),
			members,
			category: creating
				? { kind: "new", name: name.trim() }
				: { kind: "existing", id: category },
		};
		const input = { id: p.id, revision: p.revision, draft };
		started.current = true;
		let map = pending.get(drafts);
		if (!map) {
			map = new Map();
			pending.set(drafts, map);
		}
		map.set(p.id, input);
		try {
			const { proposal } = await server.multi({
				op: "confirm_handoff",
				...input,
			});
			if (proposal.state !== "created" || !proposal.created_chat)
				throw new Error("Thread creation was not confirmed.");
			const active = map.get(p.id) === input;
			if (active) map.delete(p.id);
			refresh();
			reload();
			if (active && root.current?.isConnected && location.hash === `#${p.dm}`)
				location.hash = proposal.created_chat;
		} catch (e) {
			started.current = false;
			if (map.get(p.id) !== input) return;
			if (
				(server.signal.aborted ||
					(e instanceof NoiseError && e.code === "storage")) &&
				location.hash === `#${p.dm}`
			)
				setRecover(input);
			else map.delete(p.id);
			throw e;
		}
	}
	if (p.state === "cancelled") return null;
	const cancel = (
		<form
			onSubmit={submit(async () => {
				await server.multi({
					op: "cancel_handoff",
					id: p.id,
					revision: p.revision,
				});
				reload();
			})}
		>
			<Button type="submit" variant="outline" disabled={locked}>
				Cancel
			</Button>
		</form>
	);
	return (
		<div ref={root} className="ma-card ma-stack">
			{error && <p role="alert">{error}</p>}
			{recover && <p>Checking your confirmation…</p>}
			{p.state === "created" && p.created_chat ? (
				<a href={`#${p.created_chat}`}>Thread created · {p.title}</a>
			) : p.state === "pending" ? (
				<>
					<h2>Create a thread</h2>
					{p.manual && (
						<p>
							Write your own summary. Title, category and summary are required.
						</p>
					)}
					<p>
						Only the confirmed summary is shared. Your direct messages and files
						stay private.
					</p>
					<label htmlFor={`ma-title-${p.id}`}>
						Title
						<Input
							id={`ma-title-${p.id}`}
							disabled={locked}
							value={title}
							onChange={(e) => setTitle(e.target.value)}
							required
						/>
					</label>
					<div className="ma-row">
						{creating ? (
							<label htmlFor={`ma-new-category-${p.id}`}>
								New category
								<Input
									id={`ma-new-category-${p.id}`}
									required
									disabled={locked}
									value={name}
									onChange={(e) => rename(e.target.value)}
								/>
							</label>
						) : (
							<label htmlFor={`category-${p.id}`}>
								Category
								<Select
									id={`category-${p.id}`}
									placeholder="Choose category"
									options={options}
									disabled={locked || !options.length}
									value={selectedCategory ? category : ""}
									onValueChange={select}
								/>
							</label>
						)}
						<Button
							variant="ghost"
							type="button"
							disabled={locked}
							onClick={() => create(!creating)}
						>
							{creating ? "Existing category" : "New category"}
						</Button>
					</div>
					{creating ? (
						<p>Created with this thread, not before.</p>
					) : options.length ? (
						category &&
						!selectedCategory && (
							<p>Category no longer available. Choose another category.</p>
						)
					) : (
						<p>No active categories. Choose New category to continue.</p>
					)}
					<p>
						{source} is required. First replies:{" "}
						{members
							.filter((id) => id !== p.agent)
							.map(
								(id) =>
									`@${agents.find((a) => a.id === id)?.username ?? "unavailable"}`,
							)
							.join(", ") || "Choose at least one guest"}
						.
					</p>
					<Button
						type="button"
						variant="outline"
						disabled={locked}
						onClick={() => setEditing(!editing)}
					>
						{editing ? "Done" : "Change participants"}
					</Button>
					{editing && !locked && (
						<PickMembers ids={members} required={p.agent} change={change} />
					)}
					<label>
						{p.manual ? "Your summary" : `Summary by ${source}`}
						<textarea
							rows={4}
							required
							disabled={locked}
							value={summary}
							onChange={(e) => setSummary(e.target.value)}
						/>
					</label>
					{tooLong && (
						<p role="alert">
							Use up to 80 characters for each name and 8,000 for the summary.
						</p>
					)}
					<div className="ma-row">
						{cancel}
						<form onSubmit={submit(confirm)}>
							<Button
								type="submit"
								disabled={locked || !valid || p.expires_at * 1000 <= Date.now()}
							>
								Create thread
							</Button>
						</form>
					</div>
				</>
			) : (
				<>
					<p>Thread proposal · {p.state}</p>
					{p.state === "generating" && cancel}
				</>
			)}
		</div>
	);
}
