import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { createServer, request } from "node:http";
import { request as tlsRequest } from "node:https";
import { isAbsolute, join } from "node:path";
import { fileURLToPath } from "node:url";
import { deployment } from "./deployment.mjs";

const configText = await readFile(
	process.env.ROTHCOLD_WEB_CONFIG ??
		new URL("./default-web-config.json", import.meta.url),
	"utf8",
);
let config;
try {
	config = JSON.parse(configText);
} catch {
	throw new Error("Invalid Web configuration JSON");
}
const port = Number(process.env.ROTHCOLD_WEB_PORT ?? 8765);
const publicOrigin =
	process.env.ROTHCOLD_WEB_ORIGIN ?? `https://127.0.0.1:${port}`;
const origin = URL.parse(publicOrigin);
if (
	origin?.protocol !== "https:" ||
	origin.origin !== publicOrigin ||
	!Number.isInteger(port) ||
	port < 1 ||
	port > 65535
)
	throw new Error(
		"Expected an exact public HTTPS origin and valid local web port",
	);

const { targets, publicConfig, pairingGuideSha256, handtestSumsSha256 } =
	deployment(config, port, publicOrigin);
const sha256 = (body) => createHash("sha256").update(body).digest("hex");

const assets = new Map();
const dist = fileURLToPath(new URL("./dist/", import.meta.url));
const previous = process.env.ROTHCOLD_WEB_PREVIOUS_DIST;
if (previous) {
	if (!publicConfig.official || !isAbsolute(previous))
		throw new Error(
			"Previous Web dist requires an official site and an absolute path",
		);
	await loadRelease(previous, false);
}
const release = await loadRelease(dist, true);
for (const [route, file] of [
	["/", "index.html"],
	...(publicConfig.official
		? [
				["/privacy", "privacy.html"],
				["/terms", "terms.html"],
			]
		: []),
]) {
	let html = await readFile(join(dist, file), "utf8");
	for (const [path, versioned] of Object.entries(release))
		html = html.replaceAll(`="${path}"`, `="${versioned}"`);
	assets.set(route, {
		type: "text/html; charset=utf-8",
		body: html,
		etag: publicConfig.official ? `"${sha256(html)}"` : undefined,
	});
}
if (publicConfig.official) {
	const body = JSON.stringify({ version: 1, assets: release });
	assets.set("/release.json", {
		type: "application/json",
		body,
		etag: `"${sha256(body)}"`,
	});
}

async function loadRelease(directory, current) {
	const paths = {};
	// Icons precede CSS so even a delayed stylesheet keeps the icons it was built with.
	for (const [file, type] of [
		["brand/icon-dark.svg", "image/svg+xml"],
		["brand/icon-light.svg", "image/svg+xml"],
		["app.css", "text/css; charset=utf-8"],
		["app.js", "text/javascript; charset=utf-8"],
		["theme.js", "text/javascript; charset=utf-8"],
		["licenses.md", "text/plain; charset=utf-8"],
	]) {
		let body = await readFile(join(directory, file));
		const path = `/${file}`;
		if (current) assets.set(path, { type, body });
		if (!publicConfig.official) continue;
		if (file === "app.css") {
			let css = body.toString("utf8");
			for (const [icon, versioned] of Object.entries(paths))
				css = css.replaceAll(icon, versioned);
			body = Buffer.from(css);
		}
		const versioned = `/assets/${sha256(body)}${path}`;
		paths[path] = versioned;
		assets.set(versioned, { type, body, immutable: true });
	}
	return paths;
}
if (pairingGuideSha256) {
	const body = await readFile(new URL("./connect.md", import.meta.url));
	if (sha256(body) !== pairingGuideSha256)
		throw new Error(
			"The staged official agent setup guide does not match its trusted digest",
		);
	assets.set("/connect", assets.get("/"));
	assets.set("/connect.md", { type: "text/markdown; charset=utf-8", body });
}
if (handtestSumsSha256) {
	const prefix = "/downloads/hermes-connect-v1.0.1/";
	const readDownload = (name) =>
		readFile(new URL(`.${prefix}${name}`, import.meta.url));
	const addDownload = (name, body) =>
		assets.set(prefix + name, {
			type: "application/octet-stream",
			body,
			attachment: name,
		});
	const sums = await readDownload("SHA256SUMS");
	if (sha256(sums) !== handtestSumsSha256)
		throw new Error(
			"The staged Hermes handtest checksum list does not match its trusted digest",
		);
	let expected = "";
	for (const name of [
		"mimir-hermes-connect.pyz",
		"hermes_mimir-1.0.1-py3-none-any.whl",
		"manifest.json",
	]) {
		const body = await readDownload(name);
		expected += `${sha256(body)}  ${name}\n`;
		addDownload(name, body);
	}
	if (!sums.equals(Buffer.from(expected)))
		throw new Error(
			"The staged Hermes handtest files do not match the checksum list",
		);
	let manifest;
	try {
		manifest = JSON.parse(assets.get(`${prefix}manifest.json`).body);
	} catch {
		throw new Error("Invalid staged Hermes handtest manifest JSON");
	}
	if (manifest?.site_origin !== publicOrigin)
		throw new Error(
			"The staged Hermes handtest manifest is for another Web origin",
		);
	addDownload("SHA256SUMS", sums);
}
// This is Public deployment configuration, never business status, connector discovery or credentials.
assets.set("/backends.json", {
	type: "application/json; charset=utf-8",
	body: JSON.stringify(publicConfig),
});

