import { Label } from "../components/ui/label.tsx";
import { Button } from "../components/ui/button.tsx";
import { Input } from "../components/ui/input.tsx";
import type { ReactNode, SubmitEventHandler } from "react";
import type { Backend } from "../lib/workspace/backend.ts";
export function LoginPage({
	backend,
	official,
	busy,
	submit,
	changeServer,
	agentConnection,
	children,
}: {
	backend: Backend;
	official: boolean;
	busy: boolean;
	submit: SubmitEventHandler<HTMLFormElement>;
	changeServer?: () => void;
	agentConnection?: boolean;
	children?: ReactNode;
}) {
	return (
		<section id="gate">
			<p className="eyebrow">Workspace access</p>
			<h1>Sign in</h1>
			<p>
				Connected to <strong>{backend.label}</strong> with a verified Noise pin.
			</p>
			{agentConnection && (
				<p>
					Sign in to the account you want to use. Signing in does not authorize
					an agent.
				</p>
			)}
			<form method="post" onSubmit={submit}>
				{official ? (
					<>
						<div className="gate-field">
							<Label htmlFor="username">Username or verified email</Label>
							<Input
								id="username"
								name="username"
								required
								maxLength={254}
								autoComplete="username"
							/>
						</div>
						<div className="gate-field">
							<Label htmlFor="password">Password</Label>
							<Input
								id="password"
								name="password"
								type="password"
								required
								maxLength={512}
								autoComplete="off"
							/>
						</div>
					</>
				) : (
					<div className="gate-field">
						<Label htmlFor="token">Owner token</Label>
						<Input
							id="token"
							name="token"
							type="password"
							required
							maxLength={512}
							autoComplete="off"
						/>
					</div>
				)}
				<div className="gate-field">
					<Label htmlFor="device-name">Device name (optional)</Label>
					<Input
						id="device-name"
						name="name"
						maxLength={80}
						placeholder="Web browser"
					/>
				</div>
				<div className="rename-actions">
					<Button type="submit" disabled={busy}>
						Open workspace
					</Button>
					{changeServer && (
						<Button
							variant="ghost"
							type="button"
							disabled={busy}
							onClick={changeServer}
						>
							{official ? "Use self-hosted server" : "Change server"}
						</Button>
					)}
				</div>
			</form>
			{children}
			{agentConnection && <a href="/">Back to workspace</a>}
		</section>
	);
}
