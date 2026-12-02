import assert from "node:assert/strict";
import { test } from "node:test";
import { redirectToGitHub, takeGitHubCallback } from "./github-callback.ts";

const origin = "https://example.test";
const scope = "fixture-official-pin";
const nonce = Array(32).fill(7);
const state = "synthetic-state";
const code = "synthetic-code";
const issuer = encodeURIComponent("https://github.com/login/oauth");
const authorize = `https://github.com/login/oauth/authorize?redirect_uri=${encodeURIComponent(`${origin}/`)}&state=${state}`;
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

test("GitHub root callback is scrubbed, correlated and consumed only once", (t) => {
	const { location, history, data } = browser(t);
	redirectToGitHub(scope, nonce, authorize, expires());
	assert.deepEqual(location.assign.mock.calls[0].arguments, [authorize]);
	assert.deepEqual(Object.keys(JSON.parse([...data.values()][0])).sort(), [
		"expires",
		"nonce",
		"scope",
		"state",
	]);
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

test("GitHub root callback accepts the exact optional issuer without returning it for exchange", (t) => {
	const { location, history, data } = browser(t);
	redirectToGitHub(scope, nonce, authorize, expires());
	location.search = `?code=${code}&state=${state}&iss=${issuer}`;
	assert.deepEqual(takeGitHubCallback(), { scope, nonce, state, code });
	assert.deepEqual(history.replaceState.mock.calls[0].arguments, [
		null,
		"",
		"/",
	]);
	assert.equal(data.size, 0);
});

test("GitHub root callback scrubs and consumes intents with invalid or duplicate issuers", (t) => {
	const { location, history, data } = browser(t);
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

test("only GitHub's exact HTTPS authorization page and this site's exact root redirect", (t) => {
	const { location, data } = browser(t);
	for (const url of [
		authorize.replace("github.com", "github.com.evil.test"),
		authorize.replace("https://github.com", "http://github.com"),
		authorize.replace("/oauth/authorize", "/oauth/access_token"),
		authorize.replace("example.test%2F", "example.test%2Fcallback"),
		`${authorize}&redirect_uri=${encodeURIComponent(`${origin}/`)}`,
		`${authorize}&state=duplicate`,
		`${authorize}#fragment`,
	])
		assert.throws(() => redirectToGitHub(scope, nonce, url, expires()));
	assert.equal(location.assign.mock.callCount(), 0);
	assert.equal(data.size, 0);
});
