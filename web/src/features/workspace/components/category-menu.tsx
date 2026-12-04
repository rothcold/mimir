import { Label } from "../../../components/ui/label.tsx";
import { useState, useRef } from "react";
import {
	Collapsible,
	CollapsibleContent,
	CollapsibleTrigger,
} from "../../../components/ui/collapsible.tsx";
import { Button } from "../../../components/ui/button.tsx";
import { Input } from "../../../components/ui/input.tsx";
import { WorkspaceIcon } from "../../../components/workspace-icon.tsx";
import { useSubmit } from "../../../hooks/use-submit.ts";
import type { WorkspaceClient } from "../../../lib/workspace/client.ts";
import type { Channel } from "../../../lib/workspace/models.ts";
import type { Report } from "../../../utils/report.ts";
import type { Directory } from "../hooks/use-workspace-directory.ts";
export function CategoryMenu({
	channel,
	directory,
	server,
	report,
}: {
	channel: Channel;
	directory: Directory;
	server: WorkspaceClient;
	report: Report;
}) {
	const [open, setOpen] = useState(false);
	const trigger = useRef<HTMLButtonElement>(null);
	const { busy, submit } = useSubmit(report);
	return (
		<Collapsible className="category-menu" open={open} onOpenChange={setOpen}>
			<CollapsibleTrigger
				render={<Button variant="ghost" />}
				ref={trigger}
				aria-label="Category actions"
			>
				<WorkspaceIcon name="more" />
			</CollapsibleTrigger>
			<CollapsibleContent>
				<form
					method="post"
					onSubmit={submit(async (form) => {
						const name = String(new FormData(form).get("name") ?? "").trim();
						const saved = await server.call("rename_category", {
							id: channel.id,
							name,
						});
						directory.updateCategory(channel.id, saved);
						setOpen(false);
						trigger.current?.focus();
					})}
				>
					<Label htmlFor="rename-category">Rename category to</Label>
					<Input
						key={channel.name}
						id="rename-category"
						name="name"
						defaultValue={channel.name}
						maxLength={80}
						required
					/>
					<Button variant="outline" type="submit" disabled={busy}>
						Rename category
					</Button>
				</form>
				{channel.id !== "general" && (
					<form
						method="post"
						onSubmit={submit(async () => {
							const saved = await server.call("archive_category", {
								id: channel.id,
								archived: !channel.archived,
							});
							directory.updateCategory(channel.id, {
								archived: saved.archived ? 1 : 0,
							});
							setOpen(false);
							trigger.current?.focus();
						})}
					>
						<Button variant="ghost" type="submit" disabled={busy}>
							{channel.archived ? "Restore category" : "Archive category"}
						</Button>
					</form>
				)}
			</CollapsibleContent>
		</Collapsible>
	);
}
