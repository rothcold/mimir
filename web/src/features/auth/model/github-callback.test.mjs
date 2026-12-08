import assert from "node:assert/strict";
import { test } from "node:test";
import { takeAgentPairingRoute } from "../../../lib/workspace/agent-pairing-route.ts";
import { redirectToGitHub, takeGitHubCallback } from "./github-callback.ts";

const origin = "https://example.test";
const scope = "fixture-official-pin";
const nonce = Array(32).fill(7);
const state = "synthetic-state";
const code = "synthetic-code";
const issuer = encodeURIComponent("https://github.com/login/oauth");
const callbackPath = "/auth/callback";
const authorizeAt = (path) =>
	`https://github.com/login/oauth/authorize?redirect_uri=${encodeURIComponent(`${origin}${path}`)}&state=${state}`;
const authorize = authorizeAt(callbackPath);
const expires = () => Math.ceil(Date.now() / 1000) + 60;

function browser(t) {
	const data = new Map();
	const location = {
		origin,
		pathname: "/",
		search: "",
		hash: "",
		assign: t.mock.fn(),
	};
	const history = { replaceState: t.mock.fn() };
	const mocks = {
		location,
		history,
		sessionStorage: {
			getItem: (key) => data.get(key),
			setItem: (key, value) => data.set(key, value),
			removeItem: (key) => data.delete(key),
		},
	};
	const original = Object.fromEntries(
		Object.keys(mocks).map((key) => [
			key,
			Object.getOwnPropertyDescriptor(globalThis, key),
		]),
	);
	for (const [key, value] of Object.entries(mocks))
		Object.defineProperty(globalThis, key, { configurable: true, value });
	t.after(() => {
		for (const [key, descriptor] of Object.entries(original)) {
			if (descriptor) Object.defineProperty(globalThis, key, descriptor);
			else delete globalThis[key];
		}
	});
	return { location, history, data };
}

test("GitHub dedicated callback is scrubbed, correlated and consumed only once", (t) => {
	const { location, history, data } = browser(t);
	redirectToGitHub(scope, nonce, authorize, expires());
	assert.deepEqual(location.assign.mock.calls[0].arguments, [authorize]);
	assert.deepEqual(Object.keys(JSON.parse([...data.values()][0])).sort(), [
		"expires",
		"nonce",
		"path",
		"scope",
		"state",
	]);
	location.pathname = callbackPath;
	location.search = `?code=${code}&state=${state}`;
	assert.deepEqual(takeGitHubCallback(), { scope, nonce, state, code });
	assert.deepEqual(history.replaceState.mock.calls[0].arguments, [
		null,
		"",
		"/",
	]);
	assert.equal(data.size, 0);
	assert.deepEqual(takeGitHubCallback(), { cancelled: true });
});

test("a pre-upgrade tab accepts the exact optional issuer on the legacy root only", (t) => {
	const { location, history, data } = browser(t);
	redirectToGitHub(scope, nonce, authorizeAt("/"), expires());
	const [key] = [...data.keys()];
	data.set(key, JSON.stringify({ scope, nonce, state, expires: expires() }));
	location.search = `?code=${code}&state=${state}&iss=${issuer}`;
	assert.deepEqual(takeGitHubCallback(), { scope, nonce, state, code });
	assert.deepEqual(history.replaceState.mock.calls[0].arguments, [
		null,
		"",
		"/",
	]);
	assert.equal(data.size, 0);
});

test("GitHub callback scrubs and consumes intents with invalid or duplicate issuers", (t) => {
	const { location, history, data } = browser(t);
	location.pathname = callbackPath;
	const badIssuers = [
		"iss=",
		"iss=https://other.example.test/login/oauth",
		"iss=https://GitHub.com/login/oauth",
		`iss=${issuer}%2F`,
		`iss=${issuer}%3Fextra`,
		`iss=${issuer}&%69ss=${issuer}`,
	];
	for (const query of badIssuers) {
		redirectToGitHub(scope, nonce, authorize, expires());
		location.search = `?code=${code}&state=${state}&${query}`;
		assert.deepEqual(takeGitHubCallback(), { cancelled: true });
		assert.equal(data.size, 0);
	}
	assert.equal(history.replaceState.mock.callCount(), badIssuers.length);
	for (const call of history.replaceState.mock.calls)
		assert.deepEqual(call.arguments, [null, "", "/"]);
});

test("GitHub pending state rejects wrong, ambiguous, expired and denied callbacks", (t) => {
	const { location, history, data } = browser(t);
	location.pathname = callbackPath;
	for (const search of [
		`?code=${code}&state=wrong&iss=${issuer}`,
		`?code=${code}&state=&iss=${issuer}`,
		`?code=&state=${state}&iss=${issuer}`,
		`?code=${code}&state=${state}&state=${state}`,
		`?code=${code}&code=duplicate&state=${state}`,
		`?error=access_denied&error_description=do-not-print&state=${state}&iss=${issuer}`,
	]) {
		redirectToGitHub(scope, nonce, authorize, expires());
		location.search = search;
		assert.deepEqual(takeGitHubCallback(), { cancelled: true });
		assert.equal(data.size, 0);
	}
	redirectToGitHub(scope, nonce, authorize, expires());
	const [key, value] = [...data.entries()][0];
	data.set(key, JSON.stringify({ ...JSON.parse(value), expires: 1 }));
	location.search = `?code=${code}&state=${state}`;
	assert.deepEqual(takeGitHubCallback(), { cancelled: true });
	assert.equal(history.replaceState.mock.callCount(), 7);
});

