import type { Draft, Turn } from "../../../lib/workspace/models.ts";
export function requestFor(
	text: string,
	previous: Draft | null,
	attachments = previous?.attachments ?? [],
): Draft {
	if (
		previous?.text === text &&
		(previous.attachments?.length ?? 0) === attachments.length &&
		attachments.every((id, index) => previous.attachments?.[index] === id)
	)
		return previous;
	const draft: Draft = { id: crypto.randomUUID(), text };
	if (attachments.length) draft.attachments = attachments;
	return draft;
}
export function replyDraft(
	text: string,
	previous: Draft | null,
	turns: Turn[],
): Draft {
	const draft = requestFor(text, previous);
	if (!text.trimStart().startsWith("/")) return draft;
	// Pin the prompt when the slash draft starts, not when Send eventually runs.
	if (previous?.text.trimStart().startsWith("/"))
		return { ...draft, approval: previous.approval };
	const cards = turns.flatMap((turn) =>
		turn.updates.filter((update) => update.choices?.length),
	);
	return { ...draft, approval: cards.length === 1 ? cards[0].id : undefined };
}
