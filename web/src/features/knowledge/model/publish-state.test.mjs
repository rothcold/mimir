import assert from "node:assert/strict";
import test from "node:test";
import {
	editorReducer,
	openEditor,
	publishLabel,
	saveRequestId,
} from "./publish-state.ts";

const base = "1111111111111111111111111111111111111111";
const pending = (text, id = "request-1") => ({
	library: "library",
	base,
	edits: [{ op: "write", path: "a.md", text }],
	request: { request: id, library: "library", base, changes: [] },
});
const run = (state, ...events) => events.reduce(editorReducer, state);

test("an opened file is published at its commit; an edit makes it unpublished", () => {
	const opened = openEditor(base, "old\n");
	assert.deepEqual(opened.status, { kind: "published", commit: base });
	const edited = run(opened, { type: "edit", text: "new\n" });
	assert.equal(publishLabel(edited.status), "unpublished");
	const reverted = run(edited, { type: "edit", text: "old\n" });
	assert.deepEqual(reverted.status, { kind: "published", commit: base });
});

test("a receipt locks the draft until the merged text at that commit is read", () => {
	const reading = run(
		openEditor(base, "old\n"),
		{ type: "edit", text: "new\n" },
		{ type: "save", pending: pending("new\n") },
		{ type: "saved", commit: "2222222" },
	);
	assert.equal(reading.base, base);
	assert.equal(reading.pending, undefined);
	assert.equal(run(reading, { type: "edit", text: "other" }), reading);
	const merged = "new\npeer edit\n";
	const read = { type: "readback", commit: "2222222", text: merged };
	assert.equal(run(reading, { ...read, commit: "3333333" }), reading);
	assert.deepEqual(run(reading, read), openEditor("2222222", merged));
});

test("a lost receipt keeps the identical request for retry", () => {
	const saving = run(
		openEditor(base, "old\n"),
		{ type: "edit", text: "new\n" },
		{ type: "save", pending: pending("new\n") },
		{ type: "lost" },
	);
	assert.equal(saving.status.kind, "unconfirmed");
	assert.equal(publishLabel(saving.status), "unpublished");
	assert.equal(saving.pending.request.request, "request-1");
	// Reopening after a reconnect restores the unconfirmed request.
	const reopened = openEditor(base, "old\n", saving.pending);
	assert.equal(reopened.status.kind, "unconfirmed");
	const input = { library: "library", base, edits: pending("new\n").edits };
	assert.equal(saveRequestId(input, saving.pending), "request-1");
	assert.equal(
		saveRequestId(
			{ ...input, edits: pending("newer\n").edits },
			saving.pending,
			() => "request-2",
		),
		"request-2",
	);
	// Editing after the loss drops the old request: the next save is a new change.
	assert.equal(
		run(saving, { type: "edit", text: "newer\n" }).pending,
		undefined,
	);
});

test("a stale base and a conflicting merge never publish", () => {
	const edited = run(
		openEditor(base, "old\n"),
		{ type: "edit", text: "new\n" },
		{ type: "save", pending: pending("new\n") },
	);
	const stale = run(edited, { type: "conflict", message: "changed" });
	assert.equal(stale.status.kind, "stale");
	assert.equal(stale.base, base);
	assert.equal(stale.text, "new\n");
	const conflicted = run(edited, {
		type: "needs_resolution",
		pending: "pending-1",
	});
	assert.deepEqual(conflicted.status, {
		kind: "needs_resolution",
		pending: "pending-1",
	});
	assert.equal(publishLabel(conflicted.status), "needs_resolution");
	assert.equal(conflicted.base, base);
	assert.equal(conflicted.text, "new\n");
});

test("edits are ignored while a save is in flight", () => {
	const saving = run(
		openEditor(base, "old\n"),
		{ type: "edit", text: "new\n" },
		{ type: "save", pending: pending("new\n") },
	);
	assert.equal(run(saving, { type: "edit", text: "other" }), saving);
});
