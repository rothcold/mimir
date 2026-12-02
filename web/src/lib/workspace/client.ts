import {
	type BrowserDevice,
	loadDevice,
	removeDevice,
	saveDevice,
} from "../noise/noise-device.ts";
import {
	type Attachment,
	chunkBytes,
	control,
	downloadChunk,
	NoiseError,
	NoiseLink,
	SessionExpired,
} from "../noise/noise-link.ts";
import {
	type AgentPairingCommands,
	agentPairingCapability,
	agentPairingOutcomes,
} from "./agent-pairing.ts";
import { approvalChoice, type Choice, isApprovalDraft } from "./approval.ts";
import { type Selection, selectionKey } from "./backend.ts";
import {
	HistoryCache,
	type HistoryDelta,
	type HistoryPage,
	retainLiveActivity,
} from "./history-window.ts";
import type {
	Channel,
	Chat,
	Draft,
	Identity,
	InboxEvent,
	Profile,
	Turn,
	TurnUpdate,
	WorkspaceDirectory,
} from "./models.ts";
import {
	type AccountEmailCommands,
	accountEmailOutcomes,
	hostedAccountMetadata,
	hostedEmailOnly,
	hostedRegistration,
	type OnboardingRequests,
	onboardingOutcomes,
} from "./onboarding.ts";

export type Device = {
	id: string;
	name: string;
	created_at: number;
	expires_at: number;
};
type Send = { id: string; text: string; attachments?: string[] };
type Page<T> = { items: T[]; next: string | null };
type ProfileValues = Pick<Profile, "owner" | "agent"> & {
	sync: null | {
		backend: string;
		refresh: "refreshed" | "offline" | "timed_out";
		name: boolean;
		avatar: boolean;
	};
};
export type IdentityPatch = {
	name?: string;
	avatar?: { type: "clear" } | { type: "set"; id: string };
};
type Archived<T extends { archived: 0 | 1 }> = Omit<T, "archived"> & {
	archived: boolean;
};
type WorkspaceCommands = AccountEmailCommands & {
	categories: [
		{ include_archived: boolean; after?: string | null },
		"categories",
		{ page: Page<Archived<Channel>> },
	];
	threads: [
		{ include_archived: boolean; after?: string | null },
		"threads",
		{ page: Page<Archived<Chat>> },
	];
	history: [
		{ chat: string; after?: string | null },
		"history",
		{ page: Page<Omit<Turn, "updates">> },
	];
	turn_updates: [
		{ chat: string; turn: string; after?: string | null },
		"turn_updates",
		{ page: Page<TurnUpdate> },
	];
	inbox: [
		{ after?: string | null },
		"inbox",
		{ page: Page<Omit<InboxEvent, "unread"> & { unread: boolean }> },
	];
	profile: [object, "profile", { profile: ProfileValues }];
	update_profile: [
		{ owner?: IdentityPatch; agent?: IdentityPatch },
		"profile",
		{ profile: ProfileValues },
	];
	sync_profile: [{ backend?: string }, "profile", { profile: ProfileValues }];
	profile_backends: [
		{ after?: string | null },
		"profile_backends",
		{ page: Page<Profile["backends"][number]> },
	];
	slash_catalog: [
		object,
		"slash_catalog",
		{ catalog: { commands: string[]; skills: string[] } | null },
	];
	devices: [
		{ after?: string | null },
		"devices",
		{ current: string; page: Page<Device> },
	];
	create_category: [{ name: string }, "category_created", { id: string }];
	rename_category: [
		{ id: string; name: string },
		"category_renamed",
		{ name: string },
	];
	archive_category: [
		{ id: string; archived: boolean },
		"archived",
		{ archived: boolean },
	];
	start_thread: [
		{ channel: string; message: Send },
		"thread_started",
		Omit<Chat, "archived"> & { fresh: boolean; sent_at?: number },
	];
	rename_thread: [
		{ id: string; title: string },
		"thread_renamed",
		{ title: string },
	];
	move_thread: [
		{ id: string; channel: string },
		"thread_moved",
		Pick<Chat, "id" | "channel">,
	];
	archive_thread: [
		{ id: string; archived: boolean },
		"archived",
		{ archived: boolean },
	];
	send_turn: [
		{ chat: string; message: Send },
		"turn_sent",
		{ id: string; fresh: boolean; sent_at?: number },
	];
	release_turn: [{ chat: string; id: string }, "ok", object];
	decide_approval: [{ chat: string; id: string; choice: Choice }, "ok", object];
	read_thread: [{ chat: string }, "ok", object];
	read_reply: [{ chat: string; id: string }, "ok", object];
	revoke_device: [{ id: string }, "revoked", { current: boolean }];
	logout: [object, "ok", object];
};
type Commands = WorkspaceCommands & AgentPairingCommands;
const outcomes: { [K in keyof Commands]: Commands[K][1] } = {
	...accountEmailOutcomes,
	...agentPairingOutcomes,
	categories: "categories",
	threads: "threads",
	history: "history",
	turn_updates: "turn_updates",
	inbox: "inbox",
	profile: "profile",
	update_profile: "profile",
	sync_profile: "profile",
	profile_backends: "profile_backends",
	slash_catalog: "slash_catalog",
	devices: "devices",
	create_category: "category_created",
	rename_category: "category_renamed",
	archive_category: "archived",
	start_thread: "thread_started",
	rename_thread: "thread_renamed",
	move_thread: "thread_moved",
	archive_thread: "archived",
	send_turn: "turn_sent",
	release_turn: "ok",
	decide_approval: "ok",
	read_thread: "ok",
	read_reply: "ok",
	revoke_device: "revoked",
	logout: "ok",
};
const reads = new Set<keyof Commands>([
	"categories",
	"threads",
	"history",
	"turn_updates",
	"inbox",
	"profile",
	"profile_backends",
	"slash_catalog",
	"devices",
	"agent_pair_preview",
	"agent_pair_progress",
	"agent_connection",
	"account_email",
]);
export type ConnectionLoss = { uncertain: boolean };
class LocalFileError extends Error {}
const lost = () =>
	new Error("The secure connection closed. Reconnect before continuing.");

