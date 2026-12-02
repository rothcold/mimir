import { useCallback, useEffect, useRef, useState } from "react";
import { useSubmit } from "../../../hooks/use-submit.ts";
import { isApprovalDraft } from "../../../lib/workspace/approval.ts";
import {
	type Backend,
	configuredBackends,
	type Selection,
	selectionKey,
} from "../../../lib/workspace/backend.ts";
import { clearWorkspaceRoute } from "../../../lib/workspace/browser-route.ts";
import { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type { Draft } from "../../../lib/workspace/models.ts";
import { failure } from "../../../utils/report.ts";
import type { AttachmentDrafts } from "../../media/index.ts";
import {
	connectionPreference,
	rememberedSelection,
	rememberSelection,
} from "../model/connection-preference.ts";

type Gate =
	| { page: "loading" | "connect" }
	| { page: "login" | "workspace" | "reconnect"; client: WorkspaceClient };
export function useWorkspaceSession(officialCallback: boolean) {
	const [gate, setGate] = useState<Gate>({ page: "loading" });
	const [backends, setBackends] = useState<Backend[]>([]);
	const [official, setOfficial] = useState<Selection>();
	const [serverId, setServerId] = useState("");
	const [pin, setPin] = useState("");
	const [previous, setPrevious] = useState<{
		selection: Selection;
		wasDisconnected: boolean;
	}>();
	const [restoringPrevious, setRestoringPrevious] = useState(false);
	const clientRef = useRef<WorkspaceClient>(undefined);
	const workspaceDevice = useRef<{ scope: string; id: string }>(undefined);
	const drafts = useRef(new Map<string, Draft>());
	const [attachmentDrafts, setAttachmentDrafts] = useState<AttachmentDrafts>(
		{},
	);
	const [notice, report] = useState("");
	const { busy, submit } = useSubmit(report);
	const clearDrafts = useCallback(() => {
		drafts.current = new Map();
		setAttachmentDrafts({});
	}, []);
	const enterWorkspace = useCallback(
		(client: WorkspaceClient, fresh = false) => {
			const id = client.deviceId;
			if (!id || clientRef.current !== client || client.signal.aborted) return;
			const previous = workspaceDevice.current;
			if (previous && (previous.scope !== client.key || previous.id !== id)) {
				clearDrafts();
				clearWorkspaceRoute();
			} else if (fresh && client.selection.official) clearWorkspaceRoute();
			workspaceDevice.current = { scope: client.key, id };
			setGate({ page: "workspace", client });
		},
		[clearDrafts],
	);
	const expire = useCallback(
		(detail: string) => {
			const client = clientRef.current;
			if (!client) return;
			client.close();
			workspaceDevice.current = undefined;
			clearDrafts();
			if (client.selection.official) clearWorkspaceRoute();
			report(detail);
			const next = new WorkspaceClient(client.selection);
			clientRef.current = next;
			if (!next.selection.official) {
				setGate({ page: "login", client: next });
				return;
			}
			setGate({ page: "loading" });
			void next.check({ restore: false }).then(
				() => {
					if (clientRef.current === next && !next.signal.aborted)
						setGate({ page: "login", client: next });
				},
				(error) => {
					if (clientRef.current !== next) return;
					report([detail, failure(error)].filter(Boolean).join(" "));
					setGate({ page: "login", client: next });
				},
			);
		},
		[clearDrafts],
	);
	const clearIncompleteUploads = useCallback(() => {
		setAttachmentDrafts((all) =>
			Object.fromEntries(
				Object.entries(all).map(([key, entries]) => [
					key,
					entries.filter((entry) => entry.item),
				]),
			),
		);
	}, []);
	const watchConnection = useCallback(
		(client: WorkspaceClient) => {
			client.onExpired((error) => {
				if (clientRef.current === client) expire(error.message);
			});
			client.onLost(({ uncertain }) => {
				if (clientRef.current !== client) return;
				for (const [key, draft] of drafts.current) {
					if (isApprovalDraft(draft.text)) drafts.current.delete(key);
					else if (draft.approval)
						drafts.current.set(key, { ...draft, approval: undefined });
				}
				clearIncompleteUploads();
				report(
					uncertain
						? "A submitted change may have committed without a receipt. Check the workspace after reconnecting; nothing was retried."
						: "",
				);
				setGate({ page: "reconnect", client });
			});
		},
		[clearIncompleteUploads, expire],
	);
	const openSelection = useCallback(
		async (selection: Selection, beforeDisplay?: () => void) => {
			clientRef.current?.close();
			const client = new WorkspaceClient(selection);
			clientRef.current = client;
			watchConnection(client);
			const warning = await client.check();
			if (clientRef.current !== client || client.signal.aborted) return;
			if (warning) report(warning.message);
			beforeDisplay?.();
			if (client.authorized) enterWorkspace(client);
			else {
				if (workspaceDevice.current || (warning && client.selection.official)) {
					workspaceDevice.current = undefined;
					clearDrafts();
					clearWorkspaceRoute();
				}
				setGate({ page: "login", client });
			}
		},
		[clearDrafts, enterWorkspace, watchConnection],
	);
	useEffect(() => {
		let active = true;
		void (async () => {
			try {
				const config = await configuredBackends();
				if (!active) return;
				const configuredOfficial = config.official;
				let officialSelection: Selection | undefined;
				const manual = config.backends.filter(
					(item) => item.id !== configuredOfficial?.backend,
				);
				if (configuredOfficial !== undefined) {
					const backend = config.backends.find(
						(item) => item.id === configuredOfficial?.backend,
					);
					if (
						configuredOfficial?.version !== 1 ||
						!backend ||
						!/^[0-9a-f]{64}$/.test(configuredOfficial.pin)
					)
						throw new Error(
							"Invalid trusted official workspace configuration.",
						);
					officialSelection = {
						backend,
						pin: configuredOfficial.pin,
						official: true,
					};
					setOfficial(officialSelection);
				}
				setBackends(manual);
				const remembered = rememberedSelection();
				const backend = manual.find(
					(item) =>
						item.id === remembered?.id && item.scope === remembered.scope,
				);
				setServerId(
					backend?.id ??
						manual.find((item) => item.id === config.defaultBackend)?.id ??
						manual[0]?.id ??
						"",
				);
				if (officialCallback && officialSelection) {
					await openSelection(officialSelection);
				} else if (backend && remembered) {
					setPin(remembered.pin);
					await openSelection({ backend, pin: remembered.pin });
				} else if (officialSelection) {
					await openSelection(officialSelection);
				} else setGate({ page: "connect" });
			} catch (error) {
				if (active) {
					report(failure(error));
					const client = clientRef.current;
					setGate(
						client?.selection.official
							? { page: "reconnect", client }
							: { page: "connect" },
					);
				}
			}
		})();
		return () => {
			active = false;
			clientRef.current?.close();
			clientRef.current = undefined;
		};
	}, [officialCallback, openSelection]);
	function changeServer() {
		const client = clientRef.current;
		if (!client) return;
		setPrevious({
			selection: client.selection,
			wasDisconnected: gate.page === "reconnect",
		});
		setServerId(
			client.selection.official
				? (backends[0]?.id ?? "")
				: client.selection.backend.id,
		);
		setPin(client.selection.official ? "" : client.selection.pin);
		client.close();
		clearIncompleteUploads();
		clientRef.current = undefined;
		report("");
		setGate({ page: "connect" });
	}
	async function connect() {
		const backend = backends.find(({ id }) => id === serverId);
		if (!backend) throw new Error("Choose a configured trusted backend.");
		const next = { backend, pin: pin.trim().toLowerCase() };
		await openSelection(next, () => {
			if (previous && selectionKey(previous.selection) !== selectionKey(next)) {
				// Never apply a different responder's route or draft to the verified workspace.
				clearWorkspaceRoute();
				clearDrafts();
			}
		});
		rememberSelection(next);
		setPrevious(undefined);
	}
	async function cancelServerChange() {
		if (!previous || restoringPrevious) return;
		report("");
		if (previous.wasDisconnected) {
			clientRef.current?.close();
			const client = new WorkspaceClient(previous.selection);
			clientRef.current = client;
			setGate({ page: "reconnect", client });
			setPrevious(undefined);
			return;
		}
		setRestoringPrevious(true);
		try {
			await openSelection(previous.selection);
			setPrevious(undefined);
		} catch (error) {
			report(failure(error));
		} finally {
			setRestoringPrevious(false);
		}
	}
	async function signIn(form: HTMLFormElement) {
		if (gate.page !== "login") return;
		const { client } = gate;
		const credentials = new FormData(form);
		const name = String(credentials.get("name") ?? "").trim() || "Web browser";
		watchConnection(client);
		const enrollment = client.enroll(
			client.selection.official
				? {
						username: String(credentials.get("username") ?? "").trim(),
						password: String(credentials.get("password") ?? ""),
					}
				: { owner_token: String(credentials.get("token") ?? "") },
			name,
		);
		credentials.delete("password");
		credentials.delete("token");
		form.reset();
		await enrollment;
		enterWorkspace(client, true);
	}
	const selectedClient = "client" in gate ? gate.client : undefined;
	const allowServerChange =
		!selectedClient?.selection.official || backends.length > 0;
	const currentServer = gate.page === "workspace" ? gate.client : undefined;
	useEffect(() => {
		if (currentServer) watchConnection(currentServer);
	}, [currentServer, watchConnection]);
	const reportWorkspace = useCallback(
		(detail: string) => {
			if (clientRef.current === currentServer && !currentServer?.signal.aborted)
				report(detail);
		},
		[currentServer],
	);
	function choose(id: string) {
		setServerId(id);
		setPin(id === previous?.selection.backend.id ? previous.selection.pin : "");
	}
	const openOfficial =
		official &&
		submit(async () => {
			await openSelection(official, () => {
				if (
					previous &&
					selectionKey(previous.selection) !== selectionKey(official)
				) {
					clearWorkspaceRoute();
					clearDrafts();
				}
			});
			try {
				localStorage.removeItem(connectionPreference);
			} catch {
				/* Current connection still works. */
			}
			setPrevious(undefined);
		});
	return {
		gate,
		backends,
		serverId,
		pin,
		setPin,
		previous,
		restoringPrevious,
		drafts,
		attachmentDrafts,
		setAttachmentDrafts,
		notice,
		report,
		enterWorkspace,
		busy,
		submit,
		expire,
		changeServer: allowServerChange ? changeServer : undefined,
		connect,
		cancelServerChange,
		signIn,
		openSelection,
		reportWorkspace,
		choose,
		openOfficial,
	};
}
