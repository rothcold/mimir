import { Label } from "./ui/label.tsx";
import { Button } from "./ui/button.tsx";
import { Input } from "./ui/input.tsx";
import {
	type ReactNode,
	type SubmitEventHandler,
	useEffect,
	useRef,
	useState,
} from "react";
import {
	emailCodeAvailability,
	emailCodeLength,
	emailCodePattern,
} from "./email-code-state.ts";

export function EmailCodeForm({
	deliveryMessage,
	expiresAt,
	resendAt,
	children,
	confirmLabel = "Verify email",
	busy,
	onVerify,
	onResend,
	onCancel,
	onStartAgain,
}: {
	deliveryMessage: string;
	expiresAt: number;
	resendAt: number;
	children?: ReactNode;
	confirmLabel?: string;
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
				{!expired && <p id="email-code-delivery">{deliveryMessage}</p>}
				<div className="gate-field">
					<Label htmlFor="email-code">Verification code</Label>
					<Input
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
				{children}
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
				<Button type="submit" form="verify-email" disabled={busy || expired}>
					{confirmLabel}
				</Button>
				<Button
					variant="ghost"
					type="submit"
					form="resend-email-code"
					disabled={busy || !canResend}
				>
					Resend code{wait > 0 ? ` (${wait}s)` : ""}
				</Button>
				<Button
					variant="ghost"
					type="button"
					disabled={busy}
					onClick={expired ? onStartAgain : onCancel}
				>
					{expired ? "Start again" : "Cancel"}
				</Button>
			</div>
		</div>
	);
}
