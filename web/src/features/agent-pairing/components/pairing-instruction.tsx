import { useEffect, useRef, useState } from "react";

export function PairingInstruction({ origin }: { origin: string }) {
	const sentence = `Connect me to Rothcold so I can send you tasks from my workspace. Read the official setup guide at ${origin}/connect.md, then send me the authorization link.`;
	const text = useRef<HTMLSpanElement>(null);
	const reset = useRef<number>(undefined);
	const [notice, setNotice] = useState("");
	useEffect(() => () => window.clearTimeout(reset.current), []);
	async function copy(pointerClick: boolean) {
		const selection = window.getSelection();
		const content = text.current;
		if (
			!content ||
			(pointerClick &&
				selection &&
				!selection.isCollapsed &&
				content.contains(selection.anchorNode))
		)
			return;
		let copied = false;
		try {
			await navigator.clipboard.writeText(sentence);
			copied = true;
		} catch {
			// Keep the original text selected when browser clipboard access is unavailable.
			if (selection && content.isConnected) {
				const range = document.createRange();
				range.selectNodeContents(content);
				selection.removeAllRanges();
				selection.addRange(range);
			}
		}
		window.clearTimeout(reset.current);
		setNotice(
			copied
				? "Connection instructions copied."
				: "Clipboard unavailable. Copy the selected instructions manually.",
		);
		reset.current = window.setTimeout(() => setNotice(""), 3500);
	}
	return (
		<>
			<button
				type="button"
				className="quiet pairing-instruction"
				aria-label={`Copy connection instructions: ${sentence}`}
				title={notice || "Copy connection instructions"}
				onClick={(event) => void copy(event.detail > 0)}
			>
				<span ref={text}>{sentence}</span>
			</button>
			<span className="sr-only" role="status">
				{notice}
			</span>
		</>
	);
}
