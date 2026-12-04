import { Button } from "../components/ui/button.tsx";
import type { BrowserAlerts, InboxState } from "../features/inbox/index.ts";
import type { WorkspaceDirectory } from "../lib/workspace/models.ts";
export function InboxPage({
	directory,
	events,
	alerts,
}: {
	directory: WorkspaceDirectory;
	events: InboxState["events"];
	alerts: BrowserAlerts;
}) {
	const { channels, chats } = directory;
	let alertLabel = alerts.enabled
		? "Turn off browser alerts"
		: "Enable browser alerts";
	if (!alerts.available) alertLabel = "Browser alerts unavailable";
	return (
		<section className="pane inbox-pane">
			<div className="pane-head">
				<p className="eyebrow">Workspace / Inbox</p>
				<h1>Notifications</h1>
			</div>
			<div className="pane-scroll">
				<p className="hint">Replies and deliveries, newest first.</p>
				<Button
					variant="outline"
					type="button"
					disabled={!alerts.available}
					aria-pressed={alerts.enabled}
					onClick={() => void alerts.toggle()}
				>
					{alertLabel}
				</Button>
				{events === null && <p role="status">Loading notifications…</p>}
				{events?.length === 0 && <p className="empty">No replies yet.</p>}
				<ul className="items">
					{events?.map((e) => (
						<li key={e.request}>
							<a href={`#${e.chat}`}>
								<small data-unread={Boolean(e.unread)}>
									{channels.find((c) => c.id === e.channel)?.name} ·{" "}
									{e.unread ? "Unread" : "Read"}
								</small>
								<span className="inbox-thread-title">
									{chats.find((c) => c.id === e.chat)?.title ?? e.title}
								</span>
								{e.preview && (
									<span className="inbox-preview">{e.preview}</span>
								)}
							</a>
						</li>
					))}
				</ul>
			</div>
		</section>
	);
}
