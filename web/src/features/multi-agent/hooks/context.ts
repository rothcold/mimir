import { createContext, useContext } from "react";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type { ComposerDraftProps } from "../../composer/index.ts";
import type { Directory } from "../../workspace/index.ts";
export type AgentWorkspace = ComposerDraftProps & {
	owner?: string;
	directory: Directory;
	mediaClient: WorkspaceClient;
};
export const AgentContext = createContext<AgentWorkspace | null>(null);
export function useAgents() {
	const data = useContext(AgentContext);
	if (!data) throw new Error("Missing agent workspace");
	const { roster, conversations = [] } = data.directory;
	return {
		...data,
		roster,
		conversations,
		agents: roster?.items ?? [],
		refresh: data.directory.refreshDirectory,
	};
}
