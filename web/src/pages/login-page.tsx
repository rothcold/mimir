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
			<p className="eyebrow">02 / Sign in</p>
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
							<label htmlFor="username">Username</label>
							<input
								id="username"
								name="username"
								required
								maxLength={128}
								autoComplete="username"
							/>
						</div>
						<div className="gate-field">
							<label htmlFor="password">Password</label>
							<input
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
						<label htmlFor="token">Owner token</label>
						<input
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
					<label htmlFor="device-name">Device name (optional)</label>
					<input
						id="device-name"
						name="name"
						maxLength={80}
						placeholder="Web browser"
					/>
				</div>
				<div className="rename-actions">
					<button className="primary-action" type="submit" disabled={busy}>
						Open workspace
					</button>
					{changeServer && (
						<button
							type="button"
							className="quiet"
							disabled={busy}
							onClick={changeServer}
						>
							{official ? "Use self-hosted server" : "Change server"}
						</button>
					)}
				</div>
			</form>
			{children}
			{agentConnection && <a href="/">Back to workspace</a>}
		</section>
	);
}
