// D8: user keys accept these types; the server checks RSA size and duplicates.
const userKeyTypes = [
	"ssh-ed25519",
	"sk-ssh-ed25519@openssh.com",
	"ecdsa-sha2-nistp256",
	"ssh-rsa",
];
// "openssh-key-v1" as it appears inside the base64 body of an OpenSSH private key.
const privateMarkers = ["PRIVATE KEY", "openssh-key-v1", "b3BlbnNzaC1rZXktdjE"];
export const maxPublicKeyFile = 16 * 1024;

export type PublicKeyCheck =
	| { ok: true; key: string }
	| { ok: false; error: string; private?: true };

/** Checks pasted or file input before it is sent. Private key material never leaves the browser. */
export function checkPublicKey(input: string): PublicKeyCheck {
	if (privateMarkers.some((marker) => input.includes(marker)))
		return {
			ok: false,
			private: true,
			error: "This is a private key. Upload only the .pub public key.",
		};
	const lines = input
		.split(/\r?\n/)
		.map((line) => line.trim())
		.filter(Boolean);
	if (lines.length === 0)
		return { ok: false, error: "Paste a public key or choose a .pub file." };
	if (lines.length > 1)
		return { ok: false, error: "Add one public key at a time." };
	const [key] = lines;
	const [type, body] = key.split(/\s+/);
	if (!userKeyTypes.includes(type) || !body || !/^[A-Za-z0-9+/]+=*$/.test(body))
		return {
			ok: false,
			error:
				"Use an ssh-ed25519, sk-ssh-ed25519@openssh.com, ecdsa-sha2-nistp256 or ssh-rsa (3072 bits or more) public key.",
		};
	return { ok: true, key };
}
