import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const server = fileURLToPath(new URL("../server.mjs", import.meta.url));
const testInput = "synthetic-config-value";

function assertStartupError(config, origin, expected) {
	const dir = mkdtempSync(join(tmpdir(), "rothcold-web-config-"));
	try {
		const path = join(dir, "web.json");
		writeFileSync(path, config);
		const result = spawnSync(process.execPath, [server], {
			encoding: "utf8",
			timeout: 5000,
			env: {
				ROTHCOLD_WEB_CONFIG: path,
				ROTHCOLD_WEB_ORIGIN: origin,
			},
		});
		assert.ifError(result.error);
		assert.equal(result.status, 1);
		assert.match(result.stderr, expected);
		assert.equal(result.stderr.includes(testInput), false);
	} finally {
		rmSync(dir, { recursive: true, force: true });
	}
}

test("startup reports malformed Web configuration JSON without echoing it", () => {
	assertStartupError(
		testInput,
		"https://127.0.0.1:8765",
		/^Error: Invalid Web configuration JSON$/m,
	);
});

test("startup reports a malformed public origin without echoing it", () => {
	assertStartupError(
		"{}",
		testInput,
		/^Error: Expected an exact public HTTPS origin and valid local web port$/m,
	);
});
