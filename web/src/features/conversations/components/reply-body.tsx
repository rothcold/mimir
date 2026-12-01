import { useEffect, useRef } from "react";
import { Markdown } from "../../../components/markdown.tsx";
import { foreground } from "../../../utils/document-visibility.ts";

function replyVisible(
	el: HTMLElement,
	root: Element,
	chat: string,
	obscured: boolean,
) {
	if (obscured || !foreground() || location.hash.slice(1) !== chat)
		return false;
	const box = el.getBoundingClientRect();
	const pane = root.getBoundingClientRect();
	return (
		Math.min(box.bottom, pane.bottom, innerHeight) >
		Math.max(box.top, pane.top, 0)
	);
}

export function ReplyBody({
	text,
	id,
	chat,
	read,
	alert,
	obscured,
	onRead,
	notify,
}: {
	text: string;
	id: string;
	chat: string;
	read: boolean;
	alert: boolean;
	obscured: boolean;
	onRead: (id: string, chat: string) => Promise<boolean>;
	notify: (id: string, chat: string) => void;
}) {
	const body = useRef<HTMLDivElement>(null);
	useEffect(() => {
		const el = body.current;
		const root = el?.closest("#turns");
		if (read || !el || !root) return;
		let timer: number;
		let active = true;
		let sending = false;
		const visible = () => replyVisible(el, root, chat, obscured);
		async function recordVisibleReply() {
			if (!active || !visible()) return;
			sending = true;
			if (!(await onRead(id, chat)) && active) {
				sending = false;
				timer = window.setTimeout(check, 4000);
			}
		}
		function check() {
			clearTimeout(timer);
			if (!active || sending) return;
			if (!visible()) {
				if (alert) notify(id, chat);
				return;
			}
			timer = window.setTimeout(recordVisibleReply, 600);
		}
		const observer = new IntersectionObserver(check, { root });
		observer.observe(el);
		window.addEventListener("focus", check);
		window.addEventListener("blur", check);
		document.addEventListener("visibilitychange", check);
		return () => {
			active = false;
			clearTimeout(timer);
			observer.disconnect();
			window.removeEventListener("focus", check);
			window.removeEventListener("blur", check);
			document.removeEventListener("visibilitychange", check);
		};
	}, [id, chat, read, alert, obscured, onRead, notify]);
	return (
		<div ref={body}>
			<Markdown text={text} />
		</div>
	);
}
