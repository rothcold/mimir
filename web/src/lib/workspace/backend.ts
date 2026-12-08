export type Backend = {
	id: string;
	label: string;
	path: string;
	scope: string;
};
type PairingSite = { version: 1; origin: string };
export type Selection = {
	backend: Backend;
	pin: string;
	official?: true;
	pairing?: PairingSite;
};
export async function configuredBackends(): Promise<{
	defaultBackend: string;
	backends: Backend[];
	official?: {
		version: 1;
		backend: string;
		pin: string;
		pairing?: PairingSite;
	};
}> {
	if (location.protocol !== "https:" || !isSecureContext)
		throw new Error("Open the trusted HTTPS workspace to connect.");
	const res = await fetch("/backends.json", {
		credentials: "omit",
		redirect: "error",
	});
	if (!res.ok) throw new Error("Could not load trusted backend choices.");
	return res.json();
}

export const selectionKey = ({ backend, pin, official }: Selection) =>
	`${location.origin}/${official ? "official/" : ""}${backend.scope}/${pin}`;
