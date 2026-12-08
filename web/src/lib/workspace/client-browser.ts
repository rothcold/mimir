import type { BrowserDevice } from "../noise/noise-device.ts";
import type { NoiseLink } from "../noise/noise-link.ts";

export async function createBrowserDevice() {
	const keys = await crypto.subtle.generateKey(
		{ name: "ECDSA", namedCurve: "P-256" },
		false,
		["sign", "verify"],
	);
	const publicKey = new Uint8Array(
		await crypto.subtle.exportKey("raw", keys.publicKey),
	);
	if (
		publicKey.length !== 65 ||
		publicKey[0] !== 4 ||
		keys.privateKey.extractable
	)
		throw new Error("Could not create a non-extractable browser device key.");
	return { publicKey: Array.from(publicKey), privateKey: keys.privateKey };
}

export async function browserProof(
	link: NoiseLink,
	device: Omit<BrowserDevice, "id">,
	id = "",
) {
	const signature = new Uint8Array(
		await crypto.subtle.sign(
			{ name: "ECDSA", hash: "SHA-256" },
			device.privateKey,
			link.proof(id === "", device.publicKey, id),
		),
	);
	if (signature.length !== 64)
		throw new Error("Unexpected browser device proof format.");
	return { public_key: device.publicKey, signature: Array.from(signature) };
}
