import { createHash } from "node:crypto";

export function deployment(config, port, publicOrigin) {
	const official = config.official;
	if (
		official !== undefined &&
		(official?.version !== 1 ||
			typeof official.backend !== "string" ||
			typeof official.pin !== "string" ||
			!/^[0-9a-f]{64}$/.test(official.pin) ||
			!Object.hasOwn(config.backends ?? {}, official.backend))
	)
		throw new Error("Invalid official Web configuration");

	const pairing = official?.pairing;
	if (
		pairing !== undefined &&
		(pairing?.version !== 1 ||
			typeof publicOrigin !== "string" ||
			pairing.origin !== publicOrigin ||
			typeof pairing.guideSha256 !== "string" ||
			!/^[0-9a-f]{64}$/.test(pairing.guideSha256))
	)
		throw new Error("Invalid trusted official agent pairing configuration");
	const handtestDownloads = pairing?.handtestDownloads;
	if (
		handtestDownloads !== undefined &&
		(handtestDownloads?.version !== 1 ||
			Object.keys(handtestDownloads).length !== 2 ||
			typeof handtestDownloads.sumsSha256 !== "string" ||
			!/^[0-9a-f]{64}$/.test(handtestDownloads.sumsSha256))
	)
		throw new Error("Invalid trusted Hermes handtest downloads configuration");

	const targets = new Map();
	const backends = [];
	for (const [id, backend] of Object.entries(config.backends ?? {})) {
		if (
			!/^[a-z0-9-]{1,40}$/.test(id) ||
			!backend ||
			typeof backend.label !== "string" ||
			!backend.label.trim() ||
			backend.label.length > 80 ||
			targets.size >= 16
		)
			throw new Error("Invalid configured Noise backend");
		let target;
		let mapping;
		if (backend.upstream === undefined) {
			if (
				!Number.isInteger(backend.port) ||
				backend.port < 1 ||
				backend.port > 65535 ||
				backend.port === port ||
				backend.port === 8766
			)
				throw new Error("Invalid configured Noise backend port");
			const host = backend.host ?? `127.0.0.1:${backend.port}`;
			if (
				typeof host !== "string" ||
				!/^(?:[a-zA-Z0-9.-]+|\[[0-9a-fA-F:]+\])(?::[0-9]{1,5})?$/.test(host)
			)
				throw new Error("Invalid configured Noise Host");
			target = { tls: false, hostname: "127.0.0.1", port: backend.port, host };
			mapping = `${id}\n${host}\n${backend.port}`;
		} else {
			if (
				id !== official?.backend ||
				typeof backend.upstream !== "string" ||
				backend.port !== undefined ||
				backend.host !== undefined
			)
				throw new Error("Only the official backend may use a remote upstream");
			const url = URL.parse(backend.upstream);
			if (
				url?.protocol !== "https:" ||
				backend.upstream !== `${url.origin}/noise`
			)
				throw new Error("Expected an exact HTTPS Noise upstream URL");
			target = {
				tls: true,
				hostname: url.hostname.replace(/^\[|\]$/g, ""),
				port: Number(url.port || 443),
				host: url.host,
			};
			mapping = `${id}\n${url.href}`;
		}
		const path = `/noise/${id}`;
		const scope = createHash("sha256").update(mapping).digest("hex");
		targets.set(path, target);
		backends.push({ id, label: backend.label, path, scope });
	}
	if (!backends.some(({ id }) => id === config.defaultBackend))
		throw new Error("Missing configured default Noise backend");
	return {
		targets,
		pairingGuideSha256: pairing?.guideSha256,
		handtestSumsSha256: handtestDownloads?.sumsSha256,
		publicConfig: {
			defaultBackend: config.defaultBackend,
			backends,
			...(official && {
				official: {
					version: 1,
					backend: official.backend,
					pin: official.pin,
					...(pairing && { pairing: { version: 1, origin: pairing.origin } }),
				},
			}),
		},
	};
}
