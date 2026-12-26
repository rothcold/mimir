import { useState } from "react";
import { Button } from "../../../components/ui/button.tsx";
import { Dialog } from "../../../components/ui/dialog.tsx";
import { Input } from "../../../components/ui/input.tsx";
import { Select } from "../../../components/ui/select.tsx";
import { useSubmit } from "../../../hooks/use-submit.ts";
import type { Agent, Lifecycle } from "../../../lib/workspace/multi-agent.ts";
import { knowledgeHash } from "../../knowledge/index.ts";
import { useAgents } from "../hooks/context.ts";
import { useWork } from "../hooks/use-work.ts";
import { available, matches } from "../model/routing.ts";
import { Identity } from "./identity.tsx";
import { Pairing } from "./pairing.tsx";
import { WorkList } from "./work.tsx";

const actions = {
	archive: "Archive",
	restore: "Restore",
	delete: "Delete permanently",
	disconnect: "Disconnect",
	revoke: "Emergency revoke",
};
const consequences = {
	archive:
		"Hide this agent from everyday lists and stop new work. Threads, direct messages and history stay available. You can restore this agent.",
	restore:
		"Return this agent to your directory. Missed messages will not be replayed.",
	delete:
		"This cannot be undone. The agent will leave every thread. Its direct messages become read-only. History and attribution stay. If selected as default, the default will be cleared.",
	disconnect:
		"Disconnect this backend. The agent, direct messages, participants and history stay. Reconnect later with a new code.",
	revoke:
		"Immediately revoke connection credentials, pending connections and approvals. This does not stop host processes, release unfinished tasks or retry work. You must resolve any remaining tasks yourself.",
};
function Manage({
	agent: a,
	action,
	close,
}: {
	agent: Agent;
	action: Lifecycle;
	close: () => void;
}) {
	const { server, report, refresh } = useAgents();
	const { busy, submit } = useSubmit(report);
	const gate = action !== "revoke" && action !== "restore";
	const { work, reload } = useWork(null, gate ? a.id : null);
	return (
		<Dialog
			className="ma-dialog"
			open
			onOpenChange={(open) => {
				if (!open) close();
			}}
			aria-label={actions[action]}
		>
			<h2>
				{actions[action]} @{a.username}?
			</h2>
			<p>{consequences[action]}</p>
			{server.supportsKnowledge && (
				<p>
					{action === "delete"
						? "Your library remains under your control, unbound."
						: "Your library is retained."}
				</p>
			)}
			{gate && (
				<>
					<h3>All threads and direct messages</h3>
					<WorkList work={work} reload={reload} />
				</>
			)}
			<form
				className="ma-row"
				onSubmit={submit(async () => {
					try {
						await server.multi({
							op: "manage",
							agent: a.id,
							revision: a.revision,
							generation: a.generation,
							action,
						});
						close();
						if (action === "delete" && location.hash === `#agents/${a.id}`)
							location.hash = "agents";
					} finally {
						refresh();
						reload();
					}
				})}
			>
				<Button type="button" variant="outline" onClick={close}>
					Cancel
				</Button>
				<Button
					type="submit"
					variant={action === "restore" ? "default" : "destructive"}
					disabled={busy || (gate && work?.length !== 0)}
				>
					{actions[action]}
				</Button>
			</form>
		</Dialog>
	);
}
function EditAgent({ agent: a, close }: { agent: Agent; close: () => void }) {
	const { server, report, refresh } = useAgents();
	const { busy, submit } = useSubmit(report);
	const [name, rename] = useState(a.display_name);
	const [username, setUsername] = useState(a.username);
	const [about, setAbout] = useState(a.about);
	const [adopt, setAdopt] = useState(false);
	const [avatar, setAvatar] = useState(a.avatar);
	const [file, setFile] = useState<File>();
	async function save() {
		const image = file ? (await server.upload(file, "avatar")).id : avatar;
		await server.multi({
			op: "edit",
			agent: a.id,
			revision: a.revision,
			profile: {
				display_name: name.trim(),
				username: username.trim(),
				avatar: image,
				about,
			},
			suggestion: adopt && a.suggestion ? a.suggestion.id : null,
		});
		refresh();
		close();
	}
	return (
		<Dialog
			open
			className="ma-dialog"
			onOpenChange={(open) => {
				if (!open) close();
			}}
			aria-label="Edit agent"
		>
			<h2>Edit profile</h2>
			<label htmlFor="ma-agents-name">
				Display name
				<Input
					id="ma-agents-name"
					value={name}
					onChange={(e) => rename(e.target.value)}
				/>
			</label>
			<label htmlFor="ma-agents-username">
				Username
				<Input
					id="ma-agents-username"
					autoCapitalize="none"
					value={username}
					onChange={(e) => setUsername(e.target.value)}
				/>
			</label>
			<label htmlFor="ma-agents-avatar">
				Avatar
				<Input
					id="ma-agents-avatar"
					type="file"
					accept="image/png,image/jpeg,image/webp"
					onChange={(e) => setFile(e.target.files?.[0])}
				/>
			</label>
			{avatar && (
				<Button variant="outline" type="button" onClick={() => setAvatar(null)}>
					Remove avatar
				</Button>
			)}
			<label>
				Bio
				<textarea
					value={about}
					rows={4}
					onChange={(e) => {
						setAbout(e.target.value);
						setAdopt(false);
					}}
				/>
			</label>
			{a.suggestion && (
				<div className="ma-card ma-stack">
					<p>Current · {a.about}</p>
					<p>
						Suggested by {a.display_name} · {a.suggestion.about}
					</p>
					<p>Your bio stays until you save.</p>
					<div className="ma-row">
						<form
							onSubmit={submit(async () => {
								if (!a.suggestion) return;
								await server.multi({
									op: "dismiss_bio",
									agent: a.id,
									revision: a.revision,
									suggestion: a.suggestion.id,
								});
								refresh();
								close();
							})}
						>
							<Button type="submit" variant="outline" disabled={busy}>
								Keep mine
							</Button>
						</form>
						<Button
							type="button"
							variant="secondary"
							onClick={() => {
								setAbout(a.suggestion?.about ?? "");
								setAdopt(true);
							}}
						>
							Use suggestion
						</Button>
					</div>
				</div>
			)}
			<form className="ma-row" onSubmit={submit(save)}>
				<Button type="button" variant="ghost" onClick={close}>
					Cancel
				</Button>
				<Button
					type="submit"
					disabled={busy || !name.trim() || !username.trim()}
				>
					Save profile
				</Button>
			</form>
		</Dialog>
	);
}
function LibraryAccess({ agent }: { agent: Agent }) {
	const { server, report, refresh } = useAgents();
	const { busy, submit } = useSubmit(report);
	const [rotate, confirm] = useState(false);
	const [requested, setRequested] = useState(false);
	if (
		!agent.features.includes("knowledge") ||
		typeof agent.knowledge_access !== "boolean"
	)
		return <p>This backend has no knowledge access.</p>;
	return (
		<>
			<p>
				{agent.knowledge_access
					? "This agent can use its library, read Global and propose changes to Global."
					: "Grant access to this library and let the agent read Global and propose changes."}
			</p>
			<div className="ma-row">
				<form
					onSubmit={submit(async () => {
						await server.multi({
							op: "knowledge_access",
							agent: agent.id,
							generation: agent.generation,
							enabled: !agent.knowledge_access,
						});
						refresh();
					})}
				>
					<Button type="submit" variant="outline" disabled={busy}>
						{agent.knowledge_access
							? "Revoke knowledge access"
							: "Allow knowledge access"}
					</Button>
				</form>
				{agent.knowledge_access && (
					<Button
						type="button"
						variant="outline"
						disabled={busy}
						onClick={() => confirm(true)}
					>
						Regenerate keypair
					</Button>
				)}
			</div>
			{requested && <p role="status">New Git key requested.</p>}
			<Dialog
				open={rotate}
				onOpenChange={confirm}
				aria-label="Regenerate keypair"
				className="ma-dialog"
			>
				<h2>Regenerate the Git keypair for @{agent.username}?</h2>
				<p>
					The current key stops working immediately. This agent cannot fetch or
					push until its host registers a new key. Other agents keep their keys.
				</p>
				<form
					className="ma-row"
					onSubmit={submit(async () => {
						setRequested(false);
						await server.knowledge("knowledge_regenerate_agent_key", {
							generation: agent.generation,
						});
						setRequested(true);
						confirm(false);
					})}
				>
					<Button
						type="button"
						variant="outline"
						onClick={() => confirm(false)}
					>
						Cancel
					</Button>
					<Button type="submit" variant="destructive" disabled={busy}>
						Revoke and regenerate
					</Button>
				</form>
			</Dialog>
		</>
	);
}
function AgentDetail({ agent: a }: { agent: Agent }) {
	const { server, report, conversations, refresh } = useAgents();
	const { busy, submit } = useSubmit(report);
	const [modal, show] = useState<{
		agent: Agent;
		action: Lifecycle | "edit" | "pair";
	}>();
	const [bio, setBio] = useState("");
	const active = a.status === "active";
	const threads = conversations.filter(
		(c) => !c.dm && c.members.includes(a.id),
	);
	const dm = conversations.find((c) => c.dm === a.id);
	const choices: Lifecycle[] = [active ? "archive" : "restore"];
	if (a.backend) choices.push("disconnect", "revoke");
	choices.push("delete");
	const open = (action: Lifecycle | "edit" | "pair") =>
		show({ agent: a, action });
	const close = () => show(undefined);
	async function message(form: HTMLFormElement) {
		const { chat } = await server.multi({ op: "dm", agent: a.id });
		refresh();
		if (form.isConnected) location.hash = chat;
	}
	return (
		<div className="ma-stack">
			<div className="ma-row">
				<Identity agent={a} />
				<form onSubmit={submit(message)}>
					<Button type="submit" disabled={busy || (!active && !dm)}>
						Message
					</Button>
				</form>
				<Button type="button" variant="outline" onClick={() => open("edit")}>
					Edit
				</Button>
			</div>
			<section className="ma-card ma-stack">
				<h2>About · {a.manual ? "Edited by you" : "Agent bio"}</h2>
				<p>{a.about || "No bio yet."}</p>
				{a.suggestion && (
					<Button type="button" variant="outline" onClick={() => open("edit")}>
						Review suggested bio
					</Button>
				)}
				{a.features.includes("bio") && (
					<>
						<p>
							Refreshes every 7 days.{" "}
							{a.manual ? "You decide whether to use each suggestion." : ""}
						</p>
						<form
							onSubmit={submit(async () => {
								await server.multi({
									op: "refresh_bio",
									agent: a.id,
									revision: a.revision,
								});
								setBio("Refresh requested. Your existing bio stays available.");
								refresh();
							})}
						>
							<Button
								type="submit"
								variant="outline"
								disabled={busy || !active}
							>
								Refresh bio
							</Button>
						</form>
						{bio && <p role="status">{bio}</p>}
					</>
				)}
			</section>
			<section className="ma-card ma-stack">
				<h2>Connection</h2>
				<p>{a.host ?? "No host connected"}</p>
				<h3>Capabilities</h3>
				<p>{a.features.join(" · ") || "No capabilities reported."}</p>
				{active && (
					<Button type="button" variant="outline" onClick={() => open("pair")}>
						{a.backend ? "Change backend" : "Connect backend"}
					</Button>
				)}
			</section>
			{server.supportsKnowledge && a.library && (
				<section className="ma-card ma-stack">
					<h2>Agent library</h2>
					<a href={`#${knowledgeHash({ name: "browse", library: a.library })}`}>
						Open library
					</a>
					<LibraryAccess
						key={`${a.generation}:${a.knowledge_access}`}
						agent={a}
					/>
				</section>
			)}
			<section className="ma-card ma-stack">
				<h2>Threads</h2>
				{!threads.length && <p>No threads yet.</p>}
				{threads.map((c) => (
					<a key={c.id} href={`#${c.id}`}>
						{c.title}
						{c.archived && " · Archived"}
					</a>
				))}
			</section>
			<section className="ma-card ma-stack">
				<h2>Manage agent</h2>
				<p>Archive an agent you may want to use again.</p>
				<div className="ma-row">
					{choices.map((action) => (
						<Button
							key={action}
							type="button"
							variant={
								action === "delete" || action === "revoke"
									? "destructive"
									: "outline"
							}
							onClick={() => open(action)}
						>
							{actions[action]}
						</Button>
					))}
				</div>
			</section>
			{modal &&
				(modal.action === "edit" ? (
					<EditAgent agent={modal.agent} close={close} />
				) : modal.action === "pair" ? (
					<Pairing target={modal.agent} close={close} />
				) : (
					<Manage agent={modal.agent} action={modal.action} close={close} />
				))}
		</div>
	);
}
export function Agents({ id }: { id?: string }) {
	const { agents } = useAgents();
	const [query, search] = useState("");
	const [archived, toggle] = useState(false);
	const [pair, show] = useState(false);
	const agent = agents.find((a) => a.id === id && a.status !== "deleted");
	const filtered = agents.filter(
		(a) => a.status === (archived ? "archived" : "active") && matches(a, query),
	);
	return (
		<section className="pane ma-directory">
			<div className="pane-head">
				<p className="eyebrow">Workspace / Agents</p>
				<h1>{agent?.display_name ?? "Agents"}</h1>
				{id ? (
					<a href="#agents">All agents</a>
				) : (
					<Button type="button" onClick={() => show(true)}>
						Add agent
					</Button>
				)}
			</div>
			<div className="pane-scroll">
				{id ? (
					agent ? (
						<AgentDetail agent={agent} />
					) : (
						<p>Agent unavailable.</p>
					)
				) : (
					<div className="ma-stack">
						<div className="ma-row">
							<Input
								type="search"
								placeholder="Search agents"
								aria-label="Search agents"
								value={query}
								onChange={(e) => search(e.target.value)}
							/>
							<Button
								type="button"
								variant="outline"
								onClick={() => toggle(!archived)}
							>
								{archived ? "Active agents" : "Archived agents"}
							</Button>
						</div>
						<p className="ma-row eyebrow">
							<span>
								{archived ? "Archived agents" : "Workspace members"} /{" "}
								{filtered.length}
							</span>
							{!archived && (
								<span>{filtered.filter((a) => a.online).length} online</span>
							)}
						</p>
						{!filtered.length && (
							<p>No {archived ? "archived " : ""}agents found.</p>
						)}
						{filtered.map((a) => (
							<a
								className="ma-card ma-agent"
								key={a.id}
								href={`#agents/${a.id}`}
							>
								<Identity agent={a} />
								<span>{a.about || "No bio yet."}</span>
								<small>{a.host ?? "No host"}</small>
							</a>
						))}
					</div>
				)}
			</div>
			{pair && <Pairing close={() => show(false)} />}
		</section>
	);
}
export function DefaultAgent() {
	const { roster, agents, server, report, refresh } = useAgents();
	const { busy, submit } = useSubmit(report);
	const [choice, choose] = useState<{ value: string; revision: string }>();
	if (!roster) return null;
	const options = agents
		.filter(available)
		.map((a) => ({ value: a.id, label: `${a.display_name} @${a.username}` }));
	return (
		<form
			className="ma-stack"
			onSubmit={submit(async () => {
				if (!choice) return;
				await server.multi({
					op: "default_agent",
					agent: choice.value === "none" ? null : choice.value,
					revision: choice.revision,
				});
				choose(undefined);
				refresh();
			})}
		>
			<label htmlFor="ma-default">Default agent</label>
			<Select
				id="ma-default"
				value={choice?.value ?? roster.default_agent ?? "none"}
				options={[{ value: "none", label: "No default" }, ...options]}
				onValueChange={(value) => choose({ value, revision: roster.revision })}
			/>
			<p>Preselects a participant for new threads only.</p>
			{choice && choice.revision !== roster.revision && (
				<p role="alert">The default changed. Review your selection.</p>
			)}
			<Button
				type="submit"
				disabled={busy || !choice || choice.revision !== roster.revision}
			>
				Save default
			</Button>
		</form>
	);
}
