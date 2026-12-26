import { Bell, ChevronRight } from "lucide-react";
import { Button } from "../components/ui/button.tsx";
import type { BrowserAlerts, InboxState } from "../features/inbox/index.ts";
import type { WorkspaceDirectory } from "../lib/workspace/models.ts";

export function InboxPage({
	directory,
	summary: { latest, unread, total },
	alerts,
}: {
	directory: WorkspaceDirectory;
	summary: InboxState["summary"];
	alerts: BrowserAlerts;
}) {
	const channels = new Map(directory.channels.map((c) => [c.id, c.name]));
	const chats = new Map(directory.chats.map((c) => [c.id, c]));
	let alertLabel = alerts.enabled
		? "Turn off browser alerts"
		: "Enable browser alerts";
	if (!alerts.available) alertLabel = "Browser alerts unavailable";
	return (
		<section className="pane inbox-pane">
			<div className="pane-head">
				<div>
					<p className="eyebrow">Workspace / Inbox</p>
					<h1>Notifications</h1>
				</div>
				<Button
					variant="outline"
					type="button"
					disabled={!alerts.available}
					aria-pressed={alerts.enabled}
					onClick={() => void alerts.toggle()}
				>
					<Bell size={16} aria-hidden="true" />
					{alertLabel}
				</Button>
			</div>
			<div className="pane-scroll">
				<div className="inbox-summary">
					<h2 className="eyebrow">Latest by thread</h2>
					{latest && (
						<span className="eyebrow">
							{String(total).padStart(2, "0")} unread
						</span>
					)}
				</div>
				{latest === null && <p role="status">Loading notifications…</p>}
				{latest?.length === 0 && <p className="empty">No replies yet.</p>}
				<ul className="items">
					{latest?.map((event) => {
						const chat = chats.get(event.chat);
						const count = unread.get(event.chat) ?? 0;
						const dm = directory.conversations?.find(
							(c) => c.id === event.chat,
						)?.dm;
						const peer = directory.roster?.items.find((a) => a.id === dm);
						const responder = directory.roster?.items.find(
							(a) => a.id === event.agent,
						);
						return (
							<li key={event.chat}>
								<a href={`#${event.chat}`} data-unread={count > 0}>
									<small className="eyebrow inbox-count">
										{count ? `${count} unread` : "Read"}
									</small>
									<span className="eyebrow inbox-category">
										{dm
											? "Direct messages"
											: channels.get(chat?.channel ?? event.channel)}
									</span>
									<span className="inbox-copy">
										<span className="inbox-thread-title">
											{peer?.display_name ?? chat?.title ?? event.title}
											{responder &&
												` · ${responder.display_name} @${responder.username}${responder.status === "deleted" ? " · Deleted agent" : ""}`}
										</span>
										{event.preview && (
											<span className="inbox-preview">{event.preview}</span>
										)}
									</span>
									<ChevronRight size={16} aria-hidden="true" />
								</a>
							</li>
						);
					})}
				</ul>
			</div>
		</section>
	);
}
