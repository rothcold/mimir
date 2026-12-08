import assert from "node:assert/strict";
import test from "node:test";
import { pending } from "./pending.ts";

test("keep polling until a reply is recorded", () => {
	for (const state of ["queued", "reserved", "accepted", "unknown", "answered"])
		assert.equal(pending([{ state }]), state !== "answered");
	assert.equal(pending([{ state: "released" }]), false);
	assert.equal(pending([{ state: "released" }, { state: "queued" }]), true);
});
