import { useCallback, useEffect, useRef, useState } from "react";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type {
	Channel,
	Chat,
	WorkspaceDirectory,
} from "../../../lib/workspace/models.ts";
import { failure, type Report } from "../../../utils/report.ts";
import {
	patchDirectoryThread,
	type ThreadPatch,
} from "../model/directory-threads.ts";
export function useWorkspaceDirectory(server: WorkspaceClient, report: Report) {
	const [directory, setDirectory] = useState<WorkspaceDirectory>({
		channels: [],
		chats: [],
	});
	const revision = useRef(0);
	const [refreshKey, setRefreshKey] = useState(0);
	const refreshDirectory = useCallback(() => {
		revision.current++;
		setRefreshKey((key) => key + 1);
	}, []);
	// biome-ignore lint/correctness/useExhaustiveDependencies: refreshKey invalidates a pending directory read.
	useEffect(() => {
		let active = true;
		let timer: number;
		async function refresh() {
			const started = revision.current;
			try {
				const value = await server.directory();
				if (active && revision.current === started) setDirectory(value);
			} catch (e) {
				if (active) report(failure(e));
			} finally {
				if (active) timer = window.setTimeout(refresh, 4000);
			}
		}
		void refresh();
		return () => {
			active = false;
			clearTimeout(timer);
		};
	}, [server, report, refreshKey]);
	function recordThread(thread: Omit<Chat, "archived">) {
		revision.current += 1;
		setDirectory((old) => {
			const existing = old.chats.find((chat) => chat.id === thread.id);
			return {
				...old,
				chats: [
					{ archived: existing?.archived ?? 0, ...thread },
					...old.chats.filter((chat) => chat.id !== thread.id),
				],
			};
		});
	}
	function recordCategory(channel: Omit<Channel, "archived">) {
		revision.current += 1;
		setDirectory((old) => ({
			...old,
			channels: [...old.channels, { ...channel, archived: 0 }],
		}));
	}
	function updateThread(id: string, patch: ThreadPatch) {
		revision.current += 1;
		setDirectory((old) => patchDirectoryThread(old, id, patch));
	}
	function updateCategory(id: string, patch: Partial<Channel>) {
		revision.current += 1;
		setDirectory((old) => ({
			...old,
			channels: old.channels.map((channel) =>
				channel.id === id ? { ...channel, ...patch } : channel,
			),
		}));
	}
	return {
		...directory,
		refreshDirectory,
		recordThread,
		recordCategory,
		updateThread,
		updateCategory,
	};
}
export type Directory = ReturnType<typeof useWorkspaceDirectory>;
