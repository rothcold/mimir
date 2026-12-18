import assert from "node:assert/strict";
import test from "node:test";
import { checkPublicKey } from "./public-key.ts";

const ed25519 =
	"ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA synthetic@example.invalid";

test("a single public key line is accepted and trimmed", () => {
	assert.deepEqual(checkPublicKey(`  ${ed25519}\n`), {
		ok: true,
		key: ed25519,
	});
	for (const type of [
		"sk-ssh-ed25519@openssh.com",
		"ecdsa-sha2-nistp256",
		"ssh-rsa",
	])
		assert.equal(checkPublicKey(`${type} AAAAB3Nza==`).ok, true);
});

test("private key material is rejected before it is sent", () => {
	const inputs = [
		"-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQ\n-----END OPENSSH PRIVATE KEY-----\n",
		"-----BEGIN RSA PRIVATE KEY-----\nMIIEow\n-----END RSA PRIVATE KEY-----",
		"-----BEGIN EC PRIVATE KEY-----",
		"openssh-key-v1",
		// The base64 body alone, pasted without its armor lines.
		"b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW",
		`${ed25519}\n-----BEGIN OPENSSH PRIVATE KEY-----`,
	];
	for (const input of inputs) {
		const result = checkPublicKey(input);
		assert.equal(result.ok, false);
		assert.equal(result.private, true);
		assert.match(result.error, /private key/);
	}
});

test("other input is refused with guidance", () => {
	assert.equal(checkPublicKey("").ok, false);
	assert.equal(checkPublicKey("ssh-dss AAAAB3Nza").ok, false);
	assert.equal(checkPublicKey("ssh-ed25519").ok, false);
	assert.equal(checkPublicKey("ssh-ed25519 not*base64").ok, false);
	assert.match(
		checkPublicKey(`${ed25519}\n${ed25519}`).error,
		/one public key at a time/,
	);
});