const flag = (value: boolean) => (value ? (1 as const) : (0 as const));

async function pages<T>(
	load: (after: string | null) => Promise<Page<T>>,
): Promise<T[]> {
	const items: T[] = [];
	const seen = new Set<string>();
	let after: string | null = null;
	do {
		const page = await load(after);
		items.push(...page.items);
		after = page.next;
		if (after !== null) {
			if (seen.has(after)) throw new Error("Invalid Noise page cursor.");
			seen.add(after);
		}
	} while (after !== null);
	return items;
}

async function createBrowserDevice() {
	const keys = await crypto.subtle.generateKey(
		{ name: "ECDSA", namedCurve: "P-256" },
		false,
		["sign", "verify"],
	);
	const publicKey = new Uint8Array(
		await crypto.subtle.exportKey("raw", keys.publicKey),
	);
	if (
		publicKey.length !== 65 ||
		publicKey[0] !== 4 ||
		keys.privateKey.extractable
	)
		throw new Error("Could not create a non-extractable browser device key.");
	return { publicKey: Array.from(publicKey), privateKey: keys.privateKey };
}

async function browserProof(
	link: NoiseLink,
	device: Omit<BrowserDevice, "id">,
	id = "",
) {
	const signature = new Uint8Array(
		await crypto.subtle.sign(
			{ name: "ECDSA", hash: "SHA-256" },
			device.privateKey,
			link.proof(id === "", device.publicKey, id),
		),
	);
	if (signature.length !== 64)
		throw new Error("Unexpected browser device proof format.");
	return { public_key: device.publicKey, signature: Array.from(signature) };
}

const MiB = 1024 * 1024;
const mimeByKind = {
	image: new Set(["image/png", "image/jpeg", "image/gif", "image/webp"]),
	video: new Set(["video/mp4", "video/quicktime", "video/webm", "video/ogg"]),
	audio: new Set([
		"audio/mpeg",
		"audio/wav",
		"audio/flac",
		"audio/ogg",
		"audio/mp4",
		"audio/aac",
		"audio/webm",
	]),
	file: new Set<string>(),
} satisfies Record<Attachment["kind"], Set<string>>;

