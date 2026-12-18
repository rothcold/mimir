import { type ReactNode, useEffect, useRef, useState } from "react";
import { Badge } from "../../../components/ui/badge.tsx";
import { Button } from "../../../components/ui/button.tsx";
import type {
	AgentConnection,
	AgentPresence,
} from "../../../lib/workspace/agent-pairing.ts";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import { AgentKnowledgePanel } from "../../knowledge/index.ts";

const labels: Record<AgentPresence, string> = {
	connected: "Connected",
	disconnected: "Not connected",
	connecting: "Hermes is connecting…",
	waiting: "Waiting for Hermes",
	offline: "Offline",
};

export function AgentConnectionPanel({
	server,
	children,
	showEmpty = false,
}: {
	server: WorkspaceClient;
	children: (
		connection: AgentConnection | undefined,
		busy: boolean,
	) => ReactNode;
	showEmpty?: boolean;
}) {
	const [connection, setConnection] = useState<AgentConnection>();
	const [confirmGeneration, setConfirmGeneration] = useState<string>();
	const [failed, setFailed] = useState(false);
	const [busy, setBusy] = useState(false);
	const [notice, setNotice] = useState("");
	const keepAgent = useRef<HTMLButtonElement>(null);
	const confirming = Boolean(
		connection?.bound && confirmGeneration === connection.generation,
	);
	useEffect(() => {
		if (confirming) keepAgent.current?.focus();
	}, [confirming]);
	useEffect(() => {
		if (busy || failed) return;
		const request = new AbortController();
		let timer: ReturnType<typeof setTimeout>;
		async function refresh() {
			try {
				if (document.visibilityState === "visible") {
					const data = await server.call(
						"agent_connection",
						{},
						request.signal,
					);
					if (request.signal.aborted) return;
					if (
						typeof data.generation !== "string" ||
						!data.generation ||
						typeof data.bound !== "boolean" ||
						(data.presence !== undefined &&
							!Object.hasOwn(labels, data.presence))
					)
						throw new Error("Invalid connection status");
					setConnection(data);
					setConfirmGeneration((old) =>
						old === data.generation ? old : undefined,
					);
				}
				timer = setTimeout(refresh, 5000);
			} catch {
				if (request.signal.aborted) return;
				setConnection(undefined);
				setConfirmGeneration(undefined);
				setNotice("Could not check this workspace’s agent connection.");
				setFailed(true);
			}
		}
		void refresh();
		return () => {
			request.abort();
			clearTimeout(timer);
		};
	}, [server, busy, failed]);
	async function disconnect() {
		if (!connection?.bound || !confirming || busy) return;
		setConfirmGeneration(undefined);
		setBusy(true);
		setNotice("");
		try {
			await server.call("agent_disconnect", {
				generation: connection.generation,
			});
			setNotice("Agent disconnected.");
		} catch {
			setNotice(
				"Disconnection was not confirmed. Check the connection before trying again.",
			);
			setFailed(true);
		} finally {
			setConnection(undefined);
			setBusy(false);
		}
	}
	const name = connection?.instance_name;
	// The native plugin's display name is `Hermes · <hostname>`; arbitrary labels are not hostnames.
	const prefix = "Hermes · ";
	const reported = name?.startsWith(prefix) ? name.slice(prefix.length) : "";
	const hostname = /^[A-Za-z0-9.-]+$/.test(reported) ? reported : undefined;
	const presence = connection?.presence;
	return (
		<>
			{!connection && !failed && <p role="status">Checking this workspace…</p>}
			{connection?.bound && (
				<div className="hermes-connection-summary">
					<div className="hermes-connection-title">
						<h3>
							<bdi>{name ?? "Hermes"}</bdi>
						</h3>
						<Badge className="hermes-presence" data-presence={presence}>
							{presence ? labels[presence] : "Authorized"}
						</Badge>
					</div>
					<dl className="hermes-connection-facts">
						<div>
							<dt>Hostname (reported)</dt>
							<dd>
								<bdi>{hostname ?? "Not reported"}</bdi>
							</dd>
						</div>
						<div>
							<dt>Last observed source IP</dt>
							<dd>
								<bdi>{connection.source_ip ?? "Not reported"}</bdi>
							</dd>
						</div>
						<div>
							<dt>Last contact</dt>
							<dd>
								{connection.last_seen == null ? (
									"Not yet recorded"
								) : (
									<time
										dateTime={new Date(
											connection.last_seen * 1000,
										).toISOString()}
									>
										{new Date(connection.last_seen * 1000).toLocaleString()}
									</time>
								)}
							</dd>
						</div>
					</dl>
					{server.supportsKnowledge && (
						<AgentKnowledgePanel
							key={connection.generation}
							server={server}
							agentName={name ?? "Hermes"}
						/>
					)}
					{confirming ? (
						<section
							className="hermes-disconnect-confirm"
							aria-label="Confirm agent disconnection"
						>
							<p>
								Disconnect{" "}
								<strong>
									<bdi>{name ?? "Hermes"}</bdi>
								</strong>{" "}
								from this workspace? It will no longer receive tasks or return
								results.
							</p>
							<div className="rename-actions">
								<Button
									variant="destructive"
									type="button"
									onClick={() => void disconnect()}
								>
									Confirm disconnect
								</Button>
								<Button
									ref={keepAgent}
									variant="ghost"
									type="button"
									onClick={() => setConfirmGeneration(undefined)}
								>
									Keep agent
								</Button>
							</div>
						</section>
					) : (
						<Button
							variant="outline"
							type="button"
							disabled={busy}
							onClick={() => setConfirmGeneration(connection.generation)}
						>
							Disconnect
						</Button>
					)}
				</div>
			)}
			{connection &&
				!connection.bound &&
				(presence === "waiting" ? (
					<p role="status">Waiting for Hermes</p>
				) : (
					showEmpty && <p>No agent is authorized for this workspace.</p>
				))}
			{children(connection, busy || !connection)}
			{notice && <p role="status">{notice}</p>}
			{failed && (
				<Button
					variant="outline"
					type="button"
					onClick={() => {
						setNotice("");
						setFailed(false);
					}}
				>
					Check connection
				</Button>
			)}
		</>
	);
}
