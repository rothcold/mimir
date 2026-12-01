export type Report = (message: string) => void;
export function failure(e: unknown) {
	return e instanceof Error ? e.message : "Request failed.";
}
