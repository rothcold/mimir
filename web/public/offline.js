// The official edge supplies only the current shell URLs. Do not intercept
// callbacks, pairing, requests with queries, downloads or business traffic.
self.addEventListener("install", (event) => {
	event.waitUntil(
		(async () => {
			const cache = await caches.open(self.shell.name);
			await cache.addAll(self.shell.paths);
			await self.skipWaiting();
		})(),
	);
});
self.addEventListener("activate", (event) => {
	event.waitUntil(
		(async () => {
			for (const name of await caches.keys()) {
				if (name.startsWith("mimir-shell-") && name !== self.shell.name)
					await caches.delete(name);
			}
			await self.clients.claim();
		})(),
	);
});
self.addEventListener("fetch", (event) => {
	const { request } = event;
	const url = new URL(request.url);
	if (
		request.method !== "GET" ||
		url.origin !== self.location.origin ||
		url.search ||
		!self.shell.paths.includes(url.pathname)
	)
		return;
	event.respondWith(
		fetch(request).catch(async (error) => {
			const cache = await caches.open(self.shell.name);
			const response = await cache.match(url.pathname);
			if (!response) throw error;
			return response;
		}),
	);
});