test("returning without a callback abandons the pending GitHub intent", (t) => {
	const { location, history, data } = browser(t);
	redirectToGitHub(scope, nonce, authorize, expires());
	assert.equal(takeGitHubCallback(), undefined);
	assert.equal(data.size, 0);
	assert.equal(history.replaceState.mock.callCount(), 0);
	location.search = `?code=${code}&state=${state}`;
	assert.deepEqual(takeGitHubCallback(), { cancelled: true });
});

test("GitHub does not exchange a code on the other callback path or with a fragment", (t) => {
	const { location, history, data } = browser(t);
	location.search = `?code=${code}&state=${state}`;
	for (const [expected, actual, hash] of [
		[callbackPath, "/", ""],
		["/", callbackPath, ""],
		[callbackPath, callbackPath, "#fragment"],
	]) {
		redirectToGitHub(scope, nonce, authorizeAt(expected), expires());
		if (expected === "/") {
			const [key] = [...data.keys()];
			data.set(
				key,
				JSON.stringify({ scope, nonce, state, expires: expires() }),
			);
		}
		location.pathname = actual;
		location.hash = hash;
		assert.deepEqual(takeGitHubCallback(), { cancelled: true });
		assert.equal(data.size, 0);
	}
	assert.equal(history.replaceState.mock.callCount(), 3);
});

test("opening the dedicated callback without a query cancels without restoring a session", (t) => {
	const { location, history, data } = browser(t);
	redirectToGitHub(scope, nonce, authorize, expires());
	location.pathname = callbackPath;
	assert.deepEqual(takeGitHubCallback(), { cancelled: true });
	assert.deepEqual(history.replaceState.mock.calls[0].arguments, [
		null,
		"",
		"/",
	]);
	assert.equal(data.size, 0);
	location.pathname = "/";
	assert.equal(takeGitHubCallback(), undefined);
});

test("pairing fragments are scrubbed and only a correlated GitHub callback resumes the intent", (t) => {
	const { location, history, data } = browser(t);
	location.pathname = "/connect";
	location.hash = "#pair=ABCD-2345";
	const pairing = takeAgentPairingRoute();
	assert.equal(pairing.code, "ABCD-2345");
	assert.deepEqual(history.replaceState.mock.calls[0].arguments, [
		null,
		"",
		"/connect",
	]);
	assert.equal(data.size, 0, "direct visits must not save the code");

	redirectToGitHub(scope, nonce, authorize, expires(), pairing);
	location.pathname = callbackPath;
	location.search = `?code=${code}&state=${state}`;
	location.hash = "";
	assert.deepEqual(takeGitHubCallback(), {
		scope,
		nonce,
		code,
		state,
		pairing,
	});
	assert.equal(data.size, 0);
	assert.deepEqual(takeGitHubCallback(), { cancelled: true });

	redirectToGitHub(scope, nonce, authorize, expires(), pairing);
	location.search = `?code=${code}&state=other`;
	assert.deepEqual(takeGitHubCallback(), { cancelled: true });
	assert.equal(data.size, 0);
});

test("pairing ignores other paths and rejects malformed or expired intents", (t) => {
	const { location } = browser(t);
	location.pathname = "/connect/";
	location.hash = "#pair=ABCD-2345";
	assert.equal(takeAgentPairingRoute(), undefined);
	location.pathname = "/connect";
	location.hash = "#pair=ABCD-2345&another=1";
	assert.deepEqual(takeAgentPairingRoute(), { kind: "invalid" });
	const pairing = { kind: "request", code: "ABCD-2345", expires: 0 };
	redirectToGitHub(scope, nonce, authorize, expires(), pairing);
	location.pathname = callbackPath;
	location.search = `?code=${code}&state=${state}`;
	location.hash = "";
	assert.deepEqual(takeGitHubCallback(), {
		scope,
		nonce,
		code,
		state,
		pairing: { kind: "invalid" },
	});
});

test("only GitHub's exact HTTPS authorization page and this site's two exact redirect URIs", (t) => {
	const { location, data } = browser(t);
	for (const url of [
		authorize.replace("github.com", "github.com.evil.test"),
		authorize.replace("https://github.com", "http://github.com"),
		authorize.replace("/oauth/authorize", "/oauth/access_token"),
		authorizeAt("/callback"),
		authorizeAt("/auth/callback/"),
		authorizeAt("/auth/%63allback"),
		authorizeAt("/auth/other/../callback"),
		authorizeAt("/auth/callback?"),
		authorizeAt("/auth/callback#fragment"),
		authorize.replace("example.test", "other.example.test"),
		`${authorize}&redirect_uri=${encodeURIComponent(`${origin}/`)}`,
		`${authorize}&state=duplicate`,
		`${authorize}#fragment`,
	])
		assert.throws(() => redirectToGitHub(scope, nonce, url, expires()));
	assert.equal(location.assign.mock.callCount(), 0);
	assert.equal(data.size, 0);
});
