import { NoiseError } from "../../../lib/noise/noise-link.ts";
import { useEffect, useState } from "react";
import { Button } from "../../../components/ui/button.tsx";
import { Dialog } from "../../../components/ui/dialog.tsx";
import { Input } from "../../../components/ui/input.tsx";
import { useSubmit } from "../../../hooks/use-submit.ts";
import {
	type AgentPairStatus,
	normalizePairingCode,
} from "../../../lib/workspace/agent-pairing.ts";
import {
	type Agent,
	type PairPreview,
	backendNames,
} from "../../../lib/workspace/multi-agent.ts";
import { failure } from "../../../utils/report.ts";
import { useAgents } from "../hooks/context.ts";
import { useWork } from "../hooks/use-work.ts";
import { WorkList } from "./work.tsx";

const progress = {
	waiting: "Waiting for approval. Check the request on your host.",
	connecting:
		"Approved. Waiting for the host to connect. If it lost its one-time credential, start pairing again. If the credential was saved, reconnect with that credential.",
	connected:
		"Connection activated. See the agent profile for current availability.",
	denied: "Connection denied.",
	expired: "This request expired. Start pairing again on the host.",
	superseded: "This request was replaced.",
};
const setup = {
	hermes: "Pair a Hermes gateway.",
	open_claw: "Pair an OpenClaw gateway.",
	acp: "Use an installed agent with the Connector.",
	open_ai_compatible: "Run a model directly from the Connector.",
};
const checks = new WeakMap<object, Map<string, string>>();
export function Pairing({
	target,
	close,
}: {
	target?: Agent;
	close: () => void;
}) {
	const { owner, roster, drafts, server, report, refresh } = useAgents();
	const { work, reload } = useWork(null, target?.id ?? null);
	const { busy, submit } = useSubmit(report);
	const key = target?.id ?? "";
	const [checking, check] = useState(() => checks.get(drafts)?.get(key));
	const [status, setStatus] = useState<AgentPairStatus>();
	const [error, setError] = useState("");
	const [preview, setPreview] = useState<PairPreview>();
	const [code, setCode] = useState("");
	const [name, rename] = useState("");
	const [username, setUsername] = useState("");
	useEffect(() => {
		if (!checking || !server.authorized) return;
		const controller = new AbortController();
		const { signal } = controller;
		let timer: number;
		async function poll(value: string) {
			try {
				const result = await server.multi(
					{ op: "pair_progress", code: value },
					signal,
				);
				if (signal.aborted) return;
				setStatus(result.status);
				setError("");
				if (result.status === "connecting" || result.status === "waiting")
					timer = window.setTimeout(() => void poll(value), 3000);
				else {
					checks.get(drafts)?.delete(key);
					refresh();
				}
			} catch (e) {
				if (!signal.aborted) setError(failure(e));
			}
		}
		void poll(checking);
		return () => {
			controller.abort();
			clearTimeout(timer);
		};
	}, [checking, server, drafts, key, refresh]);
	async function inspect() {
		const normalized = normalizePairingCode(code);
		const { preview } = await server.multi({
			op: "pair_preview",
			code: normalized,
		});
		if (preview.code !== normalized) throw new Error("Pairing code mismatch.");
		setPreview(preview);
	}
	async function decide(allow: boolean) {
		if (!preview) return;
		const code = preview.code;
		let map = checks.get(drafts);
		if (!map) {
			map = new Map();
			checks.set(drafts, map);
		}
		map.set(key, code);
		try {
			await server.multi({
				op: "pair_decide",
				revision: preview.revision,
				code,
				allow,
				target: target?.id ?? null,
				generation: target?.generation ?? null,
				profile:
					target || !allow
						? null
						: {
								display_name: name.trim(),
								username: username.trim(),
								avatar: null,
								about: "",
							},
			});
			check(code);
			refresh();
		} catch (e) {
			if (
				server.signal.aborted ||
				(e instanceof NoiseError && e.code === "storage")
			)
				check(code);
			else map.delete(key);
			throw e;
		}
	}
	const allowed =
		preview?.features.includes("chat") &&
		preview.expires_at * 1000 > Date.now() &&
		(target ? work?.length === 0 : !!(name.trim() && username.trim()));
	return (
		<Dialog
			className="ma-dialog"
			open
			onOpenChange={(open) => {
				if (!open) close();
			}}
			aria-label={target ? "Change backend" : "Add agent"}
		>
			<h2>{target ? `Change backend · @${target.username}` : "Add agent"}</h2>
			{checking && (
				<>
					<strong>{checking}</strong>
					<p role="status">
						{error || (status ? progress[status] : "Checking the request…")}
					</p>
					<Button
						variant="outline"
						type="button"
						onClick={() => {
							checks.get(drafts)?.delete(key);
							check(undefined);
							setStatus(undefined);
							setPreview(undefined);
							setCode("");
						}}
					>
						Enter another code
					</Button>
				</>
			)}
			{!checking && !preview && (
				<>
					{roster?.supported?.map((kind) => (
						<p key={kind}>
							<strong>{backendNames[kind]}</strong> · {setup[kind]}
						</p>
					))}
					<p>Start pairing on your host. API keys and sign-ins stay there.</p>
					<form className="ma-stack" onSubmit={submit(inspect)}>
						<label htmlFor="ma-pairing-code">
							Pairing code
							<Input
								id="ma-pairing-code"
								autoComplete="off"
								value={code}
								onChange={(e) => setCode(e.target.value)}
								required
							/>
						</label>
						<Button type="submit" disabled={busy}>
							Review connection
						</Button>
					</form>
				</>
			)}
			{!checking && preview && (
				<>
					<p>
						Match the code on your host. Only approve a request you started.
					</p>
					<strong className="ma-code">{preview.code}</strong>
					<p>
						Workspace · {owner && `${owner} / `}
						{server.selection.backend.label}
					</p>
					{target && (
						<p>
							Current ·{" "}
							{target.backend ? backendNames[target.backend] : "Not connected"}{" "}
							{target.host}
						</p>
					)}
					<p>
						New · {backendNames[preview.backend]} · {preview.host}
					</p>
					<p>Capabilities · {preview.features.join(", ")}</p>
					{server.supportsKnowledge && (
						<p>
							Agent library ·{" "}
							{target?.library ? "Keep existing library" : "New library"} ·{" "}
							{preview.features.includes("knowledge")
								? "Manage access in the agent profile."
								: "Not available to this backend."}
						</p>
					)}
					{target ? (
						<p>
							Identity, default, direct messages, threads and history stay with
							this agent. Local memory, skills, tools, sign-ins and
							configuration do not move. The switch happens only after the new
							host connects.
						</p>
					) : (
						<>
							<label htmlFor="ma-pairing-name">
								Display name
								<Input
									id="ma-pairing-name"
									value={name}
									onChange={(e) => rename(e.target.value)}
								/>
							</label>
							<label htmlFor="ma-pairing-username">
								Username
								<Input
									id="ma-pairing-username"
									autoCapitalize="none"
									value={username}
									onChange={(e) => setUsername(e.target.value)}
								/>
							</label>
						</>
					)}
					{!preview.features.includes("chat") && (
						<p role="alert">This host does not support chat.</p>
					)}
					<div className="ma-row">
						<form onSubmit={submit(() => decide(false))}>
							<Button type="submit" variant="outline" disabled={busy}>
								Deny
							</Button>
						</form>
						<form onSubmit={submit(() => decide(true))}>
							<Button type="submit" disabled={busy || !allowed}>
								Approve connection
							</Button>
						</form>
					</div>
				</>
			)}
			{target && (!checking || status === "connecting") && (
				<>
					<h3>All threads and direct messages</h3>
					<WorkList work={work} reload={reload} />
				</>
			)}
			<Button type="button" variant="ghost" onClick={close}>
				Close
			</Button>
		</Dialog>
	);
}
