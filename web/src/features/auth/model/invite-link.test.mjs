import assert from "node:assert/strict";
import { test } from "node:test";
import { normalizeInvite } from "./invite-link.ts";

test("invite codes accept typed spacing and case but no other shapes", () => {
	assert.equal(normalizeInvite("abcd-efgh-jkmn"), "ABCD-EFGH-JKMN");
	assert.equal(normalizeInvite(" ABCDEFGHJKMN "), "ABCDEFGHJKMN");
	for (const value of [
		"",
		"ABCD-EFGH",
		"ABCD-EFGH-JKMN-PQRS",
		"ABCD_EFGH_JKMN",
		"ABCD-EFGH-JKM!",
		"ABCD--EFGH-JKMN",
	])
		assert.equal(normalizeInvite(value), undefined, value);
});
