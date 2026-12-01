import assert from "node:assert/strict";
import { test } from "node:test";
import { deployment } from "../deployment.mjs";

const makeConfig = (upstream) => ({
	defaultBackend: "host",
	backends: {
		host: { label: "Official Host", upstream },
		selfhost: { label: "Self-hosted", port: 8767 },
	},
	official: { version: 1, backend: "host", pin: "01".repeat(32) },
});

test("official deployment publishes a versioned pin and opaque address scope, not the upstream URL", () => {
	const config = makeConfig("https://203.0.113.77:9443/noise");
	const { targets, publicConfig } = deployment(config, 8765);
	assert.deepEqual(targets.get("/noise/host"), {
		tls: true,
		hostname: "203.0.113.77",
		port: 9443,
		host: "203.0.113.77:9443",
	});
	assert.deepEqual(targets.get("/noise/selfhost"), {
		tls: false,
		hostname: "127.0.0.1",
		port: 8767,
		host: "127.0.0.1:8767",
	});
	assert.deepEqual(publicConfig.official, config.official);
	assert.equal(JSON.stringify(publicConfig).includes("203.0.113.77"), false);
	const remapped = deployment(makeConfig("https://example.test/noise"), 8765);
	assert.notEqual(
		publicConfig.backends[0].scope,
		remapped.publicConfig.backends[0].scope,
	);
	assert.equal(
		publicConfig.backends[1].scope,
		remapped.publicConfig.backends[1].scope,
	);
});

test("deployment rejects insecure, ambiguous and non-official upstreams", () => {
	for (const url of [
		"not-an-upstream-url",
		"http://host.test/noise",
		"https://u:p@host.test/noise",
		"https://host.test/noise?pin=foo",
		"https://host.test/noise#",
		"https://host.test/adapter/noise",
		"https://host.test/other/../noise",
	]) {
		assert.throws(() => deployment(makeConfig(url), 8765), /exact HTTPS/);
	}
	const { official, ...oldConfig } = makeConfig("https://host.test/noise");
	assert.throws(() => deployment(oldConfig, 8765), /official backend/);
	assert.throws(
		() =>
			deployment({ ...oldConfig, official: { ...official, version: 2 } }, 8765),
		/official Web configuration/,
	);
});
