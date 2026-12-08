const messageTimeFormatter = new Intl.DateTimeFormat(undefined, {
	dateStyle: "medium",
	timeStyle: "short",
});

export function formatMessageTime(
	seconds?: number,
	formatter = messageTimeFormatter,
) {
	if (seconds === undefined || !Number.isSafeInteger(seconds)) return;
	const instant = new Date(seconds * 1000);
	if (!Number.isFinite(instant.getTime())) return;
	return { iso: instant.toISOString(), label: formatter.format(instant) };
}
