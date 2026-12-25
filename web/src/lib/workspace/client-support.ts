import type { Attachment } from "../noise/noise-link.ts";
import type { Archived, Page } from "./client-commands.ts";
import type { Chat } from "./models.ts";

export class LocalFileError extends Error {}
export const lost = () =>
	new Error("The secure connection closed. Reconnect before continuing.");

export const flag = (value: boolean) => (value ? (1 as const) : (0 as const));

export async function pages<T>(
	load: (after: string | null) => Promise<Page<T>>,
): Promise<T[]> {
	const items: T[] = [];
	const seen = new Set<string>();
	let after: string | null = null;
	do {
		const page = await load(after);
		items.push(...page.items);
		after = page.next;
		if (after !== null) {
			if (seen.has(after)) throw new Error("Invalid Noise page cursor.");
			seen.add(after);
		}
	} while (after !== null);
	return items;
}

export async function threadPages(
	load: (after: string | null) => Promise<Page<Archived<Chat>>>,
): Promise<Chat[]> {
	// Cursors follow immutable creation order, not the mutable 64-bit activity sequence.
	const chats = await pages(load);
	return chats
		.sort((a, b) =>
			Number(BigInt(b.activity_seq ?? 0) - BigInt(a.activity_seq ?? 0)),
		)
		.map((chat) => ({ ...chat, archived: flag(chat.archived) }));
}

export const MiB = 1024 * 1024;
export const mimeByKind = {
	image: new Set(["image/png", "image/jpeg", "image/gif", "image/webp"]),
	video: new Set(["video/mp4", "video/quicktime", "video/webm", "video/ogg"]),
	audio: new Set([
		"audio/mpeg",
		"audio/wav",
		"audio/flac",
		"audio/ogg",
		"audio/mp4",
		"audio/aac",
		"audio/webm",
	]),
	file: new Set<string>(),
} satisfies Record<Attachment["kind"], Set<string>>;
