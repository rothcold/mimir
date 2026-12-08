import assert from "node:assert/strict";
import { test } from "node:test";
import { githubUsernameCorrection } from "./github-username-error.ts";

test("GitHub username retry requires the exact verified username errors", () => {
	assert.match(
		githubUsernameCorrection("conflict", "Hosted username already exists"),
		/taken/,
	);
	assert.match(
		githubUsernameCorrection("invalid", "A valid username is required"),
		/valid workspace username/,
	);
	assert.match(
		githubUsernameCorrection("invalid", "Usernames cannot contain @"),
		/cannot contain @/,
	);
	for (const [code, message] of [
		["conflict", "GitHub identity already registered; start sign-in again"],
		["conflict", "Device key already registered"],
		["invalid", "Invalid browser device proof"],
		["storage", "Workspace unavailable"],
		["unauthorized", "Unauthorized"],
		["invalid", "Hosted username already exists"],
	])
		assert.equal(githubUsernameCorrection(code, message), undefined);
});
