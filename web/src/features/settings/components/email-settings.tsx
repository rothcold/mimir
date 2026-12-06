import { Alert } from "../../../components/ui/alert.tsx";
import { Label } from "../../../components/ui/label.tsx";
import { Button } from "../../../components/ui/button.tsx";
import { Input } from "../../../components/ui/input.tsx";
import { useEffect, useRef, useState } from "react";
import { emailCodeDelivery } from "../../../components/email-code-state.ts";
import { EmailCodeForm } from "../../../components/email-code-form.tsx";
import { useSubmit } from "../../../hooks/use-submit.ts";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type {
	AccountEmail,
	EmailChallenge,
} from "../../../lib/workspace/onboarding.ts";

export function EmailSettings({
	server,
	account,
	onAccount,
}: {
	server: WorkspaceClient;
	account: AccountEmail;
	onAccount: (account: AccountEmail) => void;
}) {
	const [pending, setPending] = useState<{
		email: string;
		challenge: EmailChallenge;
	}>();
	const [error, setError] = useState("");
	const [status, setStatus] = useState("");
	const emailInput = useRef<HTMLInputElement>(null);
	const restoreFocus = useRef(false);
	const { busy, submit } = useSubmit(setError);
	useEffect(() => {
		if (!pending && restoreFocus.current) {
			restoreFocus.current = false;
			emailInput.current?.focus();
		}
	}, [pending]);
	function closeChallenge() {
		restoreFocus.current = true;
		setPending(undefined);
		setError("");
		setStatus("");
	}
	return (
		<>
			<p>
				{account.email ? (
					<>
						Verified email: <strong>{account.email}</strong>
					</>
				) : (
					"No verified email is bound to this account."
				)}
			</p>
			{!server.supportsOnboarding && (
				<p>Email changes are currently unavailable on this server.</p>
			)}
			{server.supportsOnboarding &&
				(pending ? (
					<EmailCodeForm
						key={`${pending.challenge.challenge}:${pending.challenge.resend_at}`}
						expiresAt={pending.challenge.expires_at}
						resendAt={pending.challenge.resend_at}
						deliveryMessage={emailCodeDelivery(
							pending.email,
							pending.challenge.delivery_accepted,
						)}
						busy={busy}
						onVerify={submit(async (form) => {
							const code = String(new FormData(form).get("code") ?? "").trim();
							form.reset();
							const verified = await server.verifyAccountEmail({
								challenge: pending.challenge.challenge,
								code,
							});
							onAccount(verified);
							closeChallenge();
							setStatus("Your email address was verified.");
						})}
						onResend={submit(async () => {
							const challenge = await server.call("email_bind_resend", {
								challenge: pending.challenge.challenge,
							});
							setPending({ ...pending, challenge });
						})}
						onCancel={closeChallenge}
						onStartAgain={closeChallenge}
					/>
				) : (
					<form
						method="post"
						onSubmit={submit(async (form) => {
							setStatus("");
							const email = String(
								new FormData(form).get("email") ?? "",
							).trim();
							const challenge = await server.call("email_bind_begin", {
								email,
							});
							setPending({ email, challenge });
						})}
					>
						<p>
							We will only update your account after you verify the new address.
						</p>
						<div className="gate-field">
							<Label htmlFor="account-email">
								{account.email
									? "New email address"
									: "Email address to verify"}
							</Label>
							<Input
								ref={emailInput}
								id="account-email"
								name="email"
								type="email"
								maxLength={254}
								autoComplete="email"
								required
							/>
						</div>
						<div className="settings-actions">
							<Button variant="outline" type="submit" disabled={busy}>
								Send verification code
							</Button>
						</div>
					</form>
				))}
			{error && <Alert>{error}</Alert>}
			{status && <p role="status">{status}</p>}
		</>
	);
}
