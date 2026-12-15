import { useCallback, useEffect, useState } from "react";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type {
	KnowledgeLibrary,
	KnowledgePendingItem,
} from "../../../lib/workspace/knowledge.ts";
import { readThrough } from "../../../lib/workspace/offline.ts";
import { failure } from "../../../utils/report.ts";
import { allPages } from "../api/knowledge-api.ts";

export function useKnowledgeLibraries(server: WorkspaceClient) {
	const [libraries, setLibraries] = useState<KnowledgeLibrary[]>();
	const [pending, setPending] = useState<KnowledgePendingItem[]>();
	const [error, setError] = useState("");
	const [revision, setRevision] = useState(0);
	useEffect(() => {
		// The revision requests a fresh load after a change.
		void revision;
		const request = new AbortController();
		const { signal } = request;
		void (async () => {
			try {
				const libraries = await readThrough(
					server,
					"libraries",
					async () =>
						(await server.knowledge("knowledge_libraries", {}, signal))
							.libraries,
				);
				if (signal.aborted) return;
				setLibraries(libraries);
				setError("");
				if (server.offline) return;
				const items = await allPages(
					async (after) =>
						(
							await server.knowledge(
								"knowledge_pending",
								after ? { after } : {},
								signal,
							)
						).page,
				);
				setPending(items);
			} catch (e) {
				if (!signal.aborted) setError(failure(e));
			}
		})();
		return () => request.abort();
	}, [server, revision]);
	const reload = useCallback(() => setRevision((value) => value + 1), []);
	return { libraries, pending, error, reload };
}
export type KnowledgeLibraries = ReturnType<typeof useKnowledgeLibraries>;
