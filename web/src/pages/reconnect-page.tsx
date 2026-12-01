import type { SubmitEventHandler } from "react";
import type { Backend } from "../lib/workspace/backend.ts";
export function ReconnectPage({
	backend,
	busy,
	submit,
	changeServer,
}: {
	backend: Backend;
	busy: boolean;
	submit: SubmitEventHandler<HTMLFormElement>;
	changeServer?: () => void;
}) {
	return (
		<section id="gate">
			<p className="eyebrow">Private workspace</p>
			<h1>Connection lost</h1>
			<p>
				Reconnect to {backend.label} to refresh the workspace. Drafts are not
				sent again automatically.
			</p>
			<form method="post" onSubmit={submit}>
				<div className="rename-actions">
					<button type="submit" className="primary-action" disabled={busy}>
						Reconnect
					</button>
					{changeServer && (
						<button
							type="button"
							className="quiet"
							disabled={busy}
							onClick={changeServer}
						>
							Change server
						</button>
					)}
				</div>
			</form>
		</section>
	);
}
