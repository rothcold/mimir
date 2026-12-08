import { formatMessageTime } from "../utils/message-time.ts";
export function MessageTime({ seconds }: { seconds?: number }) {
	const time = formatMessageTime(seconds);
	return time ? (
		<time className="message-time" dateTime={time.iso}>
			{time.label}
		</time>
	) : (
		<span className="message-time">Time not recorded</span>
	);
}
