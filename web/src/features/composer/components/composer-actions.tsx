import { Button } from "../../../components/ui/button.tsx";
import type { ReactNode } from "react";
import { WorkspaceIcon } from "../../../components/workspace-icon.tsx";
import {
	AttachFiles,
	type attachmentDraft,
	PendingAttachments,
} from "../../media/index.ts";
import { composerLimit } from "./composer-editor.tsx";
export function sendableDraft(
	text: string,
	files: ReturnType<typeof attachmentDraft>,
) {
	return (
		!files.busy &&
		text.length <= composerLimit &&
		(Boolean(text.trim()) || files.ids.length > 0)
	);
}

export function ComposerActions({
	files,
	busy,
	blocked,
	limit,
	formatToggle,
	mode,
}: {
	files: ReturnType<typeof attachmentDraft>;
	busy: boolean;
	blocked: boolean;
	limit: ReactNode;
	formatToggle: ReactNode;
	mode: "reply" | "start";
}) {
	const label = mode === "reply" ? "Send message" : "Start thread";
	return (
		<>
			<PendingAttachments draft={files} disabled={busy} />
			<div className="composer-actions">
				<div className="composer-tools">
					<AttachFiles draft={files} disabled={blocked} />
					{formatToggle}
					<span className="composer-caption" aria-hidden="true">
						Markdown
					</span>
				</div>
				{limit || (
					<span className="composer-hint" aria-hidden="true">
						{mode === "reply" ? "Enter to send" : "Enter to start"}
					</span>
				)}
				<Button
					className="composer-submit has-tip tip-end"
					type="submit"
					aria-label={label}
					data-tip={label}
					disabled={blocked || files.busy}
				>
					{mode === "reply" ? "Send" : "Start thread"}
					{mode === "reply" && <WorkspaceIcon name="send" />}
				</Button>
			</div>
		</>
	);
}
