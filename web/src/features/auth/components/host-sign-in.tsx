import { Label } from "../../../components/ui/label.tsx";
import { Button } from "../../../components/ui/button.tsx";
import { Input } from "../../../components/ui/input.tsx";
import {
	type ReactNode,
	type SubmitEventHandler,
	useEffect,
	useRef,
	useState,
} from "react";
import { LegalLinks } from "../../../components/legal-links.tsx";
import { emailCodeDelivery } from "../../../components/email-code-state.ts";
import { EmailCodeForm } from "../../../components/email-code-form.tsx";
import { useSubmit } from "../../../hooks/use-submit.ts";
import { NoiseError } from "../../../lib/noise/noise-link.ts";
import type { AgentPairingRoute } from "../../../lib/workspace/agent-pairing-route.ts";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type {
	EmailChallenge,
	GitHubProof,
} from "../../../lib/workspace/onboarding.ts";
import type { Report } from "../../../utils/report.ts";
import {
	type GitHubCallback,
	githubNonce,
	redirectToGitHub,
} from "../model/github-callback.ts";
import { PasswordRecovery } from "./password-recovery.tsx";
import { githubUsernameCorrection } from "../model/github-username-error.ts";
import {
	clearPendingInvite,
	normalizeInvite,
	pendingInvite,
} from "../model/invite-link.ts";

type Stage =
	| { page: "login" | "signup" | "recovery" | "github_callback" }
	| { page: "signup_code"; email: string; challenge: EmailChallenge }
	| { page: "github_username"; nonce: number[]; proof: GitHubProof };

