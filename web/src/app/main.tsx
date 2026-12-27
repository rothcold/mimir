import { CSPProvider } from "@base-ui/react/csp-provider";
import { createRoot } from "react-dom/client";
import { takeGitHubCallback, takeInviteLink } from "../features/auth/index.ts";
import { takeAgentPairingRoute } from "../lib/workspace/agent-pairing-route.ts";
import { App } from "./app.tsx";
import "../assets/app.css";
import "../assets/multi-agent.css";

takeInviteLink();
// An invite link opened in an existing tab only changes the fragment: read it, then start fresh.
window.addEventListener("hashchange", () => {
	if (location.pathname !== "/" || !location.hash.startsWith("#invite="))
		return;
	takeInviteLink();
	location.reload();
});
const initialPairing = takeAgentPairingRoute();
const callback = takeGitHubCallback();
const root = document.getElementById("root");
if (root)
	createRoot(root).render(
		<CSPProvider disableStyleElements>
			<App callback={callback} initialPairing={initialPairing} />
		</CSPProvider>,
	);