if (publicConfig.official) {
	const worker = await readFile(join(dist, "offline.js"), "utf8");
	const shell = {
		name: `mimir-shell-${sha256(JSON.stringify([release, publicConfig, assets.get("/").etag]))}`,
		paths: [
			"/",
			"/backends.json",
			...Object.entries(release)
				.filter(([path]) => path !== "/licenses.md")
				.map(([, url]) => url),
		],
	};
	assets.set("/offline.js", {
		type: "text/javascript; charset=utf-8",
		body: `self.shell = ${JSON.stringify(shell)};\n${worker}`,
	});
}

const githubIssuer = "https://github.com/login/oauth";
const githubCallbackPath = "/auth/callback";

function isGitHubCallback(target) {
	if (!publicConfig.official) return false;
	if (target === githubCallbackPath) return true;
	const split = target.indexOf("?");
	if (split < 0 || target.includes("#")) return false;
	const path = target.slice(0, split);
	if (path !== githubCallbackPath && path !== "/") return false;
	const params = new URLSearchParams(target.slice(split + 1));
	const [issuer, extraIssuer] = params.getAll("iss");
	return (
		(params.has("code") || params.has("error") || params.has("state")) &&
		(issuer === undefined || issuer === githubIssuer) &&
		extraIssuer === undefined &&
		[...params.keys()].every((key) =>
			[
				"code",
				"state",
				"error",
				"error_description",
				"error_uri",
				"iss",
			].includes(key),
		)
	);
}

const only = (req, key, value) => {
	const values = req.headersDistinct[key];
	return values?.length === 1 && values[0] === value;
};
const server = createServer(
	{ requestTimeout: 15000, headersTimeout: 10000, maxHeaderSize: 8192 },
	(req, res) => {
		res.setHeader(
			"Content-Security-Policy",
			"default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self' blob:; media-src 'self' blob:; base-uri 'none'; frame-ancestors 'none'; form-action 'none'",
		);
		res.setHeader("X-Content-Type-Options", "nosniff");
		res.setHeader("Referrer-Policy", "no-referrer");
		res.setHeader("Cross-Origin-Resource-Policy", "same-origin");
		res.setHeader("Cache-Control", "no-store");
		const callback = req.method === "GET" && isGitHubCallback(req.url);
		const asset = assets.get(callback ? "/" : req.url);
		if (!only(req, "host", origin.host)) res.writeHead(403).end();
		else if (
			asset?.attachment &&
			(req.method === "GET" || req.method === "HEAD")
		)
			res
				.writeHead(200, {
					"Content-Type": asset.type,
					"Content-Disposition": `attachment; filename="${asset.attachment}"`,
					"Content-Length": asset.body.length,
				})
				.end(req.method === "HEAD" ? undefined : asset.body);
		else if (asset && req.method === "GET") {
			if (asset.immutable)
				res.setHeader("Cache-Control", "public, max-age=31536000, immutable");
			else if (!callback && asset.etag) {
				res.setHeader("Cache-Control", "no-cache");
				res.setHeader("ETag", asset.etag);
				if (only(req, "if-none-match", asset.etag))
					return res.writeHead(304).end();
			}
			res.writeHead(200, { "Content-Type": asset.type }).end(asset.body);
		} else res.writeHead(404).end();
	},
);

