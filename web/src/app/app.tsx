import { Button } from "../components/ui/button.tsx";
import { useCallback, useRef } from "react";
import { MeridianMark, OrbitalPlate } from "../components/orbital.tsx";
import {
	type PairingAction,
	PairingApproval,
	PairingManagement,
} from "../features/agent-pairing/index.ts";
import {
	type GitHubCallback,
	HostedSignIn,
	useWorkspaceSession,
} from "../features/auth/index.ts";
import type { AgentPairingRoute } from "../lib/workspace/agent-pairing-route.ts";
import { ConnectPage } from "../pages/connect-page.tsx";
import { LoginPage } from "../pages/login-page.tsx";
import { ReconnectPage } from "../pages/reconnect-page.tsx";
import { WorkspacePage } from "../pages/workspace-page.tsx";
import { isPlainLinkClick } from "../utils/link-click.ts";
export function App({
	callback,
	initialPairing,
}: {
	callback?: GitHubCallback;
	initialPairing?: AgentPairingRoute;
}) {
	const {
		gate,
		offlineNotice,
		pairing,
		beginPairing,
		managePairing,
		returnToWorkspace,
		backends,
		serverId,
		pin,
		setPin,
		previous,
		restoringPrevious,
		drafts,
		attachmentDrafts,
		setAttachmentDrafts,
		notice,
		busy,
		submit,
		expire,
		changeServer,
		connect,
		cancelServerChange,
		signIn,
		openSelection,
		reportWorkspace,
		choose,
		openOfficial,
		finishEnrollment,
		consumeCallback,
		report,
	} = useWorkspaceSession(callback, initialPairing);
	const pairedClient = gate.page === "workspace" ? gate.client : undefined;
	const workspace = pairedClient && !pairing;
	const request = pairing?.kind === "request" ? pairing : undefined;
	const requestKey =
		request &&
		pairedClient?.deviceId &&
		`${pairedClient.key}:${pairedClient.deviceId}:${request.code}`;
	const attempt = useRef<{ key: string; action: PairingAction }>(undefined);
	const canPair = Boolean(pairedClient?.pairingOrigin);
	const pairingUnavailable =
		pairing && gate.page === "login" && !gate.client.pairingOrigin;
	const loginClient =
		gate.page === "login" && !pairingUnavailable ? gate.client : undefined;
	const enrolled = useCallback(() => {
		if (loginClient) finishEnrollment(loginClient);
	}, [finishEnrollment, loginClient]);
	return (
		<>
			{!workspace && (
				<header>
					<div className="masthead-brand gate-brand">
						<MeridianMark />
						<span>
							mimir<small>Workspace</small>
						</span>
					</div>
					<span className="sub">Private workspace</span>
				</header>
			)}
			<main className={workspace ? "workspace-main" : "gate-main"}>
				{!workspace && <OrbitalPlate />}
				{workspace && pairedClient && (
					<WorkspacePage
						key={`${pairedClient.key}:${pairedClient.deviceId}`}
						server={pairedClient}
						mediaClient={pairedClient}
						attachmentDrafts={attachmentDrafts}
						setAttachmentDrafts={setAttachmentDrafts}
						report={reportWorkspace}
						expire={expire}
						drafts={drafts.current}
						changeServer={changeServer}
					/>
				)}
				{pairing && pairedClient && (
					<section id="gate" className="pairing-gate">
						<p className="eyebrow">Workspace / Connect agent</p>
						{canPair ? (
							request && requestKey ? (
								<PairingApproval
									key={requestKey}
									server={pairedClient}
									code={request.code}
									expires={request.expires}
									attempt={
										attempt.current?.key === requestKey
											? attempt.current.action
											: undefined
									}
									recordAttempt={(action) => {
										attempt.current = action
											? { key: requestKey, action }
											: undefined;
									}}
									manage={managePairing}
									switchAccount={submit(async () => {
										await pairedClient.call("logout", {});
										await pairedClient.forget().catch(() => {});
										attempt.current = undefined;
										expire("Sign in to the account you want to connect.");
									})}
									switching={busy}
									firstTask={() => returnToWorkspace(true)}
								/>
							) : pairing?.kind === "management" ? (
								<PairingManagement
									server={pairedClient}
									beginPairing={beginPairing}
								/>
							) : (
								<>
									<h1>Invalid or expired connection code</h1>
									<p>
										The code was invalid, expired, or unavailable. Enter a newly
										displayed code.
									</p>
									<Button variant="ghost" type="button" onClick={managePairing}>
										Enter another code
									</Button>
								</>
							)
						) : (
							<>
								<h1>Agent pairing unavailable</h1>
								<p>This verified workspace does not offer agent pairing.</p>
							</>
						)}
						<a
							href="/"
							onClick={(event) => {
								if (!isPlainLinkClick(event)) return;
								event.preventDefault();
								returnToWorkspace(false);
							}}
						>
							Back to workspace
						</a>
					</section>
				)}
				{pairingUnavailable && (
					<section id="gate" className="pairing-gate">
						<h1>Agent pairing unavailable</h1>
						<p>This verified workspace does not offer agent pairing.</p>
						<a href="/">Back to workspace</a>
					</section>
				)}
				{gate.page === "loading" && (
					<section id="gate">
						<h1>Opening workspace…</h1>
					</section>
				)}
				{gate.page === "connect" && (
					<ConnectPage
						backends={backends}
						selected={serverId}
						pin={pin}
						choose={choose}
						updatePin={setPin}
						busy={busy || restoringPrevious}
						submit={submit(connect)}
						cancel={previous ? () => void cancelServerChange() : undefined}
						openOfficial={openOfficial}
					/>
				)}
				{gate.page === "reconnect" && (
					<ReconnectPage
						backend={gate.client.selection.backend}
						busy={busy}
						changeServer={pairing ? undefined : changeServer}
						submit={submit(async () => {
							await openSelection(gate.client.selection);
						})}
					/>
				)}
				{loginClient &&
					(loginClient.supportsOnboarding ? (
						<HostedSignIn
							client={loginClient}
							callback={gate.page === "login" ? gate.callback : undefined}
							pairing={loginClient.pairingOrigin ? pairing : undefined}
							consumeCallback={consumeCallback}
							onEnrolled={enrolled}
							report={report}
							busy={busy}
						>
							{(actions, onboardingBusy) => (
								<LoginPage
									backend={loginClient.selection.backend}
									official
									busy={busy || onboardingBusy}
									submit={submit(signIn)}
									changeServer={pairing ? undefined : changeServer}
									agentConnection={Boolean(pairing)}
								>
									{actions}
								</LoginPage>
							)}
						</HostedSignIn>
					) : (
						<LoginPage
							backend={loginClient.selection.backend}
							official={!!loginClient.selection.official}
							busy={busy}
							submit={submit(signIn)}
							changeServer={pairing ? undefined : changeServer}
							agentConnection={Boolean(pairing)}
						/>
					))}
				{offlineNotice && (
					<aside className="offline-notice" aria-label="Connection status">
						<p role="status">Offline. Reconnecting automatically…</p>
						<Button variant="ghost" type="button" onClick={offlineNotice}>
							Dismiss
						</Button>
					</aside>
				)}
				<p id="notice" role="status">
					{notice}
				</p>
			</main>
		</>
	);
}