export function HostedSignIn({
	client,
	callback,
	pairing,
	consumeCallback,
	onEnrolled,
	report,
	busy: signInBusy,
	children,
}: {
	client: WorkspaceClient;
	callback?: GitHubCallback;
	pairing?: AgentPairingRoute;
	consumeCallback: () => void;
	onEnrolled: () => void;
	report: Report;
	busy: boolean;
	children: (actions: ReactNode, busy: boolean) => ReactNode;
}) {
	// An invite link opens registration directly.
	const [stage, setStage] = useState<Stage>({
		page: callback
			? "github_callback"
			: !pairing && client.supportsInvites && pendingInvite()
				? "signup"
				: "login",
	});
	const invites = client.supportsInvites;
	const callbackRef = useRef(callback);
	const heading = useRef<HTMLHeadingElement>(null);
	const previousPage = useRef(stage.page);
	const { busy, submit } = useSubmit(report);
	useEffect(() => {
		const incoming = callbackRef.current;
		callbackRef.current = undefined;
		if (!incoming) return;
		consumeCallback();
		void (async () => {
			try {
				if ("cancelled" in incoming || incoming.scope !== client.key)
					throw new Error();
				const { nonce, state, code } = incoming;
				incoming.code = "";
				const proof = await client.onboarding("github_exchange", {
					client_nonce: nonce,
					state,
					code,
				});
				if (client.signal.aborted) return;
				if (proof.needs_username)
					setStage({ page: "github_username", nonce, proof });
				else {
					await client.enrollGitHub({
						client_nonce: nonce,
						proof: proof.proof,
					});
					onEnrolled();
				}
			} catch {
				if (!client.signal.aborted) {
					setStage({ page: "login" });
					report("GitHub sign-in did not complete. Start again to continue.");
				}
			}
		})();
	}, [client, consumeCallback, onEnrolled, report]);
	useEffect(() => {
		if (stage.page === "signup" || stage.page === "github_callback") {
			heading.current?.focus();
		} else if (stage.page === "login" && previousPage.current !== "login") {
			document.querySelector<HTMLInputElement>("#gate #username")?.focus();
		}
		previousPage.current = stage.page;
	}, [stage.page]);
	function cancel() {
		report("");
		setStage({ page: "login" });
	}
	if (stage.page === "login")
		return children(
			<div className="rename-actions host-sign-in-actions">
				{!pairing && (
					<Button
						variant="ghost"
						type="button"
						disabled={signInBusy || busy}
						onClick={() => {
							report("");
							setStage({ page: "signup" });
						}}
					>
						Create account
					</Button>
				)}
				{client.supportsPasswordRecovery && (
					<Button
						variant="ghost"
						type="button"
						disabled={signInBusy || busy}
						onClick={() => {
							report("");
							setStage({ page: "recovery" });
						}}
					>
						Forgot password?
					</Button>
				)}
				{client.supportsGitHubSignIn && (
					<form
						method="post"
						onSubmit={submit(async () => {
							try {
								const nonce = githubNonce();
								const { url, expires_at } = await client.onboarding(
									"github_begin",
									{ client_nonce: nonce },
								);
								client.signal.throwIfAborted();
								redirectToGitHub(client.key, nonce, url, expires_at, pairing);
							} catch {
								throw new Error(
									"Could not open GitHub sign-in. Try again from this workspace.",
								);
							}
						})}
					>
						<Button variant="ghost" type="submit" disabled={signInBusy || busy}>
							Continue with GitHub
						</Button>
					</form>
				)}
			</div>,
			busy,
		);
	if (stage.page === "recovery")
		return (
			<PasswordRecovery
				client={client}
				report={report}
				close={(message) => {
					setStage({ page: "login" });
					report(message);
				}}
			/>
		);
	if (stage.page === "github_callback")
		return (
			<section id="gate">
				<p className="eyebrow">Workspace access</p>
				<h1 ref={heading} tabIndex={-1}>
					Finishing GitHub sign-in…
				</h1>
			</section>
		);
	if (stage.page === "github_username")
		return (
			<GitHubUsername
				busy={busy}
				cancel={cancel}
				submit={submit(async (form) => {
					if (Date.now() / 1000 >= stage.proof.expires_at) {
						setStage({ page: "login" });
						report("GitHub sign-in expired. Start again to choose a username.");
						return;
					}
					const fields = new FormData(form);
					const username = String(fields.get("username") ?? "").trim();
					const invite = inviteField(fields, invites);
					try {
						await client.enrollGitHub({
							client_nonce: stage.nonce,
							proof: stage.proof.proof,
							username,
							...(invite && { invite }),
						});
					} catch (error) {
						if (client.signal.aborted) return;
						const correction =
							error instanceof NoiseError
								? githubUsernameCorrection(error.code, error.message)
								: undefined;
						if (correction) throw new Error(correction);
						if (
							error instanceof NoiseError &&
							error.code === "invalid" &&
							error.message === "Invalid or expired invite"
						)
							throw new Error(inviteRejected);
						setStage({ page: "login" });
						report(
							"GitHub sign-in could not be completed. Start again with Continue with GitHub.",
						);
						return;
					}
					clearPendingInvite();
					onEnrolled();
				})}
				invites={invites}
			/>
		);
	if (stage.page === "signup_code")
		return (
			<section id="gate">
				<p className="eyebrow">Account registration</p>
				<h1>Verify your email</h1>
				<EmailCodeForm
					key={`${stage.challenge.challenge}:${stage.challenge.resend_at}`}
					expiresAt={stage.challenge.expires_at}
					resendAt={stage.challenge.resend_at}
					deliveryMessage={emailCodeDelivery(
						stage.email,
						stage.challenge.delivery_accepted,
					)}
					busy={busy}
					onVerify={submit(async (form) => {
						const code = String(new FormData(form).get("code") ?? "").trim();
						form.reset();
						await client.onboarding("signup_verify", {
							challenge: stage.challenge.challenge,
							code,
						});
						clearPendingInvite();
						setStage({ page: "login" });
						report(
							"Email verified. Sign in with your new username and password.",
						);
					})}
					onResend={submit(async () => {
						const challenge = await client.onboarding("signup_resend", {
							challenge: stage.challenge.challenge,
						});
						setStage({ ...stage, challenge });
					})}
					onCancel={cancel}
					onStartAgain={() => {
						report("");
						setStage({ page: "signup" });
					}}
				/>
			</section>
		);
	return (
		<section id="gate">
			<p className="eyebrow">Account registration</p>
			<h1 ref={heading} tabIndex={-1}>
				Create your account
			</h1>
			<p>
				Choose a username without @ and verify your email to open your
				workspace.
			</p>
			{invites && <p>{invitesOnly}</p>}
			<LegalLinks />
			<form
				method="post"
				onSubmit={submit(async (form) => {
					const fields = new FormData(form);
					const email = String(fields.get("email") ?? "").trim();
					const invite = inviteField(fields, invites);
					const request = client.onboarding("signup_begin", {
						username: String(fields.get("username") ?? "").trim(),
						password: String(fields.get("password") ?? ""),
						email,
						...(invite && { invite }),
					});
					fields.delete("password");
					const password = form.elements.namedItem("password");
					if (password instanceof HTMLInputElement) password.value = "";
					const challenge = await request;
					setStage({ page: "signup_code", email, challenge });
				})}
			>
				<div className="gate-field">
					<Label htmlFor="signup-username">Username</Label>
					<Input
						id="signup-username"
						name="username"
						autoComplete="username"
						required
						maxLength={128}
					/>
				</div>
				<div className="gate-field">
					<Label htmlFor="signup-password">Password</Label>
					<Input
						id="signup-password"
						name="password"
						type="password"
						autoComplete="new-password"
						required
						maxLength={512}
					/>
				</div>
				<div className="gate-field">
					<Label htmlFor="signup-email">Email address</Label>
					<Input
						id="signup-email"
						name="email"
						type="email"
						autoComplete="email"
						required
						maxLength={254}
					/>
				</div>
				{invites && <InviteInput id="signup-invite" />}
				<div className="rename-actions">
					<Button type="submit" disabled={busy}>
						Send verification code
					</Button>
					<Button
						variant="ghost"
						type="button"
						disabled={busy}
						onClick={cancel}
					>
						Cancel
					</Button>
				</div>
			</form>
		</section>
	);
}

