import { CSPProvider } from "@base-ui/react/csp-provider";
import { createRoot } from "react-dom/client";
import { takeGitHubCallback } from "../features/auth/index.ts";
import { takeAgentPairingRoute } from "../lib/workspace/agent-pairing-route.ts";
import { App } from "./app.tsx";
import "../assets/app.css";

const initialPairing = takeAgentPairingRoute();
const callback = takeGitHubCallback();
const root = document.getElementById("root");
if (root)
	createRoot(root).render(
		<CSPProvider disableStyleElements>
			<App callback={callback} initialPairing={initialPairing} />
		</CSPProvider>,
	);
