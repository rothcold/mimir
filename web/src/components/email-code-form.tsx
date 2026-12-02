import { type SubmitEventHandler, useEffect, useRef, useState } from "react";
import {
	emailCodeAvailability,
	emailCodeDelivery,
	emailCodeLength,
	emailCodePattern,
} from "./email-code-state.ts";

export function EmailCodeForm({
	email,
	expiresAt,
	resendAt,
	deliveryAccepted,
	busy,
	onVerify,
	onResend,
	onCancel,
	onStartAgain,
}: {
	email: string;
	expiresAt: number;
	resendAt: number;
	deliveryAccepted: boolean;
	busy: boolean;
	onVerify: SubmitEventHandler<HTMLFormElement>;
	onResend: SubmitEventHandler<HTMLFormElement>;
	onCancel: () => void;
	onStartAgain: () => void;
}) {
	const [now, setNow] = useState(() => Date.now() / 1000);
	const code = useRef<HTMLInputElement>(null);
	useEffect(() => {
		code.current?.focus();
		const timer = window.setInterval(() => setNow(Date.now() / 1000), 1000);
		return () => window.clearInterval(timer);
	}, []);
	const { expired, wait, canResend } = emailCodeAvailability(
		now,
		expiresAt,
		resendAt,
	);
	function whileAvailable(
		action: SubmitEventHandler<HTMLFormElement>,
		resend = false,
	): SubmitEventHandler<HTMLFormElement> {
		return (event) => {
			event.preventDefault();
			const currentTime = Date.now() / 1000;
			const current = emailCodeAvailability(currentTime, expiresAt, resendAt);
			if (busy || current.expired || (resend && !current.canResend)) {
				setNow(currentTime);
				return;
			}
			action(event);
		};
	}
	return (
		<div className="email-code">
			<form id="verify-email" method="post" onSubmit={whileAvailable(onVerify)}>
				{!expired && (
					<p id="email-code-delivery">
						{emailCodeDelivery(email, deliveryAccepted)}
					</p>
				)}
				<div className="gate-field">
					<label htmlFor="email-code">Verification code</label>
					<input
						ref={code}
						id="email-code"
						name="code"
						required
						inputMode="numeric"
						autoComplete="one-time-code"
						minLength={emailCodeLength}
						maxLength={emailCodeLength}
						pattern={emailCodePattern}
						title="Enter the 8-digit code from your email"
						readOnly={expired || busy}
						aria-describedby={
							expired
								? "email-code-expiry"
								: "email-code-delivery email-code-expiry"
						}
					/>
				</div>
				<small id="email-code-expiry" role="status">
					{expired
						? "This code expired. Start again to request a new verification code."
						: `This code expires at ${new Date(expiresAt * 1000).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })}.`}
				</small>
			</form>
			<form
				id="resend-email-code"
				method="post"
				hidden
				onSubmit={whileAvailable(onResend, true)}
			/>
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
					disabled={busy || !canResend}
				>
					Resend code{wait > 0 ? ` (${wait}s)` : ""}
				</button>
				<button
					type="button"
					className="quiet"
					disabled={busy}
					onClick={expired ? onStartAgain : onCancel}
				>
					{expired ? "Start again" : "Cancel"}
				</button>
			</div>
		</div>
	);
}