const invitesOnly =
	"Registration is by invitation. Enter the invite code you received.";
const inviteRejected =
	"This invite is not valid or has expired. Ask for a new one.";

/** `undefined` when the server does not use invites. Throws for a malformed code. */
function inviteField(fields: FormData, invites: boolean) {
	if (!invites) return undefined;
	const invite = normalizeInvite(String(fields.get("invite") ?? ""));
	if (!invite) throw new Error("Enter the 12-character invite code.");
	return invite;
}

function InviteInput({ id }: { id: string }) {
	return (
		<div className="gate-field">
			<Label htmlFor={id}>Invite code</Label>
			<Input
				id={id}
				name="invite"
				autoComplete="off"
				autoCapitalize="characters"
				spellCheck={false}
				placeholder="XXXX-XXXX-XXXX"
				defaultValue={pendingInvite()}
				required
				maxLength={32}
			/>
		</div>
	);
}

function GitHubUsername({
	busy,
	cancel,
	submit,
	invites,
}: {
	busy: boolean;
	cancel: () => void;
	submit: SubmitEventHandler<HTMLFormElement>;
	invites: boolean;
}) {
	const username = useRef<HTMLInputElement>(null);
	useEffect(() => {
		username.current?.focus();
	}, []);
	return (
		<section id="gate">
			<p className="eyebrow">GitHub sign-in</p>
			<h1>Choose a workspace username</h1>
			<p>
				GitHub verified your identity. Choose a unique username without @. No
				email is needed.
			</p>
			{invites && <p>{invitesOnly}</p>}
			<LegalLinks />
			<form method="post" onSubmit={submit}>
				<div className="gate-field">
					<Label htmlFor="github-username">Workspace username</Label>
					<Input
						ref={username}
						id="github-username"
						name="username"
						autoComplete="username"
						required
						maxLength={128}
					/>
				</div>
				{invites && <InviteInput id="github-invite" />}
				<div className="rename-actions">
					<Button type="submit" disabled={busy}>
						Open workspace
					</Button>
					<Button
						variant="ghost"
						type="button"
						disabled={busy}
						onClick={cancel}
					>
						Cancel
					</Button>
				</div>
			</form>
		</section>
	);
}
