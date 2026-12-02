import { createRoot } from "react-dom/client";
import {
	PairingApproval,
	PairingInstruction,
} from "../../src/features/agent-pairing/index.ts";
import type { AgentPairStatus } from "../../src/lib/workspace/agent-pairing.ts";
import { takeAgentPairingRoute } from "../../src/lib/workspace/agent-pairing-route.ts";
import type { WorkspaceClient } from "../../src/lib/workspace/client.ts";
import "../../src/assets/app.css";

// This fixture isolates UI transitions. Hosted Chromium acceptance supplies real Noise receipts.
const fixture = {
	calls: [] as { name: string; fields: object }[],
	status: "waiting" as AgentPairStatus,
};
Object.assign(window, { pairingFixture: fixture });
const fields = new URLSearchParams(location.search);
const route = takeAgentPairingRoute();
const expires =
	Math.floor(Date.now() / 1000) +
	(route?.kind === "request" && route.code === "ABCD-9999" ? 3 : 60);
const server = {
	signal: new AbortController().signal,
	async call(name: string, fields: { user_code: string }) {
		fixture.calls.push({ name, fields });
		if (name === "agent_pair_preview")
			return {
				instance_name: "Test laptop",
				workspace: "Fixture owner",
				platform: "hermes",
				user_code: fields.user_code,
				expires_at: expires,
				generation: "fixture-generation",
				replacing: true,
			};
		if (name === "agent_pair_progress") return { status: fixture.status };
		return { type: "ok" };
	},
} as unknown as WorkspaceClient;
if (fields.has("clipboard"))
	Object.defineProperty(navigator, "clipboard", {
		value: {
			writeText: async () => {
				throw new Error("Clipboard denied by fixture");
			},
		},
	});

const root = document.getElementById("root");
if (!root) throw new Error("Missing fixture element");
createRoot(root).render(
	<main className="gate-main">
		<section id="gate" className="pairing-gate">
			{route?.kind === "request" ? (
				<PairingApproval
					server={server}
					code={route.code}
					expires={expires}
					recordAttempt={() => {}}
					manage={() => {}}
					firstTask={() => location.assign("/#channel/general")}
					switchAccount={(event) => event.preventDefault()}
					switching={false}
				/>
			) : (
				<PairingInstruction origin={location.origin} />
			)}
		</section>
	</main>,
);
