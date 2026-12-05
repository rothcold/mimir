import { useState } from "react";
import { Label } from "../../../components/ui/label.tsx";
import { Button } from "../../../components/ui/button.tsx";
import { Input } from "../../../components/ui/input.tsx";
import {
	isPairingCode,
	normalizePairingCode,
} from "../../../lib/workspace/agent-pairing.ts";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import { AgentConnectionPanel } from "./agent-connection-panel.tsx";

export function PairingManagement({
	server,
	beginPairing,
}: {
	server: WorkspaceClient;
	beginPairing: (code: string) => void;
}) {
	const [code, setCode] = useState("");
	const [notice, setNotice] = useState("");
	return (
		<>
			<h1 id="hermes-connect-heading">Agent connection</h1>
			<AgentConnectionPanel
				key={`${server.key}:${server.deviceId}`}
				server={server}
				showEmpty
			>
				{(_, busy) => (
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
							<Label htmlFor="hermes-pairing-code">
								Hermes connection code
							</Label>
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
							Enter the one-time code displayed by the verified Hermes plugin.
							Check the workspace and agent before approving.
						</p>
						<Button variant="outline" type="submit" disabled={busy}>
							Continue
						</Button>
						{notice && <p role="status">{notice}</p>}
					</form>
				)}
			</AgentConnectionPanel>
		</>
	);
}
