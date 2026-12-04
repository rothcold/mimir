import { Label } from "../../../components/ui/label.tsx";
import { Button } from "../../../components/ui/button.tsx";
import { Input } from "../../../components/ui/input.tsx";
import { useEffect, useRef, useState } from "react";
import {
	isPairingCode,
	normalizePairingCode,
	type AgentConnection,
} from "../../../lib/workspace/agent-pairing.ts";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";

export function PairingManagement({
	server,
	beginPairing,
}: {
	server: WorkspaceClient;
	beginPairing: (code: string) => void;
}) {
	const [connection, setConnection] = useState<AgentConnection>();
	const [confirmGeneration, setConfirmGeneration] = useState<string>();
	const [checking, setChecking] = useState(true);
	const [busy, setBusy] = useState(false);
	const [notice, setNotice] = useState("");
	const [code, setCode] = useState("");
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
			<h1 id="hermes-connect-heading">Agent connection</h1>
			<form
				onSubmit={(event) => {
					event.preventDefault();
					const compact = normalizePairingCode(code);
					if (!isPairingCode(compact)) {
						setNotice("Enter the 8-character code shown by Hermes.");
						return;
					}
					setCode("");
					setNotice("");
					beginPairing(compact);
				}}
			>
				<div className="gate-field">
					<Label htmlFor="hermes-pairing-code">Hermes connection code</Label>
					<Input
						id="hermes-pairing-code"
						value={code}
						onChange={(event) => setCode(event.target.value)}
						autoComplete="off"
						autoCapitalize="characters"
						spellCheck={false}
						aria-describedby="pairing-code-help"
					/>
				</div>
				<p id="pairing-code-help">
					Enter the one-time code displayed by the verified Hermes plugin. Check
					the workspace and agent before approving.
				</p>
				<Button variant="outline" type="submit" disabled={checking || busy}>
					Continue
				</Button>
			</form>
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
									<Button
										variant="destructive"
										type="button"
										onClick={() => void disconnect()}
									>
										Confirm disconnect
									</Button>
									<Button
										variant="ghost"
										type="button"
										ref={keepAgent}
										onClick={() => setConfirmGeneration(undefined)}
									>
										Keep agent
									</Button>
								</div>
							</section>
						) : (
							<Button
								variant="destructive"
								type="button"
								disabled={busy}
								onClick={() => setConfirmGeneration(connection.generation)}
							>
								Disconnect agent
							</Button>
						)}
					</>
				) : (
					<p>No agent is authorized for this workspace.</p>
				))}
			{!connection && !checking && notice && (
				<Button
					variant="ghost"
					type="button"
					disabled={busy}
					onClick={() => {
						setNotice("");
						setChecking(true);
					}}
				>
					Check connection
				</Button>
			)}
			<p role="status">{notice}</p>
		</>
	);
}