export class WorkspaceClient {
	readonly key: string;
	readonly historyCache = new HistoryCache();
	readonly #pin: number[];
	readonly #lifetime = new AbortController();
	#link?: NoiseLink;
	#device?: BrowserDevice;
	#tail: Promise<unknown> = Promise.resolve();
	#waiting = 0;
	#onExpired?: (error: SessionExpired) => void;
	#onLost?: (loss: ConnectionLoss) => void;
	#mutating: boolean | "change_password" = false;
	#capabilities = new Set<string>();
	constructor(readonly selection: Selection) {
		if (!/^[0-9a-f]{64}$/.test(selection.pin))
			throw new Error(
				"Enter the independently verified 64-character Noise pin.",
			);
		this.key = selectionKey(selection);
		this.#pin = (selection.pin.match(/../g) ?? []).map((hex) =>
			Number.parseInt(hex, 16),
		);
	}
	get signal() {
		return this.#lifetime.signal;
	}
	supports(capability: string) {
		return this.#capabilities.has(capability);
	}
	get authorized() {
		return Boolean(this.#device);
	}
	get deviceId() {
		return this.#device?.id;
	}
	onExpired(listener?: (error: SessionExpired) => void) {
		this.#onExpired = listener;
	}
	onLost(listener: (loss: ConnectionLoss) => void) {
		this.#onLost = listener;
	}
	close() {
		this.#lifetime.abort(lost());
		this.#device = undefined;
		this.#capabilities.clear();
		this.historyCache.clear();
		this.#link?.close();
	}
	#lost() {
		if (this.signal.aborted || !this.#device) return;
		if (this.#mutating === "change_password") {
			void this.forget()
				.catch(() => {})
				.then(() => {
					this.#onExpired?.(
						new SessionExpired(
							"The password change was not confirmed and was not retried. Try your new password first. If sign-in denies it, try your previous password.",
						),
					);
				});
			return;
		}
		const uncertain = this.#mutating;
		this.close();
		this.#onLost?.({ uncertain });
	}

	async #open() {
		this.signal.throwIfAborted();
		const link = await NoiseLink.connect(
			this.selection.backend.path,
			this.#pin,
			this.signal,
		);
		if (this.signal.aborted) {
			link.close();
			this.signal.throwIfAborted();
		}
		this.#link = link;
		link.onClosed = () => this.#lost();
		return link;
	}
	async #verifyService() {
		const link = await this.#open();
		try {
			const status = (await link.outcome({ type: "status" }, "status")) as {
				type: "status";
				service: string;
				version: number;
				capabilities?: string[];
			};
			if (status.service !== "rothcold-agent" || status.version !== 1)
				throw new Error("Unsupported Noise service or version.");
			if (
				status.capabilities !== undefined &&
				(!Array.isArray(status.capabilities) ||
					!status.capabilities.every(
						(capability) => typeof capability === "string",
					))
			)
				throw new Error("Invalid Noise capabilities.");
			this.#capabilities = new Set(status.capabilities);
			if (this.selection.official && !this.supports("hosted_account_v1"))
				throw new Error(
					"The verified server does not support official account sign-in.",
				);
			return link;
		} catch (error) {
			link.close();
			throw error;
		}
	}
	async check({ restore = true } = {}) {
		try {
			const link = await this.#verifyService();
			if (!restore) return;
			const device = await loadDevice(this.key);
			if (device) {
				try {
					await this.#restore(link, device);
				} catch (error) {
					if (!(error instanceof NoiseError && error.code === "unauthorized"))
						throw error;
					link.close();
					await removeDevice(this.key, device.id);
					if (this.selection.official) await this.#verifyService();
					return new SessionExpired();
				}
				if (!link.open) throw lost();
				this.#device = device;
			}
		} catch (error) {
			this.close();
			throw error;
		}
	}
	async #restore(link: NoiseLink, device: BrowserDevice) {
		const message = {
			type: "resume_browser",
			pin: this.#pin,
			id: device.id,
			...(await browserProof(link, device, device.id)),
		};
		const result = (await link.outcome(message, "device")) as {
			type: string;
			device: Device;
		};
		if (result.device.id !== device.id)
			throw new Error("Invalid restored device receipt.");
	}
	get pairingOrigin() {
		const { official, pairing } = this.selection;
		if (
			official &&
			pairing?.version === 1 &&
			pairing.origin === location.origin &&
			this.supports(agentPairingCapability)
		)
			return pairing.origin;
		return undefined;
	}
	get supportsOnboarding() {
		return Boolean(
			this.selection.official && this.supports(hostedRegistration),
		);
	}
	get supportsGitHubSignIn() {
		return this.supportsOnboarding && !this.supports(hostedEmailOnly);
	}
	get supportsAccountMetadata() {
		return Boolean(
			this.selection.official &&
				(this.supports(hostedAccountMetadata) || this.supportsOnboarding),
		);
	}
	async #onboardingLink(github: boolean) {
		this.signal.throwIfAborted();
		const available = () =>
			github ? this.supportsGitHubSignIn : this.supportsOnboarding;
		if (this.authorized || !available())
			throw new Error(
				"This verified workspace does not offer this sign-in method.",
			);
		const link = this.#link?.open ? this.#link : await this.#verifyService();
		if (!available()) throw new Error("This sign-in method is unavailable.");
		return link;
	}
	async onboarding<K extends keyof OnboardingRequests>(
		type: K,
		fields: OnboardingRequests[K][0],
	) {
		const clear = () => {
			if ("password" in fields) fields.password = "";
			if ("code" in fields) fields.code = "";
		};
		try {
			const link = await this.#onboardingLink(
				type === "github_begin" || type === "github_exchange",
			);
			const reply = link.outcome(
				Object.assign(fields, { type, pin: this.#pin }),
				onboardingOutcomes[type],
			);
			clear();
			return (await reply) as OnboardingRequests[K][2] & { type: string };
		} finally {
			clear();
		}
	}
	async #finishEnrollment(
		link: NoiseLink,
		device: Omit<BrowserDevice, "id">,
		receipt: Device,
		{ requireLiveLink = false } = {},
	) {
		this.signal.throwIfAborted();
		if (requireLiveLink && !link.open) throw lost();
		let saved: BrowserDevice;
		try {
			await saveDevice(this.key, { ...device, id: receipt.id });
			const stored = await loadDevice(this.key);
			if (!stored || stored.id !== receipt.id)
				throw new Error("Device key not stored.");
			saved = stored;
		} catch {
			if (requireLiveLink)
				await removeDevice(this.key, receipt.id).catch(() => {});
			throw new Error(
				"The server enrolled a device, but its key could not be saved securely. Revoke the orphaned device by name and ID before retrying.",
			);
		}
		if (this.signal.aborted || (requireLiveLink && !link.open)) {
			await removeDevice(this.key, receipt.id);
			if (requireLiveLink) throw lost();
			return;
		}
		this.#device = saved;
		if (!link.open) {
			this.#lost();
			throw lost();
		}
	}
	async enrollGitHub(fields: {
		client_nonce: number[];
		proof: string;
		username?: string;
	}) {
		const link = await this.#onboardingLink(true);
		const device = await createBrowserDevice();
		const message = {
			...fields,
			type: "github_enroll",
			pin: this.#pin,
			device: {
				type: "browser",
				name: "Web browser",
				...(await browserProof(link, device)),
			},
		};
		try {
			const result = (await link.outcome(message, "device")) as {
				type: string;
				device: Device;
			};
			await this.#finishEnrollment(link, device, result.device, {
				requireLiveLink: true,
			});
		} catch (error) {
			// The server may already have authenticated this link even if the device key was not saved.
			link.close();
			throw error;
		}
	}
	async enroll(
		credentials:
			| { owner_token: string }
			| { username: string; password: string },
		name: string,
	) {
		const passwordLogin = "password" in credentials;
		const clearCredentials = () => {
			if ("password" in credentials) credentials.password = "";
			else credentials.owner_token = "";
		};
		let link: NoiseLink | undefined;
		try {
			if (passwordLogin !== Boolean(this.selection.official))
				throw new Error(
					"The selected server does not accept this sign-in method.",
				);
			link = this.#link?.open ? this.#link : await this.#verifyService();
			const device = await createBrowserDevice();
			const message = Object.assign(credentials, {
				type: passwordLogin ? "register_browser_password" : "register_browser",
				pin: this.#pin,
				name,
				...(await browserProof(link, device)),
			});
			const outcome = link.outcome(message, "device");
			// NoiseLink serializes synchronously before awaiting the reply; drop our
			// reference now without claiming to erase the JavaScript string.
			clearCredentials();
			const result = (await outcome) as { type: string; device: Device };
			await this.#finishEnrollment(link, device, result.device);
		} catch (error) {
			link?.close();
			if (
				passwordLogin &&
				error instanceof NoiseError &&
				error.code === "unauthorized"
			)
				throw new Error("Sign-in denied. Check your username and password.");
			throw error;
		} finally {
			clearCredentials();
		}
	}
	async forget() {
		const id = this.#device?.id;
		this.close();
		if (id) await removeDevice(this.key, id);
	}
	#run<T>(
		work: (link: NoiseLink) => Promise<T>,
		signal?: AbortSignal,
		mutation: boolean | "change_password" = false,
	): Promise<T> {
		if (this.signal.aborted) return Promise.reject(this.signal.reason);
		if (this.#waiting >= 64)
			return Promise.reject(
				new Error("The secure connection is busy. Try again shortly."),
			);
		this.#waiting++;
		const action = this.#tail
			.then(async () => {
				this.signal.throwIfAborted();
				signal?.throwIfAborted();
				const link = this.#link;
				if (!this.#device) throw new SessionExpired();
				if (!link?.open) {
					this.#lost();
					throw lost();
				}
				this.#mutating = mutation;
				try {
					const result = await work(link);
					this.signal.throwIfAborted();
					signal?.throwIfAborted();
					return result;
				} catch (error) {
					if (error instanceof NoiseError && error.code === "unauthorized") {
						const expired = new SessionExpired();
						const cleanup = this.forget();
						this.#onExpired?.(expired);
						await cleanup.catch(() => {});
						throw expired;
					}
					if (
						!(error instanceof NoiseError || error instanceof LocalFileError) &&
						error !== signal?.reason
					)
						this.#lost();
					throw error;
				} finally {
					this.#mutating = false;
				}
			})
			.finally(() => {
				this.#waiting--;
			});
		this.#tail = action.catch(() => {});
		// A closed generation rejects even requests behind a local file read that has not settled yet.
		return new Promise((resolve, reject) => {
			const abandon = () => reject(this.signal.reason);
			this.signal.addEventListener("abort", abandon, { once: true });
			void action
				.then(resolve, reject)
				.finally(() => this.signal.removeEventListener("abort", abandon));
		});
	}

	async changePassword(fields: {
		current_password: string;
		new_password: string;
	}) {
		const clear = () => {
			fields.current_password = "";
			fields.new_password = "";
		};
		try {
			if (!this.selection.official || !this.supports("change_password_v1"))
				throw new Error("This server does not support password changes.");
			const encoder = new TextEncoder();
			for (const password of [fields.current_password, fields.new_password]) {
				const bytes = encoder.encode(password);
				const length = bytes.length;
				bytes.fill(0);
				if (length > 512)
					throw new Error("Passwords must be at most 512 bytes.");
			}
			await this.#run(
				async (link) => {
					const receipt = link.outcome(
						Object.assign(fields, { type: "change_password" }),
						"password_changed",
					);
					clear();
					try {
						await receipt;
					} catch (error) {
						// A database commit can succeed even when its acknowledgement is lost.
						if (error instanceof NoiseError && error.code === "storage")
							this.#lost();
						throw error;
					}
					const id = this.#device?.id;
					this.#device = undefined;
					this.historyCache.clear();
					link.close();
					if (id) await removeDevice(this.key, id).catch(() => {});
				},
				undefined,
				"change_password",
			);
		} finally {
			clear();
		}
	}

	async verifyAccountEmail(
		fields: AccountEmailCommands["email_bind_verify"][0],
	) {
		try {
			return await this.#run(
				async (link) => {
					const receipt = link.outcome(
						Object.assign(fields, { type: "email_bind_verify" }),
						accountEmailOutcomes.email_bind_verify,
					);
					fields.code = "";
					return (await receipt) as {
						type: string;
					} & AccountEmailCommands["email_bind_verify"][2];
				},
				undefined,
				true,
			);
		} finally {
			fields.code = "";
		}
	}

	call<K extends keyof Commands>(
		type: K,
		fields: Commands[K][0],
		signal?: AbortSignal,
	) {
		if (Object.hasOwn(agentPairingOutcomes, type) && !this.pairingOrigin)
			return Promise.reject(
				new Error("Agent pairing is not available on this workspace."),
			);
		return this.#run(
			async (link) =>
				(await link.outcome(
					{ ...fields, type },
					outcomes[type],
				)) as Commands[K][2],
			signal,
			!reads.has(type),
		);
	}
	async directory(signal?: AbortSignal): Promise<WorkspaceDirectory> {
		const channels = await pages(
			async (after) =>
				(
					await this.call(
						"categories",
						{ include_archived: true, after },
						signal,
					)
				).page,
		);
		const chats = await pages(
			async (after) =>
				(await this.call("threads", { include_archived: true, after }, signal))
					.page,
		);
		return {
			channels: channels.map((item) => ({
				...item,
				archived: flag(item.archived),
			})),
			chats: chats.map((item) => ({ ...item, archived: flag(item.archived) })),
		};
	}
	async latestHistory(chat: string, signal: AbortSignal, older?: string) {
		return this.#run(async (link) => {
			const request = { type: "latest_history", chat, older };
			const result = (await link.outcome(request, "latest_history")) as {
				type: "latest_history";
				page: HistoryPage;
			};
			return result.page;
		}, signal);
	}
	async historyChanges(chat: string, since: string, signal: AbortSignal) {
		return this.#run(async (link) => {
			const request = { type: "history_changes", chat, since };
			return (await link.outcome(
				request,
				"history_changes",
				"history_reset",
			)) as HistoryDelta | { type: "history_reset" };
		}, signal);
	}
	async historyActivity(chat: string, turn: string, signal: AbortSignal) {
		let updates: TurnUpdate[] = [];
		let after: string | null = null;
		do {
			const { page }: { page: Page<TurnUpdate> } = await this.call(
				"turn_updates",
				{ chat, turn, after },
				signal,
			);
			if (page.next !== null && page.next === after)
				throw new Error("Noise activity did not advance its cursor.");
			updates = retainLiveActivity([...updates, ...page.items]);
			after = page.next;
		} while (after !== null);
		return updates;
	}
	recordTurnReceipt(
		chat: string,
		draft: Draft,
		attachments: Attachment[],
		{ fresh, sent_at }: { fresh: boolean; sent_at?: number },
	) {
		if (!this.supports("history_window_v1") || !this.authorized) return;
		this.historyCache.recordReceipt(chat, {
			id: draft.id,
			text: draft.text,
			attachments,
			state: "queued",
			answer: null,
			sent_at,
			fresh,
		});
	}
	async history(chat: string, signal?: AbortSignal): Promise<Turn[]> {
		const turns = await pages(
			async (after) =>
				(await this.call("history", { chat, after }, signal)).page,
		);
		const full: Turn[] = [];
		for (const turn of turns) {
			const updates = await pages(
				async (after) =>
					(
						await this.call(
							"turn_updates",
							{ chat, turn: turn.id, after },
							signal,
						)
					).page,
			);
			full.push({ ...turn, updates });
		}
		return full;
	}
	async inbox(signal?: AbortSignal): Promise<InboxEvent[]> {
		return (
			await pages(
				async (after) => (await this.call("inbox", { after }, signal)).page,
			)
		).map((item) => ({ ...item, unread: flag(item.unread) }));
	}
	async profile(values?: ProfileValues, signal?: AbortSignal) {
		const profile = values ?? (await this.call("profile", {}, signal)).profile;
		const backends = await pages(
			async (after) =>
				(await this.call("profile_backends", { after }, signal)).page,
		);
		return { ...profile, backends };
	}
	async devices(signal?: AbortSignal) {
		const first = await this.call("devices", {}, signal);
		const devices = await pages(async (after) =>
			after === null
				? first.page
				: (await this.call("devices", { after }, signal)).page,
		);
		return { current: first.current, devices };
	}
	async updateIdentity(
		role: "owner" | "agent",
		input: Partial<Identity> | File,
	) {
		const { name, avatar } =
			input instanceof File
				? { avatar: (await this.upload(input, "avatar")).id }
				: input;
		let avatarPatch: IdentityPatch["avatar"];
		if (avatar === null) avatarPatch = { type: "clear" };
		else if (avatar !== undefined) avatarPatch = { type: "set", id: avatar };
		const patch: IdentityPatch = { name, avatar: avatarPatch };
		return this.profile(
			(await this.call("update_profile", { [role]: patch })).profile,
		);
	}
	async send(
		chat: string,
		draft: Draft,
		attachments: Attachment[],
	): Promise<"turn" | "approval"> {
		const words = draft.text.trim().toLowerCase().split(/\s+/);
		if (isApprovalDraft(words[0])) {
			const choice = approvalChoice(words.join(" "));
			if (!choice || !draft.approval || draft.attachments?.length)
				throw new Error(
					"Choose an allowed action on a live approval. Nothing was approved.",
				);
			await this.call("decide_approval", { chat, id: draft.approval, choice });
			return "approval";
		}
		const receipt = await this.call("send_turn", {
			chat,
			message: message(draft),
		});
		if (receipt.id !== draft.id) throw new Error("Invalid Noise send receipt.");
		this.recordTurnReceipt(chat, draft, attachments, receipt);
		return "turn";
	}
	upload(file: File, purpose: "turn" | "avatar", signal?: AbortSignal) {
		if (file.size > (purpose === "avatar" ? 5 : 25) * MiB)
			return Promise.reject(new Error("File exceeds the transfer limit."));
		return this.#run(
			async (link) => {
				const cancel = async () => {
					control(
						await link.request({ type: "upload_cancel" }),
						"upload_cancelled",
					);
				};
				const checkAbort = async () => {
					if (!signal?.aborted) return;
					await cancel();
					throw signal.reason;
				};
				const init = {
					type: "upload",
					purpose,
					filename: file.name,
					size: file.size,
					mime: file.type || null,
				};
				control(await link.request(init), "upload_ready");
				for (
					let offset = 0, sequence = 0;
					offset < file.size;
					offset += chunkBytes, sequence++
				) {
					await checkAbort();
					const expected = Math.min(chunkBytes, file.size - offset);
					const bytes = await file
						.slice(offset, offset + expected)
						.arrayBuffer()
						.catch(() => null);
					await checkAbort();
					if (bytes?.byteLength !== expected) {
						await cancel();
						throw new LocalFileError("Could not read the complete local file.");
					}
					if (
						control(
							await link.chunk(sequence, new Uint8Array(bytes)),
							"upload_chunk_accepted",
						).sequence !== sequence
					)
						throw new Error("Invalid upload acknowledgement.");
				}
				await checkAbort();
				return control(
					await link.request({ type: "upload_finish" }),
					"upload_complete",
				).attachment;
			},
			signal,
			true,
		);
	}
	download(id: string, preview: boolean, signal: AbortSignal) {
		return this.#run(async (link) => {
			const cancel = async () => {
				control(
					await link.request({ type: "download_cancel" }),
					"download_cancelled",
				);
			};
			const checkAbort = async () => {
				if (!signal.aborted) return;
				await cancel();
				throw signal.reason;
			};
			const init = { type: "download", id };
			const { attachment } = control(
				await link.request(init),
				"download_start",
			);
			if (
				attachment.id !== id ||
				!Number.isSafeInteger(attachment.size) ||
				attachment.size < 0 ||
				attachment.size > 25 * MiB
			)
				throw new Error("Invalid attachment receipt.");
			if (preview && !mimeByKind[attachment.kind].has(attachment.mime)) {
				await cancel();
				return null;
			}
			const parts: Blob[] = [];
			for (
				let offset = 0, sequence = 0;
				offset < attachment.size;
				offset += chunkBytes, sequence++
			) {
				await checkAbort();
				const bytes = downloadChunk(
					await link.request({ type: "download_next" }),
					sequence,
					Math.min(chunkBytes, attachment.size - offset),
				);
				parts.push(new Blob([bytes]));
			}
			await checkAbort();
			control(
				await link.request({ type: "download_next" }),
				"download_complete",
			);
			return {
				attachment,
				blob: new Blob(parts, {
					type: preview ? attachment.mime : "application/octet-stream",
				}),
			};
		}, signal);
	}
}

export function message({ id, text, attachments }: Draft): Send {
	return { id, text, attachments };
}
