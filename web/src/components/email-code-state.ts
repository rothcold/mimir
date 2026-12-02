export const emailCodeLength = 8;
export const emailCodePattern = `[0-9]{${emailCodeLength}}`;

export function emailCodeAvailability(
	now: number,
	expiresAt: number,
	resendAt: number,
) {
	const expired = now >= expiresAt;
	const wait = Math.max(0, Math.ceil(resendAt - now));
	return { expired, wait, canResend: !expired && wait === 0 };
}

export function emailCodeDelivery(email: string, accepted: boolean) {
	return accepted
		? `The mail server accepted the verification email for ${email}. Check your inbox and spam folder.`
		: `We couldn't confirm delivery to ${email}. If the code arrives, enter it below. If not, use Resend code when it becomes available.`;
}
