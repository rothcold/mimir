import {
	type Operation,
	type Command,
	multiAgentCapability,
	multiAgentReads,
	decodeMultiAgent,
	collectPages,
} from "./multi-agent.ts";
import {
	type BrowserDevice,
	loadDevice,
	removeDevice,
	saveDevice,
} from "../noise/noise-device.ts";
import {
	type Attachment,
	chunkBytes,
	ConnectionClosed,
	control,
	downloadChunk,
	NoiseError,
	NoiseLink,
	SessionExpired,
} from "../noise/noise-link.ts";
import {
	agentPairingCapability,
	agentPairingOutcomes,
} from "./agent-pairing.ts";
import { approvalChoice, isApprovalDraft } from "./approval.ts";
import {
	type KnowledgeCommands,
	knowledgeCapability,
	knowledgeOutcomes,
	knowledgeReads,
} from "./knowledge.ts";
import { type Selection, selectionKey } from "./backend.ts";
import { cache, cached, type OfflineSession } from "./offline.ts";
import { browserProof, createBrowserDevice } from "./client-browser.ts";
import {
	type Commands,
	type ConnectionLoss,
	type Device,
	type IdentityPatch,
	outcomes,
	type Page,
	type ProfileValues,
	reads,
	type Send,
} from "./client-commands.ts";
import {
	flag,
	LocalFileError,
	lost,
	MiB,
	mimeByKind,
	pages,
	threadPages,
} from "./client-support.ts";
import {
	HistoryCache,
	type HistoryDelta,
	type HistoryPage,
	retainLiveActivity,
} from "./history-window.ts";
import type {
	Draft,
	Identity,
	InboxEvent,
	Turn,
	TurnUpdate,
	WorkspaceDirectory,
} from "./models.ts";
import {
	type AccountEmailCommands,
	accountEmailOutcomes,
	hostedAccountMetadata,
	hostedEmailOnly,
	hostedInvites,
	hostedRegistration,
	passwordRecovery,
	type OnboardingRequests,
	onboardingOutcomes,
} from "./onboarding.ts";

