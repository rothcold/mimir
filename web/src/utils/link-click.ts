import type { MouseEvent } from "react";

export function isPlainLinkClick(event: MouseEvent<HTMLAnchorElement>) {
	return !event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey;
}
