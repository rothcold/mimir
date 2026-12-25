import { useRef, useState } from "react";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type { Channel } from "../../../lib/workspace/models.ts";
import { failure, type Report } from "../../../utils/report.ts";
import {
	type ComposerDraftProps,
	ReplyComposer,
} from "../../composer/index.ts";
import { archivedThreadReason } from "../../workspace/index.ts";
import { useConversationHistory } from "../hooks/use-conversation-history.ts";
import { useHistoryWindow } from "../hooks/use-history-window.ts";
import { ThreadTitle } from "./thread-title.tsx";
import type { TurnActions, TurnArticleContext } from "./turn-article.tsx";
import { TurnTimeline } from "./turn-timeline.tsx";

type ConversationProps = TurnArticleContext &
	ComposerDraftProps & {
		sequence?: string;
		channel: Channel;
		channels: Channel[];
		move: (channel: string) => Promise<void>;
		archive: (archived: boolean) => Promise<void>;
		markRead?: () => void;
		rename: (title: string) => Promise<void>;
	};

function threadActions(
	chat: string,
	server: WorkspaceClient,
	report: Report,
	invalidate: () => void,
): TurnActions {
	return {
		async decide(approval, choice) {
			try {
				await server.call("decide_approval", { chat, id: approval, choice });
				invalidate();
			} catch (error) {
				report(failure(error));
			}
		},
		async stopWaiting(id) {
			try {
				await server.call("release_turn", { chat, id });
			} finally {
				invalidate();
			}
		},
	};
}

export function Conversation(props: ConversationProps) {
	const {
		chat,
		channel,
		channels,
		move,
		archive,
		markRead,
		rename,
		report,
		server,
		events,
		unreadAtOpen,
	} = props;
	const archiveReason = archivedThreadReason(chat, channel);
	const [controlsOpen, setControlsOpen] = useState(false);
	const windowed = server.supports("history_window_v1");
	const newest = events[0]?.request;
	const window = useHistoryWindow(windowed, chat.id, server, report, newest);
	const legacy = useConversationHistory(
		!windowed,
		chat.id,
		server,
		report,
		newest,
	);
	const { turns, invalidate } = windowed ? window : legacy;
	const follow = useRef(true);
	const [jump, setJump] = useState(false);
	function firstUnread() {
		if (!unreadAtOpen || !turns) return;
		const loaded = turns.filter(
			(turn) => turn.answer !== null && unreadAtOpen.has(turn.id),
		);
		if (windowed && loaded.length < unreadAtOpen.size) {
			window.findUnread(unreadAtOpen, () => setJump(true));
		} else setJump(true);
	}
	return (
		<section className="conversation" aria-labelledby="thread-heading">
			<div className="pane-head">
				<ThreadTitle
					title={chat.title}
					sequence={props.sequence}
					channel={channel}
					channels={channels}
					move={move}
					archive={archive}
					archived={chat.archived}
					archiveReason={archiveReason}
					markRead={markRead}
					firstUnread={unreadAtOpen?.size && turns ? firstUnread : undefined}
					findingUnread={window.findingUnread}
					setControlsOpen={setControlsOpen}
					rename={rename}
					report={report}
				/>
			</div>
			<TurnTimeline
				turns={turns}
				follow={follow}
				onUnreadJump={jump ? () => setJump(false) : undefined}
				history={windowed ? window : undefined}
				workspace={{ ...props, obscured: props.obscured || controlsOpen }}
				actions={threadActions(chat.id, server, report, invalidate)}
			/>
			{archiveReason ? (
				<p className="archive-notice" role="status">
					{archiveReason}
				</p>
			) : (
				<ReplyComposer
					{...props}
					turns={turns}
					verifiedHistory={windowed && window.verified}
					sent={(kind) => {
						follow.current = true;
						if (windowed && kind === "turn") window.sent();
						else invalidate();
					}}
				/>
			)}
		</section>
	);
}
