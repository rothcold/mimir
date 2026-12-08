import { useState } from "react";
import { EmailCodeForm } from "../../../components/email-code-form.tsx";
import { Button } from "../../../components/ui/button.tsx";
import { Input } from "../../../components/ui/input.tsx";
import { Label } from "../../../components/ui/label.tsx";
import { useSubmit } from "../../../hooks/use-submit.ts";
import { NoiseError } from "../../../lib/noise/noise-link.ts";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type { RecoveryChallenge } from "../../../lib/workspace/onboarding.ts";
import type { Report } from "../../../utils/report.ts";

export function PasswordRecovery({
	client,
	report,
	close,
}: {
	client: WorkspaceClient;
	report: Report;
	close: Report;
}) {
	const [pending, setPending] = useState<RecoveryChallenge>();
	const { busy, submit } = useSubmit(report);
	return (
		<section id="gate">
			<p className="eyebrow">Account recovery</p>
			<h1>Reset password</h1>
			{pending ? (
				<EmailCodeForm
					key={`${pending.challenge}:${pending.resend_at}`}
					deliveryMessage="If this address belongs to an account with a password, check its inbox for a recovery code. If you use GitHub only, sign in with GitHub instead."
					expiresAt={pending.expires_at}
					resendAt={pending.resend_at}
					busy={busy}
					confirmLabel="Reset password"
					onVerify={submit(async (form) => {
						const fields = new FormData(form);
						const code = String(fields.get("code") ?? "");
						const new_password = String(fields.get("new-password") ?? "");
						form.reset();
						try {
							await client.onboarding("recovery_finish", {
								challenge: pending.challenge,
								code,
								new_password,
							});
						} catch (err) {
							if (err instanceof NoiseError && err.code !== "storage")
								throw err;
							close(
								"Reset not confirmed. Try signing in with the new password before requesting another reset.",
							);
							return;
						}
						close(
							"Password reset. Sign in again on each device. Your connected agent was not changed.",
						);
					})}
					onResend={submit(async () =>
						setPending(
							await client.onboarding("recovery_resend", {
								challenge: pending.challenge,
							}),
						),
					)}
					onStartAgain={() => setPending(undefined)}
					onCancel={() => close("")}
				>
					<div className="gate-field">
						<Label htmlFor="new-password">New password</Label>
						<Input
							id="new-password"
							name="new-password"
							type="password"
							autoComplete="new-password"
							required
							minLength={12}
							maxLength={512}
						/>
					</div>
					<p>Resetting signs out every device. Your agent stays connected.</p>
				</EmailCodeForm>
			) : (
				<form
					method="post"
					onSubmit={submit(async (form) => {
						const email = String(new FormData(form).get("email") ?? "").trim();
						setPending(await client.onboarding("recovery_begin", { email }));
					})}
				>
					<div className="gate-field">
						<Label htmlFor="recovery-email">Verified email address</Label>
						<Input
							id="recovery-email"
							name="email"
							type="email"
							autoComplete="email"
							required
							maxLength={254}
						/>
					</div>
					<div className="rename-actions">
						<Button type="submit" disabled={busy}>
							Request recovery code
						</Button>
						<Button
							type="button"
							variant="ghost"
							disabled={busy}
							onClick={() => close("")}
						>
							Back to sign in
						</Button>
					</div>
				</form>
			)}
		</section>
	);
}
