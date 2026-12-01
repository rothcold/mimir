import { useEffect } from "react";
import { foreground } from "../../../utils/document-visibility.ts";
import type { BrowserAlerts } from "./use-browser-alerts.ts";
import type { InboxState } from "./use-workspace-inbox.ts";
export function useBackgroundAlerts(
	events: InboxState["events"],
	selected: string,
	obscured: boolean,
	notify: BrowserAlerts["notify"],
) {
	// For the open conversation, let its rendered reply decide whether it is in view.
	useEffect(() => {
		for (const e of events ?? []) {
			if (e.unread && (e.chat !== selected || obscured || !foreground()))
				notify(e.request, e.chat);
		}
	}, [events, selected, obscured, notify]);
}
