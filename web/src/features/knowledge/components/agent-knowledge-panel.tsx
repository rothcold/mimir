import { useCallback, useEffect, useState } from "react";
import { Button } from "../../../components/ui/button.tsx";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type {
	KnowledgeAgent,
	KnowledgeKeyState,
} from "../../../lib/workspace/knowledge.ts";
import { failure } from "../../../utils/report.ts";
import { formatTime } from "../model/libraries.ts";
import { StateBadge } from "./knowledge-pane.tsx";

const keyStates: Record<
	KnowledgeKeyState,
	{
		label: string;
		tone: "neutral" | "success" | "warning" | "danger";
		text: string;
	}
> = {
	none: {
		label: "Not requested",
		tone: "neutral",
		text: "The agent has not been asked for a Git key yet.",
	},
	waiting: {
		label: "Old key revoked, waiting for the Agent",
		tone: "warning",
		text: "The agent creates a new keypair when it next checks in. Until then it cannot fetch or push. Chat and the agent's knowledge queries through Mimir continue.",
	},
	registered: {
		label: "Registered",
		tone: "success",
		text: "Git access works with the same Agent library. Regenerate if the agent lost its key or you want to replace it.",
	},
	failed: {
		label: "Key registration failed",
		tone: "danger",
		text: "The new public key was not registered. The old key stays revoked and the agent has no Git access. Regenerate to send a new request.",
	},
};

/** Connect panel: the agent's knowledge access and its Git key state, for the bound agent only. */
export function AgentKnowledgePanel({
	server,
	agentName,
}: {
	server: WorkspaceClient;
	agentName: string;
}) {
	const [agent, setAgent] = useState<KnowledgeAgent>();
	const [library, setLibrary] = useState<string>();
	const [confirm, setConfirm] = useState<"regenerate" | "revoke">();
	const [error, setError] = useState("");
	const [busy, setBusy] = useState(false);
	const load = useCallback(
		async (signal?: AbortSignal) => {
			try {
				const next = await server.knowledge("knowledge_agent", {}, signal);
				setAgent(next);
				if (next.library) {
					const { libraries } = await server.knowledge(
						"knowledge_libraries",
						{},
						signal,
					);
					setLibrary(libraries.find((item) => item.id === next.library)?.name);
				}
				setError("");
			} catch (e) {
				if (!signal?.aborted) setError(failure(e));
			}
		},
		[server],
	);
	useEffect(() => {
		const request = new AbortController();
		void load(request.signal);
		return () => request.abort();
	}, [load]);
	// While the agent has not reported its new key, check again every five seconds.
	useEffect(() => {
		if (agent?.key !== "waiting" || busy) return;
		const request = new AbortController();
		const timer = setTimeout(() => {
			if (document.visibilityState === "visible") void load(request.signal);
		}, 5000);
		return () => {
			request.abort();
			clearTimeout(timer);
		};
	}, [agent, busy, load]);
	async function act(work: (generation: string) => Promise<unknown>) {
		if (!agent) return;
		setBusy(true);
		setConfirm(undefined);
		setError("");
		try {
			await work(agent.generation);
		} catch (e) {
			setError(failure(e));
		} finally {
			setBusy(false);
			await load();
		}
	}
	if (!agent)
		return error ? (
			<section className="agent-knowledge" aria-label="Agent knowledge access">
				<p className="hint">Knowledge access could not be checked: {error}</p>
			</section>
		) : null;
	const state = keyStates[agent.key];
	return (
		<section
			className="agent-knowledge"
			aria-labelledby="agent-knowledge-heading"
		>
			<h4 id="agent-knowledge-heading" className="eyebrow">
				Knowledge access
			</h4>
			<p>
				{agent.access ? (
					<>
						<StateBadge tone="success">On</StateBadge> The agent reads your
						Global library and{" "}
						{library ? <bdi>{library}</bdi> : "its Agent library"}, and proposes
						changes to Global.
					</>
				) : (
					<>
						<StateBadge tone="neutral">Off</StateBadge> The agent cannot read,
						fetch, push or propose. Chat stays connected.
					</>
				)}
			</p>
			{confirm === "revoke" ? (
				<div className="hermes-disconnect-confirm">
					<p>
						Turn off knowledge access for <bdi>{agentName}</bdi>? Its background
						tasks lose access too. Turning it on again needs your approval.
					</p>
					<div className="rename-actions">
						<Button
							variant="destructive"
							type="button"
							disabled={busy}
							onClick={() =>
								void act((generation) =>
									server.knowledge("knowledge_set_agent_access", {
										generation,
										enabled: false,
									}),
								)
							}
						>
							Turn off access
						</Button>
						<Button
							variant="ghost"
							type="button"
							onClick={() => setConfirm(undefined)}
						>
							Keep access
						</Button>
					</div>
				</div>
			) : agent.access ? (
				<Button
					variant="outline"
					type="button"
					disabled={busy}
					onClick={() => setConfirm("revoke")}
				>
					Turn off knowledge access
				</Button>
			) : (
				<Button
					variant="outline"
					type="button"
					disabled={busy}
					onClick={() =>
						void act((generation) =>
							server.knowledge("knowledge_set_agent_access", {
								generation,
								enabled: true,
							}),
						)
					}
				>
					Allow knowledge access
				</Button>
			)}
			<h4 className="eyebrow">Agent Git key</h4>
			<p>
				<StateBadge tone={state.tone}>{state.label}</StateBadge>
			</p>
			<p className="hint">
				{state.text}
				{agent.updated_at != null &&
					` Updated ${formatTime(agent.updated_at)}.`}
			</p>
			{confirm === "regenerate" ? (
				<div className="hermes-disconnect-confirm">
					<p>
						<strong>Regenerate the agent's Git keypair?</strong> Mimir revokes
						the current key now. <bdi>{agentName}</bdi> then creates a new
						keypair on its own machine and registers only the public key. Until
						it does, the agent cannot fetch or push.
					</p>
					<p>
						The Agent library, its history and the chat connection stay the
						same. You do not choose a library again.
					</p>
					<div className="rename-actions">
						<Button
							type="button"
							disabled={busy}
							onClick={() =>
								void act((generation) =>
									server.knowledge("knowledge_regenerate_agent_key", {
										generation,
									}),
								)
							}
						>
							Revoke and regenerate
						</Button>
						<Button
							variant="ghost"
							type="button"
							onClick={() => setConfirm(undefined)}
						>
							Cancel
						</Button>
					</div>
				</div>
			) : (
				(agent.key === "registered" || agent.key === "failed") && (
					<Button
						variant="outline"
						type="button"
						disabled={busy}
						onClick={() => setConfirm("regenerate")}
					>
						Regenerate keypair
					</Button>
				)
			)}
			{error && <p role="status">{error}</p>}
		</section>
	);
}
