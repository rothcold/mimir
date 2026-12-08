import {
	type AgentPairingRoute,
	callbackPairingRoute,
} from "../../../lib/workspace/agent-pairing-route.ts";

const pendingKey = "rothcold.github-onboarding";
const githubIssuer = "https://github.com/login/oauth";
const githubCallbackPath = "/auth/callback";

export type GitHubCallback =
	| {
			scope: string;
			nonce: number[];
			state: string;
			code: string;
			pairing?: AgentPairingRoute;
	  }
	| { cancelled: true; scope?: string; pairing?: AgentPairingRoute };

export function discardPendingGitHubIntent() {
	try {
		sessionStorage.removeItem(pendingKey);
	} catch {
		/* An unavailable intent cannot be completed. */
	}
}

export function takeGitHubCallback(): GitHubCallback | undefined {
	const { pathname, search, hash } = location;
	const params = new URLSearchParams(search);
	if (
		pathname !== githubCallbackPath &&
		!(
			pathname === "/" &&
			["code", "state", "error"].some((key) => params.has(key))
		)
	) {
		discardPendingGitHubIntent();
		return;
	}
	// Do not leave a callback code in the address bar, on refresh or in history.
	history.replaceState(null, "", "/");
	try {
		const raw = sessionStorage.getItem(pendingKey);
		sessionStorage.removeItem(pendingKey);
		const pending = JSON.parse(raw ?? "null");
		const [state, extraState] = params.getAll("state");
		const [code, extraCode] = params.getAll("code");
		const [issuer, extraIssuer] = params.getAll("iss");
		if (
			(issuer === undefined || issuer === githubIssuer) &&
			extraIssuer === undefined &&
			!hash &&
			pending &&
			// Records created by the old Web client are valid only at the old callback path.
			pathname === (pending.path === undefined ? "/" : pending.path) &&
			typeof pending.scope === "string" &&
			Array.isArray(pending.nonce) &&
			pending.nonce.length === 32 &&
			pending.nonce.every(
				(byte: number) => Number.isInteger(byte) && byte >= 0 && byte <= 255,
			) &&
			Number.isSafeInteger(pending.expires) &&
			pending.expires > Date.now() / 1000 &&
			state &&
			state === pending.state &&
			extraState === undefined
		) {
			const pairing = callbackPairingRoute(pending.pairing);
			if (
				extraCode === undefined &&
				code &&
				code.length <= 512 &&
				!params.has("error")
			)
				return {
					scope: pending.scope,
					nonce: pending.nonce,
					state,
					code,
					...(pairing && { pairing }),
				};
			if (pairing && params.has("error") && code === undefined)
				return { cancelled: true, scope: pending.scope, pairing };
		}
	} catch {
		/* A missing or unavailable login attempt cannot be completed. */
	}
	return { cancelled: true };
}

export function githubNonce() {
	return Array.from(crypto.getRandomValues(new Uint8Array(32)));
}

export function redirectToGitHub(
	scope: string,
	nonce: number[],
	url: string,
	expires: number,
	pairing?: AgentPairingRoute,
) {
	const target = URL.parse(url);
	const state = target?.searchParams.get("state");
	const redirect = target?.searchParams.get("redirect_uri");
	const path = [githubCallbackPath, "/"].find(
		(candidate) => redirect === `${location.origin}${candidate}`,
	);
	if (
		target?.origin !== "https://github.com" ||
		target.pathname !== "/login/oauth/authorize" ||
		target.username ||
		target.password ||
		target.hash ||
		target.searchParams.getAll("redirect_uri").length !== 1 ||
		!path ||
		target.searchParams.getAll("state").length !== 1 ||
		!state ||
		!Number.isSafeInteger(expires) ||
		expires <= Date.now() / 1000
	)
		throw new Error(
			"GitHub sign-in is not configured for this workspace address.",
		);
	// Only a short-lived correlation record crosses the provider navigation, not a code or proof.
	sessionStorage.setItem(
		pendingKey,
		JSON.stringify({ scope, nonce, state, expires, path, pairing }),
	);
	location.assign(target.href);
}
