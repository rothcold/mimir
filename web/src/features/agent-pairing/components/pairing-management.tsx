import { useEffect, useRef, useState } from "react";
import type { AgentConnection } from "../../../lib/workspace/agent-pairing.ts";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";

export function PairingManagement({ server }: { server: WorkspaceClient }) {
	const [connection, setConnection] = useState<AgentConnection>();
	const [confirmGeneration, setConfirmGeneration] = useState<string>();
	const [checking, setChecking] = useState(true);
	const [busy, setBusy] = useState(false);
	const [notice, setNotice] = useState("");
	useEffect(() => {
		if (!checking) return;
		const request = new AbortController();
		void server
			.call("agent_connection", {}, request.signal)
			.then((data) => {
				if (
					!data.generation ||
					typeof data.generation !== "string" ||
					typeof data.bound !== "boolean"
				)
					throw new Error();
				setConnection(data);
			})
			.catch(() => {
				if (!request.signal.aborted)
					setNotice("Could not check this workspace’s agent connection.");
			})
			.finally(() => {
				if (!request.signal.aborted) setChecking(false);
			});
		return () => request.abort();
	}, [server, checking]);
	const confirming = Boolean(
		confirmGeneration && confirmGeneration === connection?.generation,
	);
	const keepAgent = useRef<HTMLButtonElement>(null);
	useEffect(() => {
		if (confirming) keepAgent.current?.focus();
	}, [confirming]);
	async function disconnect() {
		if (
			!connection?.bound ||
			confirmGeneration !== connection.generation ||
			busy
		)
			return;
		setConfirmGeneration(undefined);
		setBusy(true);
		setNotice("");
		try {
			await server.call("agent_disconnect", {
				generation: connection.generation,
			});
			setNotice("Agent disconnected.");
			setConnection(undefined);
			setChecking(true);
		} catch {
			setConnection(undefined);
			setNotice(
				"Disconnection was not confirmed. Check the connection before trying again.",
			);
		} finally {
			setBusy(false);
		}
	}
	return (
		<>
			<h1>Agent connection</h1>
			{checking && <p role="status">Checking this workspace…</p>}
			{connection &&
				(connection.bound ? (
					<>
						<p>
							<bdi>{connection.instance_name ?? "An agent"}</bdi> is authorized
							for this workspace.
						</p>
						{connection.last_seen !== null && (
							<p>
								Last contact:{" "}
								{new Date(connection.last_seen * 1000).toLocaleString()}
							</p>
						)}
						<p>
							Disconnecting prevents this agent from collecting tasks or
							returning results.
						</p>
						{confirming ? (
							<section aria-label="Confirm agent disconnection">
								<p>Disconnecting does not restore a previous agent.</p>
								<div className="rename-actions">
									<button
										className="danger-action"
										type="button"
										onClick={() => void disconnect()}
									>
										Confirm disconnect
									</button>
									<button
										className="quiet"
										type="button"
										ref={keepAgent}
										onClick={() => setConfirmGeneration(undefined)}
									>
										Keep agent
									</button>
								</div>
							</section>
						) : (
							<button
								className="danger-action"
								type="button"
								disabled={busy}
								onClick={() => setConfirmGeneration(connection.generation)}
							>
								Disconnect agent
							</button>
						)}
					</>
				) : (
					<p>No agent is authorized for this workspace.</p>
				))}
			{!connection && !checking && notice && (
				<button
					type="button"
					className="quiet"
					disabled={busy}
					onClick={() => {
						setNotice("");
						setChecking(true);
					}}
				>
					Check connection
				</button>
			)}
			<p role="status">{notice}</p>
		</>
	);
}
