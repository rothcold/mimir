const pendingKey = "rothcold.invite";
const linkPrefix = "#invite=";

/** Typed or linked invite: 12 characters, optional dashes after each group of four. */
export function normalizeInvite(value: string) {
	const code = value.trim().toUpperCase();
	return /^[0-9A-Z]{4}-?[0-9A-Z]{4}-?[0-9A-Z]{4}$/.test(code)
		? code
		: undefined;
}

/**
 * Read `/#invite=CODE` before the workspace router sees the fragment. The code is kept for this
 * tab only, so it survives a GitHub sign-in redirect.
 */
export function takeInviteLink() {
	const { pathname, search, hash } = location;
	if (pathname !== "/" || search || !hash.startsWith(linkPrefix)) return;
	history.replaceState(null, "", "/");
	let code: string | undefined;
	try {
		code = normalizeInvite(decodeURIComponent(hash.slice(linkPrefix.length)));
	} catch {
		return;
	}
	if (!code) return;
	try {
		sessionStorage.setItem(pendingKey, code);
	} catch {
		/* The invite can still be typed. */
	}
}

export function pendingInvite() {
	try {
		return sessionStorage.getItem(pendingKey) ?? "";
	} catch {
		return "";
	}
}

export function clearPendingInvite() {
	try {
		sessionStorage.removeItem(pendingKey);
	} catch {
		/* Nothing to clear. */
	}
}
