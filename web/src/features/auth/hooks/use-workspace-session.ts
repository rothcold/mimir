import { useCallback, useEffect, useRef, useState } from "react";
import { useSubmit } from "../../../hooks/use-submit.ts";
import {
	type AgentPairingRoute,
	agentPairingPath,
	takeAgentPairingRoute,
} from "../../../lib/workspace/agent-pairing-route.ts";
import { isApprovalDraft } from "../../../lib/workspace/approval.ts";
import { isPairingCode } from "../../../lib/workspace/agent-pairing.ts";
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
import {
	discardPendingGitHubIntent,
	type GitHubCallback,
} from "../model/github-callback.ts";

type Gate =
	| { page: "loading" | "connect" }
	| { page: "login"; client: WorkspaceClient; callback?: GitHubCallback }
	| { page: "workspace" | "reconnect"; client: WorkspaceClient };
export function useWorkspaceSession(
	callback?: GitHubCallback,
	initialPairing?: AgentPairingRoute,
) {
	const [pairing, setPairing] = useState(initialPairing);
	const pairingEntry = useRef(initialPairing);
	useEffect(() => {
		function readRoute() {
			setPairing(takeAgentPairingRoute());
		}
		function readFragment() {
			// popstate may already have consumed the fragment for the same history traversal.
			if (location.pathname === agentPairingPath && location.hash) readRoute();
		}
		window.addEventListener("hashchange", readFragment);
		window.addEventListener("popstate", readRoute);
		return () => {
			window.removeEventListener("hashchange", readFragment);
			window.removeEventListener("popstate", readRoute);
		};
	}, []);
	const [gate, setGate] = useState<Gate>({ page: "loading" });
	const initialCallback = useRef(callback);
	// A callback visit must sign in explicitly, even if it reconnects or selects a server.
	const allowRestore = useRef(callback === undefined);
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
	const [dismissed, dismiss] = useState(false);
	const { busy, submit } = useSubmit(report);
	const clearDrafts = useCallback(() => {
		drafts.current = new Map();
		setAttachmentDrafts({});
	}, []);
	const acceptWorkspaceDevice = useCallback(
		(client: WorkspaceClient) => {
			const id = client.deviceId;
			if (
				!id ||
				clientRef.current !== client ||
				(client.signal.aborted && !client.offline)
			)
				return;
			const previous = workspaceDevice.current;
			const changedDevice =
				previous !== undefined &&
				(previous.scope !== client.key || previous.id !== id);
			if (changedDevice) clearDrafts();
			workspaceDevice.current = { scope: client.key, id };
			return { changedDevice };
		},
		[clearDrafts],
	);
	const restoreWorkspace = useCallback(
		(client: WorkspaceClient) => {
			const accepted = acceptWorkspaceDevice(client);
			if (!accepted) return;
			if (accepted.changedDevice) clearWorkspaceRoute();
			setGate({ page: "workspace", client });
		},
		[acceptWorkspaceDevice],
	);
	const finishEnrollment = useCallback(
		(client: WorkspaceClient) => {
			const accepted = acceptWorkspaceDevice(client);
			if (!accepted) return;
			allowRestore.current = true;
			if (accepted.changedDevice || client.selection.official)
				clearWorkspaceRoute();
			setGate({ page: "workspace", client });
		},
		[acceptWorkspaceDevice],
	);
	const expire = useCallback(
		(detail: string) => {
			const client = clientRef.current;
			if (!client) return;
			discardPendingGitHubIntent();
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
				dismiss(false);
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
				setGate({ page: "workspace", client });
			});
		},
		[clearIncompleteUploads, expire],
	);
	const beginPairing = useCallback(
		(code: string) => {
			const client = clientRef.current;
			if (
				!isPairingCode(code) ||
				gate.page !== "workspace" ||
				!client?.authorized ||
				!client.pairingOrigin ||
				location.pathname !== agentPairingPath
			)
				return;
			setPairing({
				kind: "request",
				code,
				expires: Math.floor(Date.now() / 1000) + 600,
			});
		},
		[gate.page],
	);
	const consumeCallback = useCallback(() => {
		setGate((current) =>
			current.page === "login" && current.callback
				? { page: "login", client: current.client }
				: current,
		);
	}, []);
	const openSelection = useCallback(
		async (
			selection: Selection,
			beforeDisplay?: () => void,
			incoming?: GitHubCallback,
		) => {
			clientRef.current?.close();
			const client = new WorkspaceClient(selection);
			clientRef.current = client;
			watchConnection(client);
			const warning = await client.check({
				restore: allowRestore.current,
				allowCached: !incoming && !beforeDisplay && !pairingEntry.current,
			});
			if (
				clientRef.current !== client ||
				(client.signal.aborted && !client.offline)
			)
				return;
			if (warning) report(warning.message);
			beforeDisplay?.();
			if (client.authorized || client.offline) restoreWorkspace(client);
			else {
				if (workspaceDevice.current || (warning && client.selection.official)) {
					workspaceDevice.current = undefined;
					clearDrafts();
					clearWorkspaceRoute();
				}
				if (incoming && !client.supportsGitHubSignIn) {
					if ("code" in incoming) incoming.code = "";
					report("GitHub sign-in is unavailable on this verified server.");
				}
				setGate({
					page: "login",
					client,
					callback: client.supportsGitHubSignIn ? incoming : undefined,
				});
			}
		},
		[clearDrafts, restoreWorkspace, watchConnection],
	);
	useEffect(() => {
		let active = true;
		void (async () => {
			try {
				const config = await configuredBackends();
				if (!active) return;
				// Only the active setup can take the intent; cleanup may abandon the config fetch.
				const incoming = initialCallback.current;
				initialCallback.current = undefined;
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
						pairing: configuredOfficial.pairing,
					};
					if (
						incoming?.pairing &&
						incoming.scope === selectionKey(officialSelection) &&
						officialSelection.pairing?.origin === location.origin
					) {
						setPairing(incoming.pairing);
						history.replaceState(null, "", agentPairingPath);
					}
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
				if (incoming) {
					if (!officialSelection)
						throw new Error(
							"GitHub sign-in requires a verified official server.",
						);
					await openSelection(officialSelection, undefined, incoming);
				} else if (pairingEntry.current && officialSelection) {
					await openSelection(officialSelection);
				} else if (backend && remembered) {
					setPin(remembered.pin);
					await openSelection({ backend, pin: remembered.pin });
				} else if (officialSelection) {
					await openSelection(officialSelection);
				} else setGate({ page: "connect" });
			} catch (error) {
				if (active) {
					initialCallback.current = undefined;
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
	}, [openSelection]);
	function changeServer() {
		const client = clientRef.current;
		if (!client) return;
		discardPendingGitHubIntent();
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
		discardPendingGitHubIntent();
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
		finishEnrollment(client);
	}
	const selectedClient = "client" in gate ? gate.client : undefined;
	const allowServerChange =
		!selectedClient?.selection.official || backends.length > 0;
	const currentServer = gate.page === "workspace" ? gate.client : undefined;
	useEffect(() => {
		if (!currentServer) return;
		watchConnection(currentServer);
		if (
			currentServer.supportsKnowledge &&
			currentServer.authorized &&
			"serviceWorker" in navigator
		) {
			void navigator.serviceWorker.register("/offline.js").catch(() => {
				if (clientRef.current === currentServer)
					report("Offline page loading is unavailable in this browser.");
			});
		}
	}, [currentServer, watchConnection]);
	const disconnected = currentServer?.offline ? currentServer : undefined;
	useEffect(() => {
		if (!disconnected) return;
		let timer: number;
		let delay = 1000;
		let trying: WorkspaceClient | undefined;
		let stopped = false;
		const retry = async () => {
			if (stopped || trying || clientRef.current !== disconnected) return;
			clearTimeout(timer);
			if (disconnected.expiresAt * 1000 <= Date.now()) {
				void disconnected.forget().catch(() => {});
				expire("This device session expired. Sign in again.");
				return;
			}
			const next = new WorkspaceClient(disconnected.selection);
			trying = next;
			try {
				const warning = await next.check();
				if (stopped || clientRef.current !== disconnected) return next.close();
				trying = undefined;
				clientRef.current = next;
				watchConnection(next);
				if (next.authorized) restoreWorkspace(next);
				else {
					workspaceDevice.current = undefined;
					clearDrafts();
					clearWorkspaceRoute();
					report(warning?.message ?? "Sign in again to continue.");
					setGate({ page: "login", client: next });
				}
			} catch {
				next.close();
				trying = undefined;
				if (!stopped && clientRef.current === disconnected) {
					timer = window.setTimeout(retry, delay);
					delay = Math.min(delay * 2, 30000);
				}
			}
		};
		const resume = () => {
			if (!document.hidden) void retry();
		};
		timer = window.setTimeout(retry, 600);
		window.addEventListener("online", retry);
		document.addEventListener("visibilitychange", resume);
		return () => {
			stopped = true;
			clearTimeout(timer);
			trying?.close();
			window.removeEventListener("online", retry);
			document.removeEventListener("visibilitychange", resume);
		};
	}, [disconnected, restoreWorkspace, expire, clearDrafts, watchConnection]);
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
		offlineNotice: disconnected && !dismissed ? () => dismiss(true) : undefined,
		pairing,
		beginPairing,
		managePairing: () => setPairing({ kind: "management" }),
		returnToWorkspace: (firstTask: boolean) => {
			history.pushState(null, "", firstTask ? "/#channel/general" : "/");
			setPairing(undefined);
		},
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
		finishEnrollment,
		consumeCallback,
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
