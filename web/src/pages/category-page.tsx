import type { ReactNode } from "react";
import { OrbitalPlate } from "../components/orbital.tsx";
import { WorkspaceIcon } from "../components/workspace-icon.tsx";
import { PairingInstruction } from "../features/agent-pairing/index.ts";
import {
	type CategoryHistory,
	type Directory,
	directoryThreads,
	type useThreadFocus,
} from "../features/workspace/index.ts";
import type { Channel } from "../lib/workspace/models.ts";
import { isPlainLinkClick } from "../utils/link-click.ts";
export function CategoryPage({
	channel,
	directory,
	unread,
	history,
	focus,
	menu,
	compose,
	pairingOrigin,
	server,
}: {
	channel: Channel;
	directory: Directory;
	unread: Map<string, number>;
	history: CategoryHistory;
	focus: ReturnType<typeof useThreadFocus>;
	menu: ReactNode;
	compose: ReactNode;
	pairingOrigin?: string;
	server: import("../lib/workspace/client.ts").WorkspaceClient;
}) {
	const threads = directoryThreads(channel, directory.chats);
	const { categoryFeed } = history;
	const { categoryHeading, rememberThreadOpener } = focus;
	return (
		<section className="pane category-pane" key={channel.id}>
			<div className="pane-head">
				<div className="category-identity">
					<div>
						<p className="eyebrow">
							{channel.archived
								? "Workspace / Archived category"
								: "Workspace / Category"}
						</p>
						<h1 ref={categoryHeading} tabIndex={-1}>
							{channel.name}
						</h1>
					</div>
				</div>
				{menu}
			</div>
			<div
				className="pane-scroll"
				ref={categoryFeed}
				data-category={channel.id}
			>
				<OrbitalPlate
					directory={{
						threads,
						unread,
						open: (chat) => rememberThreadOpener(chat, "plot"),
					}}
				/>
				<h2 className="section-title">
					Thread directory{" "}
					<span>
						{String(threads.length).padStart(2, "0")}{" "}
						{threads.length === 1 ? "thread" : "threads"}
					</span>
				</h2>
				{threads.length === 0 && (
					<p className="empty">
						{channel.archived
							? "No threads in this category."
							: "No threads yet. Start one below."}
					</p>
				)}
				{pairingOrigin && (
					<PairingInstruction origin={pairingOrigin} server={server} />
				)}
				<ul className="category-threads">
					{threads.map((c, index) => {
						const count = unread.get(c.id) ?? 0;
						return (
							<li key={c.id}>
								<a
									href={`#${c.id}`}
									onClick={(e) => {
										if (isPlainLinkClick(e)) rememberThreadOpener(c);
									}}
								>
									<span className="thread-row-icon">
										{String(index + 1).padStart(2, "0")}
									</span>
									<span className="thread-row-title">
										<span>{c.title}</span>
										<small className="thread-detail">
											{c.archived
												? "Archived"
												: count
													? `${count} unread ${count === 1 ? "reply" : "replies"}`
													: "Conversation · Read"}
										</small>
									</span>
									{count > 0 && (
										<span className="unread-locator" aria-hidden="true" />
									)}
									<WorkspaceIcon name="forward" />
								</a>
							</li>
						);
					})}
				</ul>
			</div>
			{channel.archived ? (
				<p className="archive-notice" role="status">
					Restore this category to start a thread.
				</p>
			) : (
				compose
			)}
		</section>
	);
}
