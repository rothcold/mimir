import { useState } from "react";
import { createRoot } from "react-dom/client";
import {
	PairingApproval,
	HermesConnectionSettings,
	PairingInstruction,
	PairingManagement,
} from "../../src/features/agent-pairing/index.ts";
import { NoiseError } from "../../src/lib/noise/noise-link.ts";
import type {
	AgentPairStatus,
	AgentPresence,
} from "../../src/lib/workspace/agent-pairing.ts";
import { takeAgentPairingRoute } from "../../src/lib/workspace/agent-pairing-route.ts";
import type { WorkspaceClient } from "../../src/lib/workspace/client.ts";
import "../../src/assets/app.css";

// This fixture isolates UI transitions. Hosted Chromium acceptance supplies real Noise receipts.
const fixture = {
	calls: [] as { name: string; fields: object }[],
	status: "waiting" as AgentPairStatus,
	bound: true,
	presence: "connected" as AgentPresence,
	generation: "fixture-grant",
};
Object.assign(window, { pairingFixture: fixture });
const route = takeAgentPairingRoute();
const expires =
	Math.floor(Date.now() / 1000) +
	(route?.kind === "request" && route.code === "ABCD-9999" ? 3 : 60);
const server = {
	signal: new AbortController().signal,
	async call(name: string, fields: { user_code: string }) {
		fixture.calls.push({ name, fields });
		if (name === "agent_pair_preview" && fields.user_code === "ABCD-7777")
			throw new NoiseError("missing", "Unavailable fixture request");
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
		if (name === "agent_pair_decide" && fields.user_code === "ABCD-8888")
			throw new NoiseError("storage", "Unconfirmed fixture receipt");
		if (name === "agent_pair_progress") return { status: fixture.status };
		if (name === "agent_pair_cancel" && fixture.status === "connecting")
			throw new NoiseError("conflict", "Fixture grant has activated");
		if (name === "agent_connection")
			return {
				bound: fixture.bound,
				generation: fixture.generation,
				instance_name: fixture.bound ? "Hermes · atlas-test" : null,
				last_seen: fixture.bound ? 1800000100 : null,
				presence: fixture.bound ? fixture.presence : "disconnected",
				source_ip: fixture.bound
					? "2001:db8:1234:5678:9abc:def0:1234:5678"
					: undefined,
			};
		if (name === "agent_disconnect") fixture.bound = false;
		return { type: "ok" };
	},
} as unknown as WorkspaceClient;
function PairingFixture() {
	const [activeRoute, setActiveRoute] = useState(route);
	const [showManagement, setShowManagement] = useState(
		route?.kind === "management",
	);
	return (
		<main className="gate-main">
			<section id="gate" className="pairing-gate">
				{showManagement ? (
					<PairingManagement
						server={server}
						beginPairing={(code) => {
							setActiveRoute({
								kind: "request",
								code,
								expires: Math.floor(Date.now() / 1000) + 60,
							});
							setShowManagement(false);
						}}
					/>
				) : activeRoute?.kind === "request" ? (
					<PairingApproval
						server={server}
						code={activeRoute.code}
						expires={activeRoute.expires}
						recordAttempt={() => {}}
						manage={() => setShowManagement(true)}
						firstTask={() => location.assign("/#channel/general")}
						switchAccount={(event) => event.preventDefault()}
						switching={false}
					/>
				) : location.pathname === "/settings" ? (
					<HermesConnectionSettings origin={location.origin} server={server} />
				) : (
					<PairingInstruction origin={location.origin} server={server} />
				)}
			</section>
		</main>
	);
}

const root = document.getElementById("root");
if (!root) throw new Error("Missing fixture element");
createRoot(root).render(<PairingFixture />);
