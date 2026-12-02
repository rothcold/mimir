import { useCallback, useState } from "react";
import { MeridianMark, OrbitalPlate } from "../components/orbital.tsx";
import {
	type GitHubCallback,
	HostedSignIn,
	useWorkspaceSession,
} from "../features/auth/index.ts";
import { ConnectPage } from "../pages/connect-page.tsx";
import { LoginPage } from "../pages/login-page.tsx";
import { ReconnectPage } from "../pages/reconnect-page.tsx";
import { WorkspacePage } from "../pages/workspace-page.tsx";
export function App({ callback }: { callback?: GitHubCallback }) {
	const [githubCallback, setGitHubCallback] = useState(callback);
	const consumeCallback = useCallback(() => setGitHubCallback(undefined), []);
	const {
		gate,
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
		enterWorkspace,
		report,
	} = useWorkspaceSession(Boolean(callback));
	const loginClient = gate.page === "login" ? gate.client : undefined;
	const enrolled = useCallback(() => {
		if (loginClient) enterWorkspace(loginClient, true);
	}, [enterWorkspace, loginClient]);
	return (
		<>
			{gate.page !== "workspace" && (
				<header>
					<div className="masthead-brand gate-brand">
						<MeridianMark />
						<span>
							rothcold<small>Workspace</small>
						</span>
					</div>
					<span className="sub">Private workspace</span>
				</header>
			)}
			<main
				className={gate.page === "workspace" ? "workspace-main" : "gate-main"}
			>
				{gate.page !== "workspace" && <OrbitalPlate />}
				{gate.page === "workspace" && (
					<WorkspacePage
						key={`${gate.client.key}:${gate.client.deviceId}`}
						server={gate.client}
						mediaClient={gate.client}
						attachmentDrafts={attachmentDrafts}
						setAttachmentDrafts={setAttachmentDrafts}
						report={reportWorkspace}
						expire={expire}
						drafts={drafts.current}
						changeServer={changeServer}
					/>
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
						changeServer={changeServer}
						submit={submit(async () => {
							await openSelection(gate.client.selection);
						})}
					/>
				)}
				{loginClient &&
					(loginClient.supportsOnboarding ? (
						<HostedSignIn
							client={loginClient}
							callback={githubCallback}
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
									changeServer={changeServer}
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
							changeServer={changeServer}
						/>
					))}
				<p id="notice" role="status">
					{notice}
				</p>
			</main>
		</>
	);
}
