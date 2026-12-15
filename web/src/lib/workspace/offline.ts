// One namespace per verified server mapping, pin and enrolled device. Never cache
// credentials or approval controls. File drafts may hold one unconfirmed save ID.
type Owner = { key: string; deviceId?: string };
export type OfflineSession = { expires: number; knowledge: boolean };

let database: Promise<IDBDatabase> | undefined;
function open() {
	if (!database) {
		database = new Promise((resolve, reject) => {
			const request = indexedDB.open("rothcold-workspace-offline", 1);
			request.onupgradeneeded = () => request.result.createObjectStore("cache");
			request.onsuccess = () => resolve(request.result);
			request.onerror = () => reject(request.error);
		});
	}
	return database;
}

async function access<T>(
	mode: IDBTransactionMode,
	run: (store: IDBObjectStore) => IDBRequest<T>,
) {
	const db = await open();
	return new Promise<T>((resolve, reject) => {
		const tx = db.transaction("cache", mode);
		const request = run(tx.objectStore("cache"));
		tx.oncomplete = () => resolve(request.result);
		tx.onabort = () => reject(tx.error);
	});
}

export async function cached<T>(
	owner: Owner,
	name: string,
): Promise<T | undefined> {
	const { key, deviceId } = owner;
	if (!deviceId) return;
	return access<T>("readonly", (store) =>
		store.get([key, deviceId, name]),
	).catch(() => undefined);
}

export async function cache(owner: Owner, name: string, value: unknown) {
	const { key, deviceId } = owner;
	if (!deviceId) return false;
	const id = [key, deviceId, name];
	try {
		if (value === undefined)
			await access("readwrite", (store) => store.delete(id));
		else await access("readwrite", (store) => store.put(value, id));
		return true;
	} catch {
		return false;
	}
}

export async function clearCache(key: string, deviceId: string) {
	const range = IDBKeyRange.bound([key, deviceId], [key, deviceId, []]);
	await access("readwrite", (store) => store.delete(range)).catch(() => {});
}

export async function readThrough<T>(
	owner: Owner & { offline: boolean },
	name: string,
	load: () => Promise<T>,
): Promise<T> {
	if (!owner.offline) {
		try {
			const result = await load();
			await cache(owner, name, result);
			return result;
		} catch (error) {
			// Only fall back when this connection died during the read, not on a server refusal.
			if (!owner.offline) throw error;
		}
	}
	const value = await cached<T>(owner, name);
	if (value === undefined)
		throw new Error(
			"Not available offline. Open this item when connected to cache it.",
		);
	return value;
}
