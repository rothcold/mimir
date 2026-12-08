import { Label } from "../../../components/ui/label.tsx";
import { useState } from "react";
import {
	Collapsible,
	CollapsibleContent,
	CollapsibleTrigger,
} from "../../../components/ui/collapsible.tsx";
import { Button } from "../../../components/ui/button.tsx";
import { Input } from "../../../components/ui/input.tsx";
import { WorkspaceIcon } from "../../../components/workspace-icon.tsx";
import type { useSubmit } from "../../../hooks/use-submit.ts";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type { Directory } from "../hooks/use-workspace-directory.ts";

type WorkspaceSubmit = ReturnType<typeof useSubmit>;
export function CreateCategoryForm({
	server,
	recordCategory,
	submission,
}: {
	server: WorkspaceClient;
	recordCategory: Directory["recordCategory"];
	submission: WorkspaceSubmit;
}) {
	const [open, setOpen] = useState(false);
	const { busy, submit } = submission;
	return (
		<Collapsible className="create-category" open={open} onOpenChange={setOpen}>
			<CollapsibleTrigger render={<Button variant="ghost" />}>
				<WorkspaceIcon name="plus" /> New category
			</CollapsibleTrigger>
			<CollapsibleContent>
				<form
					method="post"
					onSubmit={submit(async (form) => {
						const name = String(new FormData(form).get("name") ?? "").trim();
						const { id } = await server.call("create_category", {
							name,
						});
						if (!form.isConnected) return;
						recordCategory({ id, name });
						form.reset();
						setOpen(false);
						location.hash = `channel/${id}`;
					})}
				>
					<Label htmlFor="channel-name">Category name</Label>
					<Input id="channel-name" name="name" maxLength={80} required />
					<Button variant="outline" type="submit" disabled={busy}>
						Create category
					</Button>
				</form>
			</CollapsibleContent>
		</Collapsible>
	);
}
