import { useEffect, useRef, useState } from "react";
import { Alert } from "../../../components/ui/alert.tsx";
import { Button } from "../../../components/ui/button.tsx";
import { Input } from "../../../components/ui/input.tsx";
import { Label } from "../../../components/ui/label.tsx";
import { NoiseError } from "../../../lib/noise/noise-link.ts";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type {
	KnowledgeHostKey,
	KnowledgeKey,
} from "../../../lib/workspace/knowledge.ts";
import { failure } from "../../../utils/report.ts";
import { formatDate } from "../model/libraries.ts";
import { checkPublicKey, maxPublicKeyFile } from "../model/public-key.ts";
import { CopyButton } from "./knowledge-pane.tsx";

const maxKeys = 10;

/** Settings 10: the user's own Git public keys. Agent keys are never listed or managed here. */
export function GitKeySettings({ server }: { server: WorkspaceClient }) {
	const [keys, setKeys] = useState<KnowledgeKey[]>();
	const [hostKeys, setHostKeys] = useState<KnowledgeHostKey[]>([]);
	const [input, setInput] = useState("");
	const [error, setError] = useState("");
	const [busy, setBusy] = useState(false);
	// One request ID per key text, so a retry after a lost receipt cannot add it twice.
	const pending = useRef<{ key: string; request: string }>(undefined);
	const file = useRef<HTMLInputElement>(null);
	useEffect(() => {
		const request = new AbortController();
		void server.knowledge("knowledge_keys", {}, request.signal).then(
			(result) => {
				setKeys(result.keys);
				setHostKeys(result.host_keys);
			},
			(e) => {
				if (!request.signal.aborted) setError(failure(e));
			},
		);
		return () => request.abort();
	}, [server]);
	async function readFile(chosen: File | undefined) {
		if (!chosen) return;
		if (file.current) file.current.value = "";
		if (chosen.size > maxPublicKeyFile)
			return setError("This file is too large to be a public key.");
		const text = await chosen.text().catch(() => "");
		const checked = checkPublicKey(text);
		// Private key text is neither sent nor kept in the form.
		if (!checked.ok) {
			setInput("");
			return setError(checked.error);
		}
		setError("");
		setInput(checked.key);
	}
	async function add() {
		const checked = checkPublicKey(input);
		if (!checked.ok) {
			if (checked.private) setInput("");
			return setError(checked.error);
		}
		if (pending.current?.key !== checked.key)
			pending.current = { key: checked.key, request: crypto.randomUUID() };
		setBusy(true);
		setError("");
		try {
			const { key } = await server.knowledge("knowledge_add_key", {
				request: pending.current.request,
				public_key: checked.key,
			});
			pending.current = undefined;
			setInput("");
			setKeys((old) => [...(old ?? []).filter((k) => k.id !== key.id), key]);
		} catch (e) {
			if (e instanceof NoiseError && e.code !== "storage")
				pending.current = undefined;
			setError(
				e instanceof NoiseError && e.code === "conflict"
					? "This key cannot be added. It is already registered."
					: e instanceof NoiseError && e.code === "limit"
						? `You can add up to ${maxKeys} keys. Remove one first.`
						: failure(e),
			);
		} finally {
			setBusy(false);
		}
	}
	async function remove(id: string) {
		setBusy(true);
		setError("");
		try {
			await server.knowledge("knowledge_remove_key", { id });
			setKeys((old) => old?.filter((key) => key.id !== id));
		} catch (e) {
			setError(failure(e));
		} finally {
			setBusy(false);
		}
	}
	return (
		<>
			<p>
				Add the public key of your own Git client to clone and push your
				libraries. Keys here grant your Git identity only. Agent keys are not
				listed or managed here.
			</p>
			<form
				method="post"
				className="git-key-form"
				onSubmit={(event) => {
					event.preventDefault();
					void add();
				}}
			>
				<Label htmlFor="git-public-key" className="gate-field">
					Public key
					<textarea
						id="git-public-key"
						className="git-key-input"
						spellCheck={false}
						autoComplete="off"
						placeholder="ssh-ed25519 AAAA… you@laptop"
						value={input}
						aria-invalid={Boolean(error) || undefined}
						aria-describedby={error ? "git-key-error" : undefined}
						onChange={(event) => {
							const value = event.target.value;
							const checked = checkPublicKey(value);
							if (!checked.ok && checked.private) {
								setInput("");
								setError(checked.error);
								return;
							}
							setError("");
							setInput(value);
						}}
					/>
				</Label>
				{error && (
					<Alert id="git-key-error" className="password-error">
						{error}
					</Alert>
				)}
				<div className="settings-actions">
					<Label htmlFor="git-key-file" className="sr-only">
						Public key file
					</Label>
					<Input
						ref={file}
						id="git-key-file"
						className="sr-only"
						tabIndex={-1}
						type="file"
						accept=".pub,text/plain"
						onChange={(event) => void readFile(event.currentTarget.files?.[0])}
					/>
					<Button
						variant="outline"
						type="button"
						onClick={() => file.current?.click()}
					>
						Choose .pub file
					</Button>
					<Button
						type="submit"
						disabled={busy || !input.trim() || (keys?.length ?? 0) >= maxKeys}
					>
						Add key
					</Button>
				</div>
			</form>
			<h3 className="knowledge-subhead">
				Your keys{" "}
				<small className="knowledge-note">
					{keys?.length ?? 0} of {maxKeys}
				</small>
			</h3>
			{keys?.length === 0 && <p className="hint">No keys yet.</p>}
			{keys && keys.length > 0 && (
				<ul className="items">
					{keys.map((key) => (
						<li key={key.id} className="device-row">
							<div>
								<p>
									<code>{key.fingerprint}</code>
								</p>
								<small className="knowledge-note">
									{key.algorithm}
									{key.comment ? (
										<>
											{" "}
											· <bdi>{key.comment}</bdi>
										</>
									) : null}{" "}
									· Added {formatDate(key.added_at)}
								</small>
							</div>
							<Button
								variant="destructive"
								type="button"
								disabled={busy}
								aria-label={`Remove key ${key.fingerprint}`}
								onClick={() => void remove(key.id)}
							>
								Remove
							</Button>
						</li>
					))}
				</ul>
			)}
			{hostKeys.length > 0 && (
				<div className="git-host-keys">
					<h3 className="knowledge-subhead">Mimir Git host key</h3>
					{hostKeys.map((hostKey) => (
						<div key={hostKey.fingerprint} className="device-row">
							<code>
								{hostKey.algorithm} {hostKey.fingerprint}
							</code>
							<CopyButton text={hostKey.fingerprint} label="Copy" />
						</div>
					))}
					<p className="hint">
						Check this fingerprint the first time your Git client connects.
					</p>
				</div>
			)}
		</>
	);
}