export type {
	ConnectionLoss,
	Device,
	IdentityPatch,
} from "./client-commands.ts";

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
	#mutating: boolean | SignOutMutation = false;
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
		return Boolean(this.#device) && !this.signal.aborted;
	}
	get offline() {
		return Boolean(this.#device) && this.signal.aborted;
	}
	#expires = 0;
	get expiresAt() {
		return this.#expires;
	}
	#remember(receipt: Device) {
		this.#expires = receipt.expires_at;
		if (this.selection.official)
			void cache(this, "session", {
				expires: this.#expires,
				knowledge: this.supportsKnowledge,
			} satisfies OfflineSession);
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
		if (
			this.#mutating === "change_password" ||
			this.#mutating === "delete_account"
		) {
			const message =
				this.#mutating === "change_password"
					? "The password change was not confirmed and was not retried. Try your new password first. If sign-in denies it, try your previous password."
					: "The account deletion was not confirmed and was not retried. Try to sign in. If sign-in denies your password, the account was deleted.";
			void this.forget()
				.catch(() => {})
				.then(() => {
					this.#onExpired?.(new SessionExpired(message));
				});
			return;
		}
		const uncertain = this.#mutating;
		// Reject this generation's queue and revoke media, but keep the device scope
		// and capabilities for read-only navigation until a new client verifies.
		this.#lifetime.abort(lost());
		this.#link?.close();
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
	async check({ restore = true, allowCached = false } = {}) {
		try {
			const link = await this.#verifyService();
			if (!restore) return;
			const device = await loadDevice(this.key);
			if (device) {
				try {
					const receipt = await this.#restore(link, device);
					if (!link.open || this.signal.aborted) throw lost();
					this.#device = device;
					this.#remember(receipt);
				} catch (error) {
					if (!(error instanceof NoiseError && error.code === "unauthorized"))
						throw error;
					link.close();
					await removeDevice(this.key, device.id);
					if (this.selection.official) await this.#verifyService();
					return new SessionExpired();
				}
			}
		} catch (error) {
			if (
				allowCached &&
				restore &&
				this.selection.official &&
				error instanceof ConnectionClosed &&
				!this.signal.aborted
			) {
				const device = await loadDevice(this.key);
				const snapshot = await cached<OfflineSession>(
					{ key: this.key, deviceId: device?.id },
					"session",
				);
				if (
					device &&
					snapshot?.knowledge &&
					snapshot.expires * 1000 > Date.now() &&
					!this.signal.aborted
				) {
					this.#device = device;
					this.#expires = snapshot.expires;
					this.#capabilities = new Set([knowledgeCapability]);
					this.#lifetime.abort(lost());
					return;
				}
			}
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
		return result.device;
	}
	get pairingOrigin() {
		if (this.multiAgent) return undefined;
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
	/** New accounts need an invite; signed-in accounts can create them. */
	get supportsInvites() {
		return this.supportsOnboarding && this.supports(hostedInvites);
	}
	get supportsGitHubSignIn() {
		return this.supportsOnboarding && !this.supports(hostedEmailOnly);
	}
	get supportsPasswordRecovery() {
		return this.supportsOnboarding && this.supports(passwordRecovery);
	}
	get supportsAccountMetadata() {
		return Boolean(
			this.selection.official &&
				(this.supports(hostedAccountMetadata) || this.supportsOnboarding),
		);
	}
	async #onboardingLink(available: () => boolean) {
		this.signal.throwIfAborted();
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
			if ("new_password" in fields) fields.new_password = "";
			if ("code" in fields) fields.code = "";
		};
		try {
			const link = await this.#onboardingLink(() => {
				if (type.startsWith("recovery_")) return this.supportsPasswordRecovery;
				if (type.startsWith("github_")) return this.supportsGitHubSignIn;
				return this.supportsOnboarding;
			});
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
		this.#remember(receipt);
		if (!link.open) {
			this.#lost();
			throw lost();
		}
	}
	async enrollGitHub(fields: {
		client_nonce: number[];
		proof: string;
		username?: string;
		invite?: string;
	}) {
		const link = await this.#onboardingLink(() => this.supportsGitHubSignIn);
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
		mutation: boolean | SignOutMutation = false,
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
			checkPasswordBytes(fields.current_password);
			checkPasswordBytes(fields.new_password);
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

	/** First password for an account without one. Devices stay signed in. */
	async setPassword(fields: { new_password: string }) {
		try {
			if (!this.selection.official || !this.supports("set_password_v1"))
				throw new Error("This server does not support setting a password.");
			checkPasswordBytes(fields.new_password);
			await this.#run(
				async (link) => {
					const receipt = link.outcome(
						Object.assign(fields, { type: "set_password" }),
						"password_set",
					);
					fields.new_password = "";
					await receipt;
				},
				undefined,
				true,
			);
		} finally {
			fields.new_password = "";
		}
	}

	/** Deletes the account and its workspace. This device is signed out on success. */
	async deleteAccount(fields: { password: string }) {
		try {
			if (!this.selection.official || !this.supports("delete_account_v1"))
				throw new Error("This server does not support account deletion.");
			checkPasswordBytes(fields.password);
			await this.#run(
				async (link) => {
					const receipt = link.outcome(
						Object.assign(fields, { type: "delete_account" }),
						"account_deleted",
					);
					fields.password = "";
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
				"delete_account",
			);
		} finally {
			fields.password = "";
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
	get multiAgent() {
		return this.supports(multiAgentCapability);
	}
	multi<K extends Operation>(command: Command<K>, signal?: AbortSignal) {
		if (!this.multiAgent)
			return Promise.reject(new Error("Multi-agent mode is unavailable."));
		return this.#run(
			async (link) => {
				const request = { type: "multi_agent", command };
				const reply = (await link.outcome(request, "multi_agent")) as {
					type: string;
					result: unknown;
				};
				return decodeMultiAgent<K>(command.op, reply.result);
			},
			signal,
			!multiAgentReads.has(command.op),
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
		if (this.multiAgent) {
			const roster = await collectPages((after) =>
				this.multi({ op: "roster", after }, signal),
			);
			const conversations = (
				await collectPages((after) =>
					this.multi({ op: "conversations", after }, signal),
				)
			).items.sort((a, b) =>
				Number(BigInt(b.activity_seq) - BigInt(a.activity_seq)),
			);
			const chats = conversations.flatMap((c) =>
				c.channel === null
					? []
					: [
							{
								id: c.id,
								title: c.title,
								channel: c.channel,
								archived: flag(c.archived),
								activity_seq: c.activity_seq,
							},
						],
			);
			return {
				channels: channels.map((item) => ({
					...item,
					archived: flag(item.archived),
				})),
				chats,
				roster,
				conversations,
			};
		}
		const chats = await threadPages(
			async (after) =>
				(await this.call("threads", { include_archived: true, after }, signal))
					.page,
		);
		return {
			channels: channels.map((item) => ({
				...item,
				archived: flag(item.archived),
			})),
			chats,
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
		if (this.multiAgent)
			return (
				await collectPages((after) =>
					this.multi({ op: "inbox", after }, signal),
				)
			).items.map((n) => ({
				...n,
				request: n.id,
				unread: flag(n.unread),
				channel: "",
				title: "",
			}));
		return (
			await pages(
				async (after) => (await this.call("inbox", { after }, signal)).page,
			)
		).map((item) => ({ ...item, unread: flag(item.unread) }));
	}
	async profile(values?: ProfileValues, signal?: AbortSignal) {
		const profile = values ?? (await this.call("profile", {}, signal)).profile;
		if (this.multiAgent) return { ...profile, backends: [] };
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
	get supportsKnowledge() {
		return Boolean(
			this.selection.official && this.supports(knowledgeCapability),
		);
	}
	/** Knowledge operations; available only when the verified server advertises them. */
	knowledge<K extends keyof KnowledgeCommands>(
		type: K,
		fields: KnowledgeCommands[K][0],
		signal?: AbortSignal,
	) {
		if (!this.supportsKnowledge)
			return Promise.reject(
				new Error("The knowledge base is not available on this workspace."),
			);
		return this.#run(
			async (link) =>
				(await link.outcome(
					{ ...fields, type },
					...knowledgeOutcomes[type],
				)) as KnowledgeCommands[K][2] & { type: KnowledgeCommands[K][1] },
			signal,
			!knowledgeReads.has(type),
		);
	}
	/** Stages text, a ZIP import or an attachment for a later knowledge request. */
	knowledgeUpload(
		library: string,
		purpose: "text" | "import" | "attachment",
		file: File,
		signal?: AbortSignal,
	) {
		if (!this.supportsKnowledge)
			return Promise.reject(
				new Error("The knowledge base is not available on this workspace."),
			);
		const limit = { text: 512 * 1024, import: 32 * MiB, attachment: 25 * MiB };
		if (file.size > limit[purpose])
			return Promise.reject(new Error("File exceeds the transfer limit."));
		return this.#upload(
			{
				type: "knowledge_upload",
				library,
				purpose,
				filename: file.name,
				size: file.size,
				...(file.type ? { mime: file.type } : {}),
			},
			file,
			signal,
		);
	}
	upload(file: File, purpose: "turn" | "avatar", signal?: AbortSignal) {
		if (file.size > (purpose === "avatar" ? 5 : 25) * MiB)
			return Promise.reject(new Error("File exceeds the transfer limit."));
		return this.#upload(
			{
				type: "upload",
				purpose,
				filename: file.name,
				size: file.size,
				mime: file.type || null,
			},
			file,
			signal,
		);
	}
	#upload(
		init: { type: string; [field: string]: unknown },
		file: File,
		signal?: AbortSignal,
	) {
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

type SignOutMutation = "change_password" | "delete_account";

function checkPasswordBytes(password: string) {
	const bytes = new TextEncoder().encode(password);
	const length = bytes.length;
	bytes.fill(0);
	if (length > 512) throw new Error("Passwords must be at most 512 bytes.");
}
