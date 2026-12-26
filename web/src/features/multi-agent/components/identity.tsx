import { useState } from "react";
import { Input } from "../../../components/ui/input.tsx";
import { Button } from "../../../components/ui/button.tsx";
import {
	Avatar,
	AvatarImage,
	AvatarFallback,
} from "../../../components/ui/avatar.tsx";
import {
	backendNames,
	type Agent,
} from "../../../lib/workspace/multi-agent.ts";
import { useMedia } from "../../media/index.ts";
import { useAgents } from "../hooks/context.ts";
import { orderedAgents, matches, directMessages } from "../model/routing.ts";
export function AvatarMark({ agent }: { agent: Agent }) {
	const { mediaClient } = useAgents();
	const src = useMedia(mediaClient, agent.avatar, "image");
	return (
		<Avatar aria-hidden="true" className="avatar ma-avatar">
			{src && <AvatarImage src={src} alt="" />}
			<AvatarFallback>
				{agent.display_name.trim().slice(0, 1).toUpperCase()}
			</AvatarFallback>
		</Avatar>
	);
}
export function status(a: Agent) {
	if (a.status === "deleted") return "Deleted agent";
	if (a.status === "archived") return "Archived";
	return a.backend ? (a.online ? "Online" : "Offline") : "Not connected";
}
export function Identity({ agent: a }: { agent: Agent }) {
	const dotClass =
		a.status === "deleted"
			? "ma-dot ma-dot-deleted"
			: a.status === "active" && a.backend && a.online
				? "ma-dot ma-dot-online"
				: "ma-dot";
	return (
		<span className="ma-identity">
			<AvatarMark agent={a} />
			<span>
				<strong>{a.display_name}</strong> @{a.username}
				<small className="ma-meta">
					{a.backend && <span>{backendNames[a.backend]}</span>}
					<span className="ma-presence">
						<span aria-hidden="true" className={dotClass} />
						{status(a)}
					</span>
					{a.backend && !a.features.includes("decide") && (
						<span className="ma-pill">Mention only</span>
					)}
				</small>
			</span>
		</span>
	);
}
export function PickMembers({
	ids,
	change,
	required,
}: {
	ids: string[];
	change: (ids: string[]) => void;
	required?: string;
}) {
	const { agents } = useAgents();
	const [q, search] = useState("");
	const selectable = orderedAgents(agents, ids);
	return (
		<div className="ma-stack">
			<Input
				type="search"
				aria-label="Find an agent"
				placeholder="Name or username"
				value={q}
				onChange={(e) => search(e.target.value)}
			/>
			<div className="ma-list">
				{ids
					.filter((id) => !selectable.some((a) => a.id === id))
					.map((id) => (
						<Button
							key={id}
							type="button"
							variant="outline"
							disabled={id === required}
							onClick={() => change(ids.filter((key) => key !== id))}
						>
							@{agents.find((a) => a.id === id)?.username ?? "unknown"} ·
							Unavailable {id === required ? "(required)" : "· Remove"}
						</Button>
					))}
				{selectable
					.filter((a) => matches(a, q))
					.map((a) => {
						const picked = ids.includes(a.id);
						return (
							<Button
								type="button"
								variant="ghost"
								key={a.id}
								aria-pressed={picked}
								disabled={a.id === required || (!picked && ids.length >= 16)}
								onClick={() =>
									change(
										picked ? ids.filter((id) => id !== a.id) : [...ids, a.id],
									)
								}
							>
								<Identity agent={a} />
								{a.id === required ? "Required" : picked ? "Selected" : "Add"}
							</Button>
						);
					})}
			</div>
		</div>
	);
}
export function DirectMessages({
	selected,
	unread,
	close,
}: {
	selected: string;
	unread: Map<string, number>;
	close: () => void;
}) {
	const { agents, conversations } = useAgents();
	const [open, toggle] = useState(true);
	return (
		<nav aria-label="Direct messages" className="ma-dms">
			<Button
				type="button"
				variant="ghost"
				aria-expanded={open}
				onClick={() => toggle(!open)}
			>
				{open ? "−" : "+"} Direct messages
			</Button>
			{open && (
				<ul className="thread-links">
					{directMessages(conversations).map((c) => {
						const agent = agents.find((a) => a.id === c.dm);
						return (
							<li key={c.id}>
								<a
									href={`#${c.id}`}
									aria-current={selected === c.id ? "page" : undefined}
									onClick={close}
								>
									{agent && <AvatarMark agent={agent} />}
									<span className="thread-title">
										{agent?.display_name ?? c.title}
										{agent &&
											agents.filter(
												(a) => a.display_name === agent.display_name,
											).length > 1 &&
											` @${agent.username}`}
									</span>
									{c.pinned && <small>Pinned</small>}
									{unread.get(c.id)}
								</a>
							</li>
						);
					})}
					<li>
						{/* biome-ignore lint/a11y/useValidAnchor: workspace hash route */}
						<a href="#agents" onClick={close}>
							+ Message an agent
						</a>
					</li>
				</ul>
			)}
		</nav>
	);
}
