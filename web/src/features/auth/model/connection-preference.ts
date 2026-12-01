import type { Selection } from "../../../lib/workspace/backend.ts";
export const connectionPreference = "rothcold.noise-selection";
export function rememberedSelection():
	| { id: string; scope: string; pin: string }
	| undefined {
	try {
		const data = JSON.parse(
			localStorage.getItem(connectionPreference) ?? "null",
		);
		if (
			data &&
			typeof data.id === "string" &&
			/^[0-9a-f]{64}$/.test(data.scope) &&
			/^[0-9a-f]{64}$/.test(data.pin)
		)
			return data;
	} catch {
		/* Public preferences may be unavailable. */
	}
}
export function rememberSelection({ backend, pin }: Selection) {
	try {
		localStorage.setItem(
			connectionPreference,
			JSON.stringify({ id: backend.id, scope: backend.scope, pin }),
		);
	} catch {
		/* The current connection still works. */
	}
}
