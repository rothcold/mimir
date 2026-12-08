import type { Turn } from "../../../lib/workspace/models.ts";
export function pending(turns: Turn[]): boolean {
	return turns.some((t) => t.state !== "answered" && t.state !== "released");
}
