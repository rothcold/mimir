import { type SubmitEventHandler, useEffect, useRef, useState } from "react";
import { NoiseError } from "../../../lib/noise/noise-link.ts";
import type {
	AgentPairPreview,
	AgentPairStatus,
} from "../../../lib/workspace/agent-pairing.ts";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import { isPlainLinkClick } from "../../../utils/link-click.ts";

export type PairingAction = "allow" | "deny" | "cancel";
type Phase =
	| { kind: "loading" | "checking" | "unavailable" }
	| { kind: "review"; preview: AgentPairPreview }
	| { kind: "result"; status: AgentPairStatus };

function readPreview(preview: AgentPairPreview, code: string) {
	if (
		preview.user_code !== code ||
		preview.platform !== "hermes" ||
		typeof preview.instance_name !== "string" ||
		typeof preview.workspace !== "string" ||
		typeof preview.generation !== "string" ||
		!preview.generation ||
		typeof preview.replacing !== "boolean" ||
		!Number.isSafeInteger(preview.expires_at)
	)
		throw new Error("Invalid pairing preview.");
	return preview;
}

const results = {
	waiting: "Allowed. Waiting for Hermes to connect…",
	connected: "Hermes connected",
	denied: "Pairing cancelled",
	expired: "Pairing link expired",
	superseded: "Pairing request no longer applies",
};

