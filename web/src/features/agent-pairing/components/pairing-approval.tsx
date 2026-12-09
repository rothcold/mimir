import { Button } from "../../../components/ui/button.tsx";
import { type SubmitEventHandler, useEffect, useRef, useState } from "react";
import { NoiseError } from "../../../lib/noise/noise-link.ts";
import type {
	AgentPairPreview,
	AgentPairStatus,
} from "../../../lib/workspace/agent-pairing.ts";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type { KnowledgePairChoice } from "../../../lib/workspace/knowledge.ts";
import { isPlainLinkClick } from "../../../utils/link-click.ts";
import { AgentLibraryChoice } from "../../knowledge/index.ts";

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

const results: Record<AgentPairStatus, string> = {
	waiting: "Allowed. Waiting for Hermes to connect…",
	connecting: "Hermes is connecting…",
	connected: "Hermes connected",
	denied: "Pairing cancelled",
	expired: "Connection code expired",
	superseded: "Pairing request no longer applies",
};

function pairingHeading(phase: Phase, approvalAcknowledged: boolean) {
	if (phase.kind !== "result") return "Connect Hermes";
	if (phase.status === "waiting" && !approvalAcknowledged)
		return "Connection not yet confirmed";
	return results[phase.status];
}

export function PairingApproval({
	server,
	code,
	expires,
	attempt,
	recordAttempt,
	manage,
	newCode,
	switchAccount,
	switching = false,
	firstTask,
}: {
	server: WorkspaceClient;
	code: string;
	expires: number;
	attempt?: PairingAction;
	recordAttempt?: (action?: PairingAction) => void;
	manage: () => void;
	newCode?: () => void;
	firstTask: () => void;
	switchAccount?: SubmitEventHandler<HTMLFormElement>;
	switching?: boolean;
}) {
	const [submitted, setSubmitted] = useState(Boolean(attempt));
	const [approvalAcknowledged, setApprovalAcknowledged] = useState(false);
	const [phase, setPhase] = useState<Phase>(() => ({
		kind: attempt ? "checking" : "loading",
	}));
	const [busy, setBusy] = useState(false);
	const [notice, setNotice] = useState("");
	// With the knowledge base, allowing a pairing also chooses the agent's library.
	const knowledge = server.supportsKnowledge;
	const [library, setLibrary] = useState<KnowledgePairChoice>();
	const heading = useRef<HTMLHeadingElement>(null);
	const status = phase.kind === "result" ? phase.status : undefined;
	const waiting = status === "waiting";
	const connecting = status === "connecting";
	const polling = waiting || connecting;
	const headingText = pairingHeading(phase, approvalAcknowledged);
	useEffect(() => {
		const element = heading.current;
		if (element?.textContent === headingText) element.focus();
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
		if ((!polling && phase.kind !== "checking") || busy) return;
		const request = new AbortController();
		let timer: number | undefined;
		async function poll() {
			try {
				const { status: progress } = await server.call(
					"agent_pair_progress",
					{ user_code: code },
					request.signal,
				);
				if (!Object.hasOwn(results, progress))
					throw new Error("Unexpected pairing status.");
				setNotice("");
				setPhase({ kind: "result", status: progress });
				if (polling && progress === status)
					timer = window.setTimeout(poll, 5000);
			} catch {
				if (request.signal.aborted) return;
				if (connecting) {
					setNotice("Could not check whether Hermes is ready. Still checking…");
					timer = window.setTimeout(poll, 5000);
					return;
				}
				setNotice(
					"The pairing result could not be confirmed. Nothing was retried.",
				);
				setPhase({ kind: "unavailable" });
			}
		}
		timer = window.setTimeout(poll, polling ? 5000 : 0);
		return () => {
			request.abort();
			window.clearTimeout(timer);
		};
	}, [server, code, busy, polling, connecting, status, phase.kind]);

	async function act(action: PairingAction) {
		if (busy || switching) return;
		if (action === "cancel" ? !waiting : !preview) return;
		if (action === "allow" && knowledge && !library) return;
		if (preview && Math.min(expires, preview.expires_at) <= Date.now() / 1000) {
			setPhase({ kind: "result", status: "expired" });
			return;
		}
		setNotice("");
		setBusy(true);
		setSubmitted(true);
		recordAttempt?.(action);
		try {
			if (action === "cancel")
				await server.call("agent_pair_cancel", { user_code: code });
			else if (preview)
				await server.call("agent_pair_decide", {
					user_code: code,
					generation: preview.generation,
					decision: action,
					...(action === "allow" && knowledge && library && { library }),
				});
			if (action === "allow") setApprovalAcknowledged(true);
			setPhase(
				action === "allow"
					? { kind: "checking" }
					: { kind: "result", status: "denied" },
			);
		} catch (error) {
			if (!server.signal.aborted) {
				if (
					action === "cancel" &&
					error instanceof NoiseError &&
					error.code === "conflict"
				) {
					// The grant may have activated since the last progress receipt.
					setPhase({ kind: "checking" });
				} else if (error instanceof NoiseError && error.code !== "storage") {
					if (action !== "cancel") {
						setSubmitted(false);
						recordAttempt?.();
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
			<h1 id="hermes-connect-heading" ref={heading} tabIndex={-1}>
				{headingText}
			</h1>
			{(phase.kind === "loading" || phase.kind === "checking") && (
				<p role="status">Checking pairing request…</p>
			)}
			{phase.kind === "unavailable" && (
				<>
					<p>
						{notice ||
							"This workspace cannot open this request. For a new code, send /mimir-connect in Hermes, then choose Enter another code in the intended workspace. If Hermes is already connected, disconnect it in the original workspace first."}
					</p>
					<Button
						variant="ghost"
						type="button"
						disabled={switching}
						onClick={() => {
							setNotice("");
							setPhase({ kind: submitted ? "checking" : "loading" });
						}}
					>
						{submitted ? "Check pairing result" : "Review pairing request"}
					</Button>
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
					{knowledge && (
						<AgentLibraryChoice
							server={server}
							code={code}
							agent={`Hermes · ${preview.instance_name}`}
							choice={library}
							onChoice={setLibrary}
							disabled={busy || switching}
						/>
					)}
					<div className="rename-actions">
						<Button
							type="button"
							disabled={busy || switching || (knowledge && !library)}
							onClick={() => void act("allow")}
						>
							{library?.type === "existing" && library.replace
								? "Replace binding and connect"
								: preview.replacing
									? "Replace and connect"
									: "Allow connection"}
						</Button>
						<Button
							variant="ghost"
							type="button"
							disabled={busy || switching}
							onClick={() => void act("deny")}
						>
							Cancel
						</Button>
					</div>
				</>
			)}
			{switchAccount && (preview || phase.kind === "unavailable") && (
				<form method="post" onSubmit={switchAccount}>
					<Button variant="ghost" type="submit" disabled={busy || switching}>
						Sign in with a different account
					</Button>
				</form>
			)}
			{waiting && (
				<>
					{!approvalAcknowledged && (
						<p>Checking whether Hermes can connect. Nothing was retried.</p>
					)}
					<Button
						variant="ghost"
						type="button"
						disabled={busy}
						onClick={() => void act("cancel")}
					>
						Cancel pairing
					</Button>
				</>
			)}
			{connecting && (
				<>
					<p>
						Hermes is authorized for this workspace but has not confirmed it is
						ready to receive tasks.
					</p>
					{notice && <p role="status">{notice}</p>}
				</>
			)}
			{status === "connected" && (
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
			{status && status !== "connected" && !polling && (
				<p>
					If you still want to connect, enter a newly displayed one-time code.
				</p>
			)}
			{!waiting && !busy && (
				<Button
					variant="ghost"
					type="button"
					onClick={
						connecting || status === "connected" ? manage : (newCode ?? manage)
					}
				>
					{connecting || status === "connected"
						? "Manage agent connection"
						: "Enter another code"}
				</Button>
			)}
		</>
	);
}
