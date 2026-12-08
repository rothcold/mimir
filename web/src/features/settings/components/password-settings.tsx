import { Alert } from "../../../components/ui/alert.tsx";
import { Label } from "../../../components/ui/label.tsx";
import { Button } from "../../../components/ui/button.tsx";
import { Input } from "../../../components/ui/input.tsx";
import { useState } from "react";
import { useSubmit } from "../../../hooks/use-submit.ts";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type { Report } from "../../../utils/report.ts";
export function PasswordSettings({
	server,
	hasPassword,
	signedOut,
	passwordSet,
}: {
	server: WorkspaceClient;
	hasPassword: boolean;
	signedOut: Report;
	passwordSet: () => void;
}) {
	const [error, setError] = useState("");
	const { busy, submit } = useSubmit(setError);
	if (!hasPassword)
		return <SetPassword server={server} passwordSet={passwordSet} />;
	return (
		<>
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
				<Label className="gate-field" htmlFor="current-password">
					Current password
					<Input
						id="current-password"
						name="current_password"
						type="password"
						autoComplete="current-password"
						required
						disabled={busy}
					/>
				</Label>
				<Label className="gate-field" htmlFor="new-password">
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
				</Label>
				<p id="password-policy">
					At least 12 characters and at most 512 bytes.
				</p>
				<Label className="gate-field" htmlFor="confirm-password">
					Confirm new password
					<Input
						id="confirm-password"
						name="confirm_password"
						type="password"
						autoComplete="new-password"
						required
						disabled={busy}
					/>
				</Label>
				{error && <Alert className="password-error">{error}</Alert>}
				<div className="settings-actions">
					<Button type="submit" disabled={busy}>
						Change password
					</Button>
				</div>
			</form>
		</>
	);
}

function SetPassword({
	server,
	passwordSet,
}: {
	server: WorkspaceClient;
	passwordSet: () => void;
}) {
	const [error, setError] = useState("");
	const { busy, submit } = useSubmit(setError);
	return (
		<>
			<p>
				This account signs in with GitHub and has no password. Set one to sign
				in with your username or email, or to confirm account deletion. Your
				devices stay signed in.
			</p>
			<form
				method="post"
				noValidate
				onSubmit={submit(async (form) => {
					const data = new FormData(form);
					const fields = {
						new_password: String(data.get("new_password") ?? ""),
					};
					const matches = fields.new_password === data.get("confirm_password");
					for (const key of ["new_password", "confirm_password"])
						data.delete(key);
					form.reset();
					if (!matches) throw new Error("Passwords do not match.");
					await server.setPassword(fields);
					passwordSet();
				})}
			>
				<Label className="gate-field" htmlFor="set-password">
					New password
					<Input
						id="set-password"
						name="new_password"
						type="password"
						autoComplete="new-password"
						aria-describedby="set-password-policy"
						required
						disabled={busy}
					/>
				</Label>
				<p id="set-password-policy">
					At least 12 characters and at most 512 bytes.
				</p>
				<Label className="gate-field" htmlFor="set-password-confirm">
					Confirm password
					<Input
						id="set-password-confirm"
						name="confirm_password"
						type="password"
						autoComplete="new-password"
						required
						disabled={busy}
					/>
				</Label>
				{error && <Alert className="password-error">{error}</Alert>}
				<div className="settings-actions">
					<Button type="submit" disabled={busy}>
						Set password
					</Button>
				</div>
			</form>
		</>
	);
}
