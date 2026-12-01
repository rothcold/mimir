import { useEffect, useState } from "react";
import { useSubmit } from "../../../hooks/use-submit.ts";
import type {
	IntegrationStatus,
	WorkspaceClient,
} from "../../../lib/workspace/client.ts";
import { failure, type Report } from "../../../utils/report.ts";

function integrationStatusText(status: IntegrationStatus | undefined) {
	if (!status) return "Checking authorization…";
	if (!status.bound) return "Not authorized.";
	if (status.last_seen === null)
		return "Authorized. Hermes has not contacted Host yet.";
	return `Authorized. Last contact ${new Date(status.last_seen * 1000).toLocaleString()}.`;
}

export function IntegrationSettings({
	server,
	report,
}: {
	server: WorkspaceClient;
	report: Report;
}) {
	const [status, setStatus] = useState<IntegrationStatus>();
	const [token, reveal] = useState<string>();
	const [confirm, setConfirm] = useState<"rotate" | "revoke">();
	const { busy, submit } = useSubmit(report);
	useEffect(() => {
		if (busy) return;
		const interest = new AbortController();
		let timer: ReturnType<typeof setTimeout>;
		const refresh = async () => {
			try {
				const status = await server.call(
					"integration_status",
					{},
					interest.signal,
				);
				if (interest.signal.aborted) return;
				setStatus(status);
				if (!status.bound) reveal(undefined);
			} catch (error) {
				if (!interest.signal.aborted && !server.signal.aborted)
					report(failure(error));
			} finally {
				if (!interest.signal.aborted && !server.signal.aborted)
					timer = setTimeout(refresh, 5000);
			}
		};
		void refresh();
		return () => {
			interest.abort();
			clearTimeout(timer);
		};
	}, [busy, report, server]);
	async function issue() {
		reveal(undefined);
		const result = await server.call("issue_integration", {});
		setConfirm(undefined);
		setStatus({ bound: true, last_seen: null });
		reveal(result.token);
	}
	async function revoke() {
		reveal(undefined);
		await server.call("revoke_integration", {});
		setConfirm(undefined);
		setStatus({ bound: false, last_seen: null });
	}
	return (
		<section
			className="settings-integration"
			aria-labelledby="integration-heading"
		>
			<h2 id="integration-heading">Hermes integration</h2>
			<p aria-live="polite">{integrationStatusText(status)}</p>
			{token && (
				<div className="integration-reveal">
					<p>
						Copy this token to your Hermes configuration. It will not be shown
						again.
					</p>
					<code id="hermes-integration-token">{token}</code>
					<button type="button" onClick={() => reveal(undefined)}>
						Hide token
					</button>
				</div>
			)}
			{confirm ? (
				<form
					method="post"
					onSubmit={submit(confirm === "rotate" ? issue : revoke)}
				>
					<p>
						The old authorization stops working. An uncertain turn is not
						automatically sent again.
					</p>
					<div className="settings-actions">
						<button type="submit" className="danger-action" disabled={busy}>
							{confirm === "rotate"
								? "Rotate integration token"
								: "Revoke Hermes access"}
						</button>
						<button
							type="button"
							className="quiet"
							onClick={() => setConfirm(undefined)}
							disabled={busy}
						>
							Cancel
						</button>
					</div>
				</form>
			) : status?.bound ? (
				<div className="settings-actions">
					<button
						type="button"
						disabled={busy}
						onClick={() => setConfirm("rotate")}
					>
						Reconnect Hermes
					</button>
					<button
						type="button"
						className="danger-action"
						disabled={busy}
						onClick={() => setConfirm("revoke")}
					>
						Revoke
					</button>
				</div>
			) : (
				status && (
					<form
						method="post"
						className="settings-actions"
						onSubmit={submit(issue)}
					>
						<button type="submit" className="primary-action" disabled={busy}>
							Connect Hermes
						</button>
					</form>
				)
			)}
		</section>
	);
}