export function PairingApproval({
	server,
	code,
	expires,
	attempt,
	recordAttempt,
	manage,
	switchAccount,
	switching,
	firstTask,
}: {
	server: WorkspaceClient;
	code: string;
	expires: number;
	attempt?: PairingAction;
	recordAttempt: (action?: PairingAction) => void;
	manage: () => void;
	firstTask: () => void;
	switchAccount: SubmitEventHandler<HTMLFormElement>;
	switching: boolean;
}) {
	const [submitted, setSubmitted] = useState(Boolean(attempt));
	const [approvalAcknowledged, setApprovalAcknowledged] = useState(false);
	const [phase, setPhase] = useState<Phase>(() => ({
		kind: attempt ? "checking" : "loading",
	}));
	const [busy, setBusy] = useState(false);
	const [notice, setNotice] = useState("");
	const heading = useRef<HTMLHeadingElement>(null);
	const waiting = phase.kind === "result" && phase.status === "waiting";
	const headingText =
		waiting && !approvalAcknowledged
			? "Connection not yet confirmed"
			: phase.kind === "result"
				? results[phase.status]
				: "Connect Hermes";
	useEffect(() => {
		if (heading.current?.textContent === headingText) heading.current.focus();
	}, [headingText]);

	const preview = phase.kind === "review" ? phase.preview : undefined;
	useEffect(() => {
		if (phase.kind !== "loading") return;
		if (expires <= Date.now() / 1000) {
			setPhase({ kind: "result", status: "expired" });
			return;
		}
		const request = new AbortController();
		void server
			.call("agent_pair_preview", { user_code: code }, request.signal)
			.then((reply) => {
				const preview = readPreview(reply, code);
				setPhase({ kind: "review", preview });
			})
			.catch(() => {
				if (!request.signal.aborted) setPhase({ kind: "unavailable" });
			});
		return () => request.abort();
	}, [server, code, expires, phase.kind]);
	useEffect(() => {
		if (!preview || busy) return;
		const timer = window.setTimeout(
			() => setPhase({ kind: "result", status: "expired" }),
			Math.max(0, Math.min(expires, preview.expires_at) * 1000 - Date.now()),
		);
		return () => window.clearTimeout(timer);
	}, [expires, preview, busy]);
	useEffect(() => {
		if ((!waiting && phase.kind !== "checking") || busy) return;
		const request = new AbortController();
		let timer: number | undefined;
		async function poll() {
			try {
				const { status } = await server.call(
					"agent_pair_progress",
					{ user_code: code },
					request.signal,
				);
				if (!Object.hasOwn(results, status))
					throw new Error("Unexpected pairing status.");
				setPhase({ kind: "result", status });
				if (waiting && status === "waiting")
					timer = window.setTimeout(poll, 5000);
			} catch {
				if (!request.signal.aborted) {
					setNotice(
						"The pairing result could not be confirmed. Nothing was retried.",
					);
					setPhase({ kind: "unavailable" });
				}
			}
		}
		timer = window.setTimeout(poll, waiting ? 5000 : 0);
		return () => {
			request.abort();
			window.clearTimeout(timer);
		};
	}, [server, code, busy, waiting, phase.kind]);

	async function act(action: PairingAction) {
		if (busy || switching) return;
		if (action === "cancel" ? !waiting : !preview) return;
		if (preview && Math.min(expires, preview.expires_at) <= Date.now() / 1000) {
			setPhase({ kind: "result", status: "expired" });
			return;
		}
		setNotice("");
		setBusy(true);
		setSubmitted(true);
		recordAttempt(action);
		try {
			if (action === "cancel")
				await server.call("agent_pair_cancel", { user_code: code });
			else if (preview)
				await server.call("agent_pair_decide", {
					user_code: code,
					generation: preview.generation,
					decision: action,
				});
			if (action === "allow") setApprovalAcknowledged(true);
			setPhase(
				action === "allow"
					? { kind: "checking" }
					: { kind: "result", status: "denied" },
			);
		} catch (error) {
			if (!server.signal.aborted) {
				if (error instanceof NoiseError && error.code !== "storage") {
					if (action !== "cancel") {
						setSubmitted(false);
						recordAttempt();
					}
					setNotice(
						"The workspace did not accept this change. Review the current request before trying again.",
					);
					setPhase({ kind: "unavailable" });
				} else setPhase({ kind: "checking" });
			}
		} finally {
			setBusy(false);
		}
	}

	return (
		<>
			<h1 ref={heading} tabIndex={-1}>
				{headingText}
			</h1>
			{(phase.kind === "loading" || phase.kind === "checking") && (
				<p role="status">Checking pairing request…</p>
			)}
			{phase.kind === "unavailable" && (
				<>
					<p>
						{notice ||
							"This workspace cannot open the request. The link may have expired or been used. Check your account or ask Hermes for a new link."}
					</p>
					<button
						type="button"
						className="quiet"
						disabled={switching}
						onClick={() => {
							setNotice("");
							setPhase({ kind: submitted ? "checking" : "loading" });
						}}
					>
						{submitted ? "Check pairing result" : "Review pairing request"}
					</button>
				</>
			)}
			{preview && (
				<>
					<p>
						Connect{" "}
						<strong>
							Hermes · <bdi>{preview.instance_name}</bdi>
						</strong>{" "}
						to the signed-in workspace{" "}
						<strong>
							<bdi>{preview.workspace}</bdi>
						</strong>
						?
					</p>
					<p>
						The agent supplies its own name. Make sure the pairing code{" "}
						<strong dir="ltr">{code}</strong> matches the code shown by your
						agent.
					</p>
					<p>
						Hermes can receive tasks and attached files, and send back progress,
						replies and files.
					</p>
					{preview.replacing && (
						<p className="pairing-warning">
							The current agent keeps working until the new agent connects. Only
							then will it be replaced.
						</p>
					)}
					<div className="rename-actions">
						<button
							type="button"
							className="primary-action"
							disabled={busy || switching}
							onClick={() => void act("allow")}
						>
							{preview.replacing ? "Replace and connect" : "Allow connection"}
						</button>
						<button
							type="button"
							className="quiet"
							disabled={busy || switching}
							onClick={() => void act("deny")}
						>
							Cancel
						</button>
					</div>
				</>
			)}
			{(preview || phase.kind === "unavailable") && (
				<form method="post" onSubmit={switchAccount}>
					<button type="submit" className="quiet" disabled={busy || switching}>
						Sign in with a different account
					</button>
				</form>
			)}
			{waiting && (
				<>
					{!approvalAcknowledged && (
						<p>Checking whether Hermes can connect. Nothing was retried.</p>
					)}
					<button
						type="button"
						className="quiet"
						disabled={busy}
						onClick={() => void act("cancel")}
					>
						Cancel pairing
					</button>
				</>
			)}
			{phase.kind === "result" && phase.status === "connected" && (
				// biome-ignore lint/a11y/useValidAnchor: Navigates to the category, retaining the verified session on ordinary clicks.
				<a
					href="/#channel/general"
					onClick={(event) => {
						if (!isPlainLinkClick(event)) return;
						event.preventDefault();
						firstTask();
					}}
				>
					Send your first task
				</a>
			)}
			{phase.kind === "result" && phase.status !== "connected" && !waiting && (
				<p>
					If you still want to connect, ask Hermes to start a new pairing
					request.
				</p>
			)}
			{!waiting && !busy && (
				<button type="button" className="quiet" onClick={manage}>
					Manage agent connection
				</button>
			)}
		</>
	);
}
