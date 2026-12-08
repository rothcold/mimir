import assert from "node:assert/strict";
import { test } from "node:test";
import { claimWorkspaceRoute, workspaceHash } from "./browser-route.ts";

function withHistory(t) {
	const location = { pathname: "/", hash: "#private-thread" };
	const history = {
		state: null,
		replaceState(state, _title, path) {
			this.state = state;
			if (path === "/") location.hash = "";
		},
	};
	for (const [name, value] of Object.entries({ location, history })) {
		const descriptor = Object.getOwnPropertyDescriptor(globalThis, name);
		Object.defineProperty(globalThis, name, { configurable: true, value });
		t.after(() => {
			if (descriptor) Object.defineProperty(globalThis, name, descriptor);
			else delete globalThis[name];
		});
	}
	return { location, history };
}

test("workspace history keeps the route on the same device and clears an older device's route", (t) => {
	const { location, history } = withHistory(t);
	assert.equal(claimWorkspaceRoute("first-device"), "private-thread");
	assert.equal(workspaceHash("first-device"), "private-thread");
	assert.equal(
		workspaceHash("second-device"),
		"",
		"new device does not render the old route",
	);
	assert.equal(claimWorkspaceRoute("second-device"), "");
	assert.equal(location.hash, "");
	history.replaceState(null, "");
	location.hash = "#settings";
	assert.equal(
		claimWorkspaceRoute("second-device"),
		"settings",
		"fresh navigation works normally",
	);
});
