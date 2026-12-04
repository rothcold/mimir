import { Button } from "../components/ui/button.tsx";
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
					<Button type="submit" disabled={busy}>
						Reconnect
					</Button>
					{changeServer && (
						<Button
							variant="ghost"
							type="button"
							disabled={busy}
							onClick={changeServer}
						>
							Change server
						</Button>
					)}
				</div>
			</form>
		</section>
	);
}
