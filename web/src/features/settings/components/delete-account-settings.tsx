import { Alert } from "../../../components/ui/alert.tsx";
import { Label } from "../../../components/ui/label.tsx";
import { Button } from "../../../components/ui/button.tsx";
import { Input } from "../../../components/ui/input.tsx";
import { useState } from "react";
import { useSubmit } from "../../../hooks/use-submit.ts";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type { Report } from "../../../utils/report.ts";

export function DeleteAccountSettings({
	server,
	hasPassword,
	signedOut,
}: {
	server: WorkspaceClient;
	hasPassword: boolean;
	signedOut: Report;
}) {
	const [error, setError] = useState("");
	const { busy, submit } = useSubmit(setError);
	return (
		<>
			<p>
				Deleting your account removes your workspace at once: categories,
				threads, messages, attachments, signed-in devices and the Hermes
				authorization. Connected devices and Hermes lose access immediately. You
				cannot undo this.
			</p>
			<p>
				Encrypted backups can keep a copy for up to 30 days. Then it is removed.
				A restored backup does not bring the account back.
			</p>
			{hasPassword ? (
				<form
					method="post"
					noValidate
					onSubmit={submit(async (form) => {
						const data = new FormData(form);
						const fields = { password: String(data.get("password") ?? "") };
						data.delete("password");
						form.reset();
						if (!fields.password) throw new Error("Enter your password.");
						await server.deleteAccount(fields);
						signedOut("Your account was deleted.");
					})}
				>
					<Label className="gate-field" htmlFor="delete-account-password">
						Password
						<Input
							id="delete-account-password"
							name="password"
							type="password"
							autoComplete="current-password"
							required
							disabled={busy}
						/>
					</Label>
					{error && <Alert className="password-error">{error}</Alert>}
					<div className="settings-actions">
						<Button
							variant="destructive"
							type="submit"
							disabled={busy}
							className="danger-action"
						>
							Delete account permanently
						</Button>
					</div>
				</form>
			) : (
				<p>Set a password in 06 / Password first. You use it to confirm.</p>
			)}
		</>
	);
}
