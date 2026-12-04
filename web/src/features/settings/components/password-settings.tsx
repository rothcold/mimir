import { Button } from "../../../components/ui/button.tsx";
import { Input } from "../../../components/ui/input.tsx";
import { useState } from "react";
import { useSubmit } from "../../../hooks/use-submit.ts";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type { Report } from "../../../utils/report.ts";
export function PasswordSettings({
	server,
	signedOut,
}: {
	server: WorkspaceClient;
	signedOut: Report;
}) {
	const [error, setError] = useState("");
	const { busy, submit } = useSubmit(setError);
	return (
		<section className="settings-password" aria-labelledby="password-heading">
			<h2 id="password-heading">Change password</h2>
			<p>
				Changing your password signs out every device. Workspace data and Hermes
				authorization are unchanged.
			</p>
			<form
				method="post"
				noValidate
				onSubmit={submit(async (form) => {
					const data = new FormData(form);
					const fields = {
						current_password: String(data.get("current_password") ?? ""),
						new_password: String(data.get("new_password") ?? ""),
					};
					const matches = fields.new_password === data.get("confirm_password");
					for (const key of [
						"current_password",
						"new_password",
						"confirm_password",
					])
						data.delete(key);
					form.reset();
					if (!fields.current_password)
						throw new Error("Enter your current password.");
					if (!matches) throw new Error("New passwords do not match.");
					await server.changePassword(fields);
					signedOut("Password changed. Sign in with your new password.");
				})}
			>
				<label className="gate-field" htmlFor="current-password">
					Current password
					<Input
						id="current-password"
						name="current_password"
						type="password"
						autoComplete="current-password"
						required
						disabled={busy}
					/>
				</label>
				<label className="gate-field" htmlFor="new-password">
					New password
					<Input
						id="new-password"
						name="new_password"
						type="password"
						autoComplete="new-password"
						aria-describedby="password-policy"
						required
						disabled={busy}
					/>
				</label>
				<p id="password-policy">
					At least 12 characters and at most 512 bytes.
				</p>
				<label className="gate-field" htmlFor="confirm-password">
					Confirm new password
					<Input
						id="confirm-password"
						name="confirm_password"
						type="password"
						autoComplete="new-password"
						required
						disabled={busy}
					/>
				</label>
				{error && (
					<p className="password-error" role="alert">
						{error}
					</p>
				)}
				<div className="settings-actions">
					<Button type="submit" disabled={busy}>
						Change password
					</Button>
				</div>
			</form>
		</section>
	);
}
