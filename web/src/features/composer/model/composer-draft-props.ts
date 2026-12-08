import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type { Draft } from "../../../lib/workspace/models.ts";
import type { Report } from "../../../utils/report.ts";
import type {
	AttachmentDrafts,
	SetAttachmentDrafts,
} from "../../media/index.ts";
export type ComposerDraftProps = {
	server: WorkspaceClient;
	drafts: Map<string, Draft>;
	report: Report;
	attachmentDrafts: AttachmentDrafts;
	setAttachmentDrafts: SetAttachmentDrafts;
};
