import { useCallback, useLayoutEffect, useRef, useState } from "react";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type { InboxEvent } from "../../../lib/workspace/models.ts";

const preference = "rothcold.browserAlerts";
function available() {
	return window.isSecureContext && "Notification" in window;
}
function canNotify() {
	return available() && Notification.permission === "granted";
}

function showBrowserAlert(
	notices: Set<Notification>,
	id: string,
	chat: string,
) {
	const notice = new Notification("Rothcold Agent", {
		body: "You have a new message.",
		tag: `rothcold:${id}`,
	});
	notices.add(notice);
	notice.onclose = () => {
		notices.delete(notice);
	};
	notice.onclick = () => {
		if (!notices.delete(notice)) return;
		window.focus();
		document.querySelector<HTMLDialogElement>("dialog[open]")?.close();
		location.hash = chat;
		notice.close();
	};
}

function useAlertPreference(
	client: WorkspaceClient,
	report: (message: string) => void,
) {
	const devicePreference = client.selection.official
		? `${preference}:${client.deviceId}`
		: preference;
	const [enabled, setEnabled] = useState(
		() => canNotify() && localStorage.getItem(devicePreference) === "on",
	);
	const disable = useCallback(() => {
		setEnabled(false);
		localStorage.removeItem(devicePreference);
	}, [devicePreference]);
	async function togglePreference() {
		if (enabled) return disable();
		try {
			const permission = await Notification.requestPermission();
			if (client.signal.aborted) return;
			if (permission === "granted") {
				localStorage.setItem(devicePreference, "on");
				setEnabled(true);
			} else {
				report(
					"Notifications are off. To allow them, check this site's browser permissions.",
				);
			}
		} catch {
			report("Browser notifications are unavailable.");
		}
	}
	return { enabled, disable, togglePreference };
}

function useFreshReplies(enabled: boolean) {
	const known = useRef<Set<string> | null>(null);
	const fresh = useRef(new Set<string>());
	const capture = useCallback(
		(rows: InboxEvent[]) => {
			const previous = known.current;
			known.current = new Set(rows.map((entry) => entry.request));
			for (const entry of rows) {
				if (!entry.unread) fresh.current.delete(entry.request);
				else if (enabled && previous && !previous.has(entry.request))
					fresh.current.add(entry.request);
			}
		},
		[enabled],
	);
	return { fresh, capture };
}

export function useBrowserAlerts(
	client: WorkspaceClient,
	report: (message: string) => void,
) {
	const { enabled, disable, togglePreference } = useAlertPreference(
		client,
		report,
	);
	const { fresh, capture } = useFreshReplies(enabled);
	const notices = useRef(new Set<Notification>());
	useLayoutEffect(() => {
		const unread = fresh.current;
		const open = notices.current;
		const close = () => {
			unread.clear();
			for (const notice of open) {
				open.delete(notice);
				notice.close();
			}
		};
		client.signal.addEventListener("abort", close, { once: true });
		return () => {
			client.signal.removeEventListener("abort", close);
			close();
		};
	}, [client, fresh]);
	const notify = useCallback(
		(id: string, chat: string) => {
			if (
				client.signal.aborted ||
				!fresh.current.delete(id) ||
				!enabled ||
				!canNotify()
			)
				return;
			try {
				showBrowserAlert(notices.current, id, chat);
			} catch {
				disable();
				report(
					"This browser cannot show desktop notifications. Your inbox still works.",
				);
			}
		},
		[client, fresh, enabled, disable, report],
	);
	function toggle() {
		fresh.current.clear();
		return togglePreference();
	}
	return { enabled, available: available(), toggle, fresh, capture, notify };
}

export type BrowserAlerts = ReturnType<typeof useBrowserAlerts>;
