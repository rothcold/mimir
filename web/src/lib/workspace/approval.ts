export type Choice = "once" | "session" | "deny";
export function approvalChoice(text: string): Choice | undefined {
	if (text === "/approve" || text === "/approve once") return "once";
	if (text === "/approve session") return "session";
	if (text === "/deny") return "deny";
}

export function isApprovalDraft(text: string) {
	const command = text.trimStart().split(/[@\s]/, 1)[0].toLowerCase();
	return command === "/approve" || command === "/deny";
}