const deniedHeaders = [
	"cookie",
	"authorization",
	"proxy-authorization",
	"sec-websocket-protocol",
	"content-length",
	"transfer-encoding",
];
const reject = (socket, status) =>
	socket.end(
		`HTTP/1.1 ${status}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n`,
	);
let live = 0;
server.on("upgrade", (req, socket, head) => {
	socket.on("error", () => socket.destroy());
	const target = targets.get(req.url);
	const keys = req.headersDistinct["sec-websocket-key"];
	const key = keys?.[0];
	if (
		!target ||
		req.method !== "GET" ||
		!only(req, "host", origin.host) ||
		!only(req, "origin", origin.origin) ||
		!only(req, "sec-websocket-version", "13") ||
		!only(req, "upgrade", "websocket") ||
		keys?.length !== 1 ||
		!/^[A-Za-z0-9+/]{22}==$/.test(key) ||
		head.length ||
		deniedHeaders.some((name) => req.headersDistinct[name])
	) {
		reject(socket, "403 Forbidden");
		return;
	}
	if (live >= 24) {
		reject(socket, "503 Service Unavailable");
		return;
	}
	live++;
	const upstream = (target.tls ? tlsRequest : request)({
		hostname: target.hostname,
		...(target.tls && { rejectUnauthorized: true }),
		port: target.port,
		path: "/noise",
		method: "GET",
		agent: false,
		maxHeaderSize: 4096,
		headers: {
			Host: target.host,
			Origin: req.headers.origin,
			Upgrade: "websocket",
			Connection: "Upgrade",
			"Sec-WebSocket-Version": "13",
			"Sec-WebSocket-Key": key,
		},
	});
	let tunnel;
	const timeout = setTimeout(() => upstream.destroy(), 5000);
	socket.once("close", () => {
		live--;
		clearTimeout(timeout);
		upstream.destroy();
		tunnel?.destroy();
	});
	upstream.once("error", () => {
		if (!socket.destroyed) reject(socket, "502 Bad Gateway");
	});
	upstream.once("response", (res) => {
		res.destroy();
		if (!socket.destroyed) reject(socket, "502 Bad Gateway");
	});
	upstream.once("upgrade", (res, peer, first) => {
		clearTimeout(timeout);
		tunnel = peer;
		const accept = createHash("sha1")
			.update(`${key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11`)
			.digest("base64");
		if (
			socket.destroyed ||
			res.statusCode !== 101 ||
			!only(res, "upgrade", "websocket") ||
			!only(res, "sec-websocket-accept", accept) ||
			res.headersDistinct["sec-websocket-protocol"] ||
			res.headersDistinct["sec-websocket-extensions"] ||
			first.length
		) {
			peer.destroy();
			if (!socket.destroyed) reject(socket, "502 Bad Gateway");
			return;
		}
		peer.once("error", () => socket.destroy());
		peer.once("close", () => socket.destroy());
		socket.write(
			`HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: ${accept}\r\n\r\n`,
		);
		// No extensions are relayed; the Rust connector enforces binary/record limits and lifetimes.
		socket.pipe(peer).pipe(socket);
	});
	upstream.end();
});
server.listen(port, "127.0.0.1", () =>
	process.stdout.write(`Mimir web listening for ${origin.origin}\n`),
);
