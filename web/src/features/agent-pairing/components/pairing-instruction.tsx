import { Button } from "../../../components/ui/button.tsx";
import { Input } from "../../../components/ui/input.tsx";
import { useEffect, useRef, useState } from "react";
import { PairingApproval } from "./pairing-approval.tsx";
import { PairingManagement } from "./pairing-management.tsx";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import {
	isPairingCode,
	normalizePairingCode,
} from "../../../lib/workspace/agent-pairing.ts";

export function PairingInstruction({
	origin,
	server,
}: {
	origin: string;
	server: WorkspaceClient;
}) {
	const [open, setOpen] = useState(false);
	const [code, setCode] = useState("");
	const [notice, setNotice] = useState("");
	const [route, setRoute] = useState<{ code: string; expires: number }>();
	const [management, setManagement] = useState(false);
	const [copyStatus, setCopyStatus] = useState<"idle" | "copied" | "manual">(
		"idle",
	);
	const dialog = useRef<HTMLDialogElement>(null);
	const message = "/rothcold-connect";
	useEffect(() => {
		const element = dialog.current;
		if (open && element && !element.open) element.showModal();
		if (!open && element?.open) element.close();
	}, [open]);

	async function copyMessage() {
		try {
			await navigator.clipboard.writeText(message);
			setCopyStatus("copied");
		} catch {
			const content = dialog.current?.querySelector<HTMLElement>(
				"#hermes-connect-message",
			);
			if (content) {
				const range = document.createRange();
				range.selectNodeContents(content);
				const selection = window.getSelection();
				selection?.removeAllRanges();
				selection?.addRange(range);
			}
			setCopyStatus("manual");
		}
	}

	function showDialog() {
		setCopyStatus("idle");
		setOpen(true);
	}

	function submit(event: React.FormEvent) {
		event.preventDefault();
		const compact = normalizePairingCode(code);
		if (!isPairingCode(compact)) {
			setNotice("Enter the 8-character code shown by Hermes.");
			return;
		}
		setCode("");
		setNotice("");
		setRoute({ code: compact, expires: Math.floor(Date.now() / 1000) + 600 });
	}

	return (
		<>
			<Button
				variant="outline"
				type="button"
				aria-haspopup="dialog"
				onClick={showDialog}
			>
				Connect Hermes
			</Button>
			<dialog
				className="hermes-connect-dialog"
				ref={dialog}
				aria-label="Connect Hermes"
				onCancel={() => setOpen(false)}
				onClose={() => setOpen(false)}
			>
				<div className="hermes-connect-dialog-content">
					<Button
						variant="ghost"
						type="button"
						className="hermes-connect-close"
						aria-label="Close"
						onClick={() => setOpen(false)}
					>
						Close
					</Button>
					{route ? (
						<PairingApproval
							server={server}
							code={route.code}
							expires={route.expires}
							manage={() => {
								setRoute(undefined);
								setManagement(true);
							}}
							newCode={() => {
								setRoute(undefined);
								setManagement(false);
							}}
							firstTask={() => {
								setOpen(false);
								location.assign("/#channel/general");
							}}
						/>
					) : management ? (
						<PairingManagement
							server={server}
							beginPairing={(next) => {
								setRoute({
									code: next,
									expires: Math.floor(Date.now() / 1000) + 600,
								});
								setManagement(false);
							}}
						/>
					) : (
						<>
							<h2>1. Install Hermes Plugin</h2>
							<a href={`${origin}/connect.md`} target="_blank" rel="noreferrer">
								Open the Hermes installation guide
							</a>
							<h2>2. Send this to your Hermes</h2>
							<p id="hermes-connect-message" className="hermes-connect-message">
								{message}
							</p>
							<Button
								variant="ghost"
								type="button"
								onClick={() => void copyMessage()}
							>
								{copyStatus === "copied" ? "Command copied" : "Copy command"}
							</Button>
							{copyStatus === "manual" && (
								<p className="hermes-connect-copy-help" role="status">
									Copy only /rothcold-connect manually.
								</p>
							)}
							<h2>
								<span aria-hidden="true">3. </span>
								<label htmlFor="hermes-connect-code">
									Hermes connection code
								</label>
							</h2>
							<form onSubmit={submit}>
								<div className="gate-field">
									<Input
										id="hermes-connect-code"
										aria-invalid={notice ? true : undefined}
										aria-describedby={notice ? "hermes-code-error" : undefined}
										placeholder="XXXX-XXXX"
										value={code}
										onChange={(event) => {
											setCode(event.target.value);
											setNotice("");
										}}
										autoComplete="off"
										autoCapitalize="characters"
										spellCheck={false}
									/>
								</div>
								{notice && (
									<p id="hermes-code-error" role="status">
										{notice}
									</p>
								)}
								<Button type="submit">Connect</Button>
							</form>
						</>
					)}
				</div>
			</dialog>
		</>
	);
}
