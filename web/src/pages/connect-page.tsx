import type { SubmitEventHandler } from "react";
import type { Backend } from "../lib/workspace/backend.ts";
export function ConnectPage({
	backends,
	selected,
	pin,
	choose,
	updatePin,
	busy,
	submit,
	cancel,
	openOfficial,
}: {
	backends: Backend[];
	selected: string;
	pin: string;
	choose: (id: string) => void;
	updatePin: (pin: string) => void;
	busy: boolean;
	submit: SubmitEventHandler<HTMLFormElement>;
	cancel?: () => void;
	openOfficial?: SubmitEventHandler<HTMLFormElement>;
}) {
	return (
		<section id="gate">
			<p className="eyebrow">01 / Verify server</p>
			<h1>Connect to a server</h1>
			<p>
				Choose a trusted backend and enter the Noise pin verified independently
				with its operator.
			</p>
			<form method="post" onSubmit={submit}>
				<div className="gate-field">
					<label htmlFor="server-address">Trusted backend</label>
					<select
						id="server-address"
						value={selected}
						required
						disabled={busy || !backends.length}
						onChange={(event) => choose(event.target.value)}
					>
						{backends.map(({ id, label }) => (
							<option key={id} value={id}>
								{label}
							</option>
						))}
					</select>
				</div>
				<div className="gate-field">
					<label htmlFor="responder-pin">Trusted Noise pin</label>
					<input
						id="responder-pin"
						value={pin}
						required
						maxLength={64}
						disabled={busy}
						autoComplete="off"
						spellCheck={false}
						onChange={(event) => updatePin(event.target.value)}
					/>
				</div>
				<div className="rename-actions">
					<button
						className="primary-action"
						type="submit"
						disabled={busy || !backends.length}
					>
						Connect
					</button>
					{cancel && (
						<button
							type="button"
							className="quiet"
							disabled={busy}
							onClick={cancel}
						>
							Cancel
						</button>
					)}
				</div>
			</form>
			{openOfficial && (
				<form method="post" onSubmit={openOfficial}>
					<button type="submit" className="quiet" disabled={busy}>
						Open official workspace
					</button>
				</form>
			)}
		</section>
	);
}
