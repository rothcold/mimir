import { type FormEventHandler, useEffect, useRef, useState } from "react";

export function EmailCodeForm({
	email,
	expiresAt,
	resendAt,
	busy,
	onVerify,
	onResend,
	onCancel,
}: {
	email: string;
	expiresAt: number;
	resendAt: number;
	busy: boolean;
	onVerify: FormEventHandler<HTMLFormElement>;
	onResend: FormEventHandler<HTMLFormElement>;
	onCancel: () => void;
}) {
	const [now, setNow] = useState(() => Date.now() / 1000);
	const code = useRef<HTMLInputElement>(null);
	useEffect(() => {
		code.current?.focus();
		const timer = window.setInterval(() => setNow(Date.now() / 1000), 1000);
		return () => window.clearInterval(timer);
	}, []);
	const expired = now >= expiresAt;
	const wait = Math.max(0, Math.ceil(resendAt - now));
	return (
		<div className="email-code">
			<form id="verify-email" method="post" onSubmit={onVerify}>
				<p>
					We sent a verification code to <strong>{email}</strong>.
				</p>
				<div className="gate-field">
					<label htmlFor="email-code">Verification code</label>
					<input
						ref={code}
						id="email-code"
						name="code"
						required
						inputMode="numeric"
						autoComplete="one-time-code"
						maxLength={16}
						readOnly={expired || busy}
						aria-describedby="email-code-expiry"
					/>
				</div>
				<small id="email-code-expiry" role="status">
					{expired
						? "This code expired. Request a new code."
						: `This code expires at ${new Date(expiresAt * 1000).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })}.`}
				</small>
			</form>
			<form id="resend-email-code" method="post" hidden onSubmit={onResend} />
			<div className="rename-actions">
				<button
					type="submit"
					form="verify-email"
					className="primary-action"
					disabled={busy || expired}
				>
					Verify email
				</button>
				<button
					type="submit"
					form="resend-email-code"
					className="quiet"
					disabled={busy || wait > 0}
				>
					Resend code{wait > 0 ? ` (${wait}s)` : ""}
				</button>
				<button
					type="button"
					className="quiet"
					disabled={busy}
					onClick={onCancel}
				>
					Cancel
				</button>
			</div>
		</div>
	);
}
